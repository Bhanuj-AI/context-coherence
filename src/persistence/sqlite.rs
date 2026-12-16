//! Private domain-image container; public lifecycle is enforced by recovery.rs.
use super::{FoundationError, Result, codec, model::*, require};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::path::Path;
fn checksum(data: impl AsRef<[u8]>) -> [u8; 32] {
    Sha256::digest(data).into()
}
const APP_ID: i64 = 0x434f324e;
const META: &str = "CREATE TABLE foundation_meta (id INTEGER PRIMARY KEY CHECK(id=1), schema_version INTEGER NOT NULL, record_codec INTEGER NOT NULL, identity_codec INTEGER NOT NULL, namespace BLOB NOT NULL CHECK(length(namespace)=16), boot BLOB NOT NULL CHECK(length(boot)=8), revision BLOB NOT NULL CHECK(length(revision)=8), memory_scope BLOB NOT NULL CHECK(length(memory_scope)=8), image_digest BLOB NOT NULL CHECK(length(image_digest)=32))";
const SECTIONS: &str = "CREATE TABLE foundation_sections (name TEXT PRIMARY KEY NOT NULL, payload BLOB NOT NULL, digest BLOB NOT NULL CHECK(length(digest)=32))";
const NAMES: [&str; 10] = [
    "resources",
    "computations",
    "slots",
    "records",
    "attempts",
    "lifecycle",
    "providers",
    "workloads",
    "workload_counter",
    "executions",
];
pub(crate) struct SqliteFoundation {
    connection: Connection,
    pub(crate) recovering: bool,
    #[cfg(test)]
    pub(crate) pause_enabled: bool,
    pub(crate) commit_started: bool,
    pub(crate) transaction_ns: u64,
    pub(crate) commit_ns: u64,
    pub(crate) serialization_ns: u64,
    pub(crate) logical_write_bytes: usize,
    pub(crate) journal_bytes: u64,
}
fn exact_u64(v: Vec<u8>) -> Result<u64> {
    Ok(u64::from_be_bytes(v.try_into().map_err(|_| {
        FoundationError::Invalid("u64 storage width")
    })?))
}
fn sections(image: &DomainImage) -> Result<Vec<(&'static str, Vec<u8>)>> {
    let sections = vec![
        ("resources", codec::encode(&image.resources)?),
        ("computations", codec::encode(&image.computations)?),
        ("slots", codec::encode(&image.slots)?),
        ("records", codec::encode(&image.records)?),
        ("attempts", codec::encode(&image.attempts)?),
        ("lifecycle", codec::encode(&image.lifecycle)?),
        ("providers", codec::encode(&image.providers)?),
        ("workloads", codec::encode(&image.workloads)?),
        ("workload_counter", codec::encode(&image.next_workload)?),
        ("executions", codec::encode(&image.executions)?),
    ];
    #[cfg(feature = "dependency-equivalence")]
    let sections = {
        let mut sections = sections;
        if let Some(eq) = &image.equivalence {
            sections.push(("equivalence", codec::encode(&(1u64, eq.clone()))?));
        }
        sections
    };
    Ok(sections)
}
impl SqliteFoundation {
    pub(crate) fn raw(&self) -> &Connection {
        &self.connection
    }
    pub fn create(path: &Path, image: &DomainImage) -> Result<Self> {
        Self::initialize(path, image, false)
    }
    pub(crate) fn initialize(path: &Path, image: &DomainImage, owned_empty: bool) -> Result<Self> {
        image.validate()?;
        // Explicit create_new; existing empty/invalid files are NEVER reset.
        if !owned_empty {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            drop(file);
        }
        let mut connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        Self::configure(&connection, false)?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(META)?;
        tx.execute_batch(SECTIONS)?;
        tx.pragma_update(None, "application_id", APP_ID)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION as i64)?;
        Self::write(
            &tx,
            image,
            None,
            #[cfg(test)]
            None,
        )?;
        tx.commit()?;
        Ok(Self {
            connection,
            recovering: false,
            #[cfg(test)]
            pause_enabled: true,
            commit_started: false,
            transaction_ns: 0,
            commit_ns: 0,
            serialization_ns: 0,
            logical_write_bytes: 0,
            journal_bytes: 0,
        })
    }
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        Self::schema(&connection)?;
        Self::configure(&connection, true)?;
        let value = Self {
            connection,
            recovering: false,
            #[cfg(test)]
            pause_enabled: true,
            commit_started: false,
            transaction_ns: 0,
            commit_ns: 0,
            serialization_ns: 0,
            logical_write_bytes: 0,
            journal_bytes: 0,
        };
        value.read()?;
        Ok(value)
    }
    fn configure(c: &Connection, existing: bool) -> Result<()> {
        require(rusqlite::version_number() == 3_054_001, "SQLite fix level")?;
        let mode: String = c.query_row(
            if existing {
                "PRAGMA journal_mode"
            } else {
                "PRAGMA journal_mode=DELETE"
            },
            [],
            |r| r.get(0),
        )?;
        if mode != "delete" {
            return Err(FoundationError::Unsupported("DELETE journal mode required"));
        }
        c.pragma_update(None, "synchronous", "EXTRA")?;
        let sync: i64 = c.pragma_query_value(None, "synchronous", |r| r.get(0))?;
        require(sync == 3, "EXTRA unavailable")?;
        c.pragma_update(None, "foreign_keys", true)?;
        c.pragma_update(None, "fullfsync", true)?;
        Ok(())
    }
    fn schema(c: &Connection) -> Result<()> {
        let app: i64 = c.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if app != APP_ID || version != SCHEMA_VERSION as i64 {
            return Err(FoundationError::Unsupported("application/schema"));
        }
        let rows = c
            .prepare(
                "SELECT name,sql FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*' ORDER BY name",
            )?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        require(
            rows == vec![
                ("foundation_meta".into(), META.into()),
                ("foundation_sections".into(), SECTIONS.into()),
            ],
            "schema definition changed",
        )?;
        let integrity: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        require(integrity == "ok", "SQLite integrity")?;
        Ok(())
    }
    fn write(
        c: &Connection,
        image: &DomainImage,
        previous: Option<&DomainImage>,
        #[cfg(test)] pause_point: Option<&str>,
    ) -> Result<(u64, usize)> {
        let serialization = std::time::Instant::now();
        let section_data = sections(image)?
            .into_iter()
            .filter(|(name, _)| {
                previous.is_none_or(|old| match *name {
                    "resources" => old.resources != image.resources,
                    "computations" => old.computations != image.computations,
                    "slots" => old.slots != image.slots,
                    "records" => old.records != image.records,
                    "attempts" => old.attempts != image.attempts,
                    "lifecycle" => old.lifecycle != image.lifecycle,
                    "providers" => old.providers != image.providers,
                    "workloads" => old.workloads != image.workloads,
                    "workload_counter" => old.next_workload != image.next_workload,
                    "executions" => old.executions != image.executions,
                    #[cfg(feature = "dependency-equivalence")]
                    "equivalence" => old.equivalence != image.equivalence,
                    _ => unreachable!("private section inventory"),
                })
            })
            .collect::<Vec<_>>();
        let image_data = codec::encode(image)?;
        let bytes = section_data.iter().map(|(_, b)| b.len()).sum();
        let elapsed = serialization.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        let i = &image.identity;
        c.execute(
            "INSERT OR REPLACE INTO foundation_meta VALUES(1,?,?,?,?,?,?,?,?)",
            params![
                SCHEMA_VERSION as i64,
                image.record_codec() as i64,
                IDENTITY_CODEC as i64,
                i.namespace.as_slice(),
                i.boot.to_be_bytes().as_slice(),
                i.revision.to_be_bytes().as_slice(),
                i.captured_memory_scope.to_be_bytes().as_slice(),
                checksum(image_data).as_slice()
            ],
        )?;
        for (name, data) in section_data {
            c.execute(
                "INSERT OR REPLACE INTO foundation_sections VALUES(?,?,?)",
                params![name, data, checksum(&data).as_slice()],
            )?;
            #[cfg(test)]
            if let Some(point) = pause_point {
                crate::persistence::driver::crash_pause(point);
            }
        }
        Ok((elapsed, bytes))
    }
    pub fn read(&self) -> Result<DomainImage> {
        let tx = self.connection.unchecked_transaction()?;
        let image = Self::read_from(&tx)?;
        tx.commit()?;
        Ok(image)
    }
    fn read_from(c: &Connection) -> Result<DomainImage> {
        Self::schema(c)?;
        let row=c.query_row("SELECT schema_version,record_codec,identity_codec,namespace,boot,revision,memory_scope,image_digest FROM foundation_meta WHERE id=1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,Vec<u8>>(3)?,r.get::<_,Vec<u8>>(4)?,r.get::<_,Vec<u8>>(5)?,r.get::<_,Vec<u8>>(6)?,r.get::<_,Vec<u8>>(7)?)))?;
        if row.0 != SCHEMA_VERSION as i64
            || !([1, RECORD_CODEC as i64].contains(&row.1)
                || (cfg!(feature = "experimental-durable-equivalence")
                    && row.1 == EQUIVALENCE_RECORD_CODEC as i64))
            || row.2 != IDENTITY_CODEC as i64
        {
            return Err(FoundationError::Unsupported("schema/record/identity codec"));
        }
        let meta_count: i64 =
            c.query_row("SELECT count(*) FROM foundation_meta", [], |r| r.get(0))?;
        require(meta_count == 1, "metadata cardinality")?;
        let rows = c
            .prepare("SELECT name,payload,digest FROM foundation_sections ORDER BY name")?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (r.get::<_, Vec<u8>>(1)?, r.get::<_, Vec<u8>>(2)?),
                ))
            })?
            .collect::<std::result::Result<std::collections::BTreeMap<_, _>, _>>()?;
        require(
            rows.len() == NAMES.len() + usize::from(row.1 == EQUIVALENCE_RECORD_CODEC as i64)
                && NAMES.iter().all(|k| rows.contains_key(*k))
                && (row.1 != EQUIVALENCE_RECORD_CODEC as i64 || rows.contains_key("equivalence")),
            "section inventory",
        )?;
        let rows = rows
            .into_iter()
            .map(|(name, (data, digest))| {
                require(
                    checksum(&data).as_slice() == digest.as_slice(),
                    "section checksum",
                )?;
                Ok((name, data))
            })
            .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
        let i = DomainImage {
            #[cfg(feature = "dependency-equivalence")]
            equivalence: if row.1 == EQUIVALENCE_RECORD_CODEC as i64 {
                let (version, eq): (u64, crate::equivalence::EquivalenceState) =
                    codec::decode(&rows["equivalence"])?;
                require(version == 1, "equivalence section version")?;
                Some(eq)
            } else {
                None
            },
            identity: IdentityContext {
                namespace: row
                    .3
                    .try_into()
                    .map_err(|_| FoundationError::Invalid("namespace width"))?,
                boot: exact_u64(row.4)?,
                revision: exact_u64(row.5)?,
                captured_memory_scope: exact_u64(row.6)?,
            },
            resources: codec::decode(&rows["resources"])?,
            computations: codec::decode(&rows["computations"])?,
            slots: codec::decode(&rows["slots"])?,
            records: codec::decode(&rows["records"])?,
            attempts: codec::decode(&rows["attempts"])?,
            lifecycle: codec::decode(&rows["lifecycle"])?,
            providers: codec::decode(&rows["providers"])?,
            workloads: codec::decode(&rows["workloads"])?,
            next_workload: codec::decode(&rows["workload_counter"])?,
            executions: codec::decode(&rows["executions"])?,
        };
        require(
            checksum(codec::encode(&i)?).as_slice() == row.7.as_slice(),
            "image checksum",
        )?;
        require(
            row.1 != 1
                || i.executions
                    .values()
                    .all(|e| e.phase != ExecutionPhase::Interrupted),
            "interrupted tag in legacy codec",
        )?;
        i.validate()?;
        Ok(i)
    }
    pub fn replace(&mut self, expected: u64, image: &DomainImage) -> Result<()> {
        self.replace_bound(expected, image, None)
    }
    pub(crate) fn replace_bound(
        &mut self,
        expected: u64,
        image: &DomainImage,
        binding: Option<&DomainImage>,
    ) -> Result<()> {
        self.commit_started = false;
        self.transaction_ns = 0;
        self.commit_ns = 0;
        image.validate()?;
        let started = std::time::Instant::now();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous = Self::read_from(&tx)?;
        require(
            binding.is_none_or(|b| b == &previous),
            "cached authority/storage divergence",
        )?;
        require(
            previous.identity.revision == expected
                && image.identity.revision
                    == expected
                        .checked_add(1)
                        .ok_or(FoundationError::Invalid("revision exhausted"))?,
            "stale checkpoint revision",
        )?;
        require(
            image.identity.namespace == previous.identity.namespace
                && image.identity.boot >= previous.identity.boot
                && image.identity.captured_memory_scope == previous.identity.captured_memory_scope,
            "checkpoint identity lineage",
        )?;
        #[cfg(feature = "dependency-equivalence")]
        super::equivalence::transition(&previous, image)?;
        for (id, r) in &previous.records {
            if let Some(next) = image.records.get(id) {
                require(next == r, "immutable history rewrite")?;
            }
        }
        for (id, obs) in &previous.resources {
            let next = image
                .resources
                .get(id)
                .ok_or(FoundationError::Invalid("resource floor deleted"))?;
            require(
                next.generation >= obs.generation
                    && (next.generation != obs.generation || next == obs),
                "resource floor regression",
            )?;
        }
        for (id, p) in &previous.providers {
            let next = image
                .providers
                .get(id)
                .ok_or(FoundationError::Invalid("provider floor deleted"))?;
            require(
                next.generation >= p.generation && (next.generation != p.generation || next == p),
                "provider floor regression",
            )?;
        }
        for (slot, p) in &previous.slots {
            let next = image
                .slots
                .get(slot)
                .ok_or(FoundationError::Invalid("slot floor deleted"))?;
            require(
                next.generation >= p.generation && (next.generation != p.generation || next == p),
                "slot floor regression",
            )?;
        }
        for (id, p) in &previous.computations {
            let next = image
                .computations
                .get(id)
                .ok_or(FoundationError::Invalid("computation floor deleted"))?;
            require(
                next.generation >= p.generation && next.execution == p.execution,
                "computation floor/classification",
            )?;
        }
        for (kind, serial) in &image.lifecycle.outstanding {
            let index = match kind {
                crate::IdentityKind::Attempt => 0,
                crate::IdentityKind::Artifact => 1,
                crate::IdentityKind::Execution => 2,
            };
            require(
                *serial > previous.lifecycle.issued[index]
                    || previous.lifecycle.outstanding.contains(&(*kind, *serial)),
                "spent reservation resurrection",
            )?;
        }
        for n in 0..3 {
            require(
                image.lifecycle.issued[n] >= previous.lifecycle.issued[n],
                "identity floor regression",
            )?;
        }
        require(
            previous.lifecycle.legacy.is_subset(&image.lifecycle.legacy)
                && image.lifecycle.clock >= previous.lifecycle.clock
                && image.next_workload >= previous.next_workload,
            "replay/order/workload floor regression",
        )?;
        let (serialization_ns, bytes) = Self::write(
            &tx,
            image,
            Some(&previous),
            #[cfg(test)]
            if self.pause_enabled {
                Some(if self.recovering {
                    "during_recovery_sections"
                } else {
                    "during_sections"
                })
            } else {
                None
            },
        )?;
        self.serialization_ns = serialization_ns;
        self.logical_write_bytes = bytes;
        self.journal_bytes = tx
            .path()
            .and_then(|p| std::fs::metadata(format!("{p}-journal")).ok())
            .map_or(0, |m| m.len());
        #[cfg(test)]
        if self.pause_enabled {
            crate::persistence::driver::crash_pause(if self.recovering {
                "recovery_before_commit"
            } else {
                "before_commit"
            });
        }
        self.transaction_ns = started.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        self.commit_started = true;
        let commit = std::time::Instant::now();
        tx.commit()?;
        self.commit_ns = commit.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        #[cfg(test)]
        if self.pause_enabled {
            crate::persistence::driver::crash_pause(if self.recovering {
                "recovery_after_commit"
            } else {
                "after_commit"
            });
        }
        Ok(())
    }
}
