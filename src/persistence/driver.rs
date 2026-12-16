//! Shared transactional mutation driver; ownership and recovery live in recovery.rs.
use super::{codec, model::*, sqlite::SqliteFoundation};
#[cfg(any(test, feature = "durable-authority-tests"))]
use crate::LifecycleConfig;
use crate::engine::SalsaEngine;
use crate::store::State;
use crate::{Coherence, Error};
use std::collections::VecDeque;
#[cfg(any(test, feature = "durable-authority-tests"))]
use std::path::Path;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    Invariant,
    Lineage,
    UncertainCommit,
    Materialization,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Sample {
    pub preparation_ns: u64,
    pub engine_ns: u64,
    pub serialization_ns: u64,
    pub serialized_bytes: usize,
    pub transaction_ns: u64,
    pub commit_ns: u64,
    pub mutex_ns: u64,
    pub committed: bool,
    pub logical_write_bytes: usize,
    pub journal_bytes: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Inject {
    #[default]
    None,
    AmbiguousAfterCommit,
    Materialization,
}
pub(crate) struct DurableState {
    pub fault: Option<Fault>,
    pub(crate) sqlite: SqliteFoundation,
    pub image: DomainImage,
    pub transactions: u64,
    pub logical_bytes: u64,
    pub journal_bytes: u64,
    pub samples: VecDeque<Sample>,
    pub inject: Inject,
    pub owner: Option<super::ownership::OwnerGuard>,
}
fn ns(t: Instant) -> u64 {
    t.elapsed().as_nanos().min(u64::MAX as u128) as u64
}
fn fault(state: &mut State<SalsaEngine>, why: Fault) -> Error {
    state.durable.as_mut().expect("durable driver").fault = Some(why);
    Error::AuthorityFaulted
}
/// Private validation alias for the supported owned-create path. Fault-injection
/// helpers remain limited to native tests and are never forwarded by the SDK.
#[cfg(any(test, feature = "durable-authority-tests"))]
pub(crate) fn fresh(path: &Path, config: LifecycleConfig) -> Result<Coherence, Error> {
    super::recovery::create(path, config)
}
/// One original mutex spans candidate validation, SQL commit and installation.
/// operation is trusted Core code on deeply-owned state, never external execution.
pub(crate) fn apply<T>(
    original: &mut State<SalsaEngine>,
    operation: impl FnOnce(&mut State<SalsaEngine>) -> Result<T, Error>,
) -> Result<T, Error> {
    apply_prepared(original, false, operation)
}
/// The narrower closure cannot mutate graph inputs, broker state or records.
/// All other durable work still uses the full candidate path.
pub(crate) fn apply_lifecycle<T>(
    original: &mut State<SalsaEngine>,
    operation: impl FnOnce(&mut crate::lifecycle::LifecycleState, u64) -> Result<T, Error>,
) -> Result<T, Error> {
    apply_prepared(original, true, |s| {
        operation(&mut s.lifecycle, s.admission.authority)
    })
}
fn apply_prepared<T>(
    original: &mut State<SalsaEngine>,
    lifecycle_only: bool,
    operation: impl FnOnce(&mut State<SalsaEngine>) -> Result<T, Error>,
) -> Result<T, Error> {
    #[cfg(feature = "dependency-equivalence")]
    let lifecycle_only = lifecycle_only && original.equivalence.is_none();
    let held = Instant::now();
    let mut sample = Sample::default();
    let prepare = Instant::now();
    let (mut candidate, engine_ns) = (if lifecycle_only {
        original.fork_lifecycle_measured()
    } else {
        original.fork_measured()
    })
    .map_err(|_| fault(original, Fault::Invariant))?;
    sample.engine_ns = engine_ns;
    let outcome = operation(&mut candidate);
    #[cfg(feature = "dependency-equivalence")]
    if candidate.equivalence.is_some()
        && candidate.action_plan(crate::PlanPolicy::default()).is_err()
    {
        return Err(fault(original, Fault::Invariant));
    }
    let d = original.durable.as_ref().expect("durable driver");
    let mut image = DomainImage::capture(&candidate, d.image.identity.clone())
        .map_err(|_| fault(original, Fault::Invariant))?;
    sample.preparation_ns = ns(prepare);
    let changed = image != original.durable.as_ref().unwrap().image;
    if changed {
        image.identity.revision = image
            .identity
            .revision
            .checked_add(1)
            .ok_or_else(|| fault(original, Fault::Invariant))?;
        let serialization = Instant::now();
        // Pre-encode before SQL for invariant/size validation and instrumentation.
        // SQLite's section/checksum encoding still runs within its transaction.
        sample.serialized_bytes = codec::encode(&image)
            .map_err(|_| fault(original, Fault::Invariant))?
            .len();
        sample.serialization_ns = ns(serialization);
        let d = original.durable.as_mut().unwrap();
        let expected = d.image.identity.revision;
        let result = d.sqlite.replace_bound(expected, &image, Some(&d.image));
        sample.transaction_ns = d.sqlite.transaction_ns;
        sample.commit_ns = d.sqlite.commit_ns;
        sample.serialization_ns = sample
            .serialization_ns
            .saturating_add(d.sqlite.serialization_ns);
        sample.logical_write_bytes = d.sqlite.logical_write_bytes;
        sample.journal_bytes = d.sqlite.journal_bytes;
        if let Err(error) = result {
            // Positive rollback confirmation, never infer it merely from an error.
            let confirmed = !d.sqlite.commit_started
                && matches!(error, super::FoundationError::Sqlite(_))
                && d.sqlite.raw().is_autocommit()
                && d.sqlite.read().is_ok_and(|i| i == d.image);
            if confirmed {
                if matches!(error, super::FoundationError::Sqlite(ref e) if e.sqlite_error_code()==Some(rusqlite::ErrorCode::DiskFull))
                {
                    return Err(Error::StorageCapacity);
                }
                return Err(Error::StorageRolledBack);
            }
            let why = if d.sqlite.commit_started {
                Fault::UncertainCommit
            } else {
                Fault::Lineage
            };
            return Err(fault(original, why));
        }
        d.transactions = d.transactions.saturating_add(1);
        d.logical_bytes = d
            .logical_bytes
            .saturating_add(d.sqlite.logical_write_bytes as u64);
        d.journal_bytes = d.journal_bytes.saturating_add(d.sqlite.journal_bytes);
        sample.committed = true;
        match std::mem::take(&mut d.inject) {
            Inject::AmbiguousAfterCommit => return Err(fault(original, Fault::UncertainCommit)),
            Inject::Materialization => return Err(fault(original, Fault::Materialization)),
            Inject::None => (),
        }
        d.image = image;
    }
    #[cfg(test)]
    if original.durable.as_ref().unwrap().sqlite.pause_enabled {
        crash_pause("before_install");
    }
    // Move, do not clone, the connection and control state. Candidate contains no
    // shared mutable engine/broker/installation objects. Records share only immutable
    // Arc ownership; mutable registries, snapshots and buffers remain owned.
    if lifecycle_only {
        // Transfer only after durable success/no-change. No shared mutable engine
        // exists during preparation; disposal/fault behavior stays common.
        std::mem::swap(&mut candidate.engine, &mut original.engine);
    }
    candidate.durable = original.durable.take();
    std::mem::swap(original, &mut candidate);
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(candidate))).is_err() {
        return Err(fault(original, Fault::Materialization));
    } // disposal before acknowledgement
    #[cfg(test)]
    if original.durable.as_ref().unwrap().sqlite.pause_enabled {
        crash_pause("after_install");
    }
    sample.mutex_ns = ns(held);
    let d = original.durable.as_mut().unwrap();
    if d.samples.len() == 256 {
        d.samples.pop_front();
    }
    d.samples.push_back(sample);
    outcome
}
#[cfg(test)]
pub(crate) fn crash_pause(point: &str) {
    if std::env::var("CO2_PRIVATE_CRASH_POINT").as_deref() == Ok(point) {
        std::fs::write(std::env::var("CO2_PRIVATE_CRASH_MARKER").unwrap(), point).unwrap();
        loop {
            std::thread::park();
        }
    }
}

/// Safe fault-state diagnostics: no planning, sources, artifacts or validity.
/// Revision is the cached materialization revision, not a claim about an
/// ambiguous SQLite commit. Closure consists of dropping all authority owners.
pub(crate) fn diagnostics(c: &Coherence) -> Result<(Option<Fault>, u64, u64), Error> {
    let s = c.state.lock().map_err(|_| Error::LockPoisoned)?;
    let d = s.durable.as_ref().ok_or(Error::EngineInvariant)?;
    Ok((d.fault, d.image.identity.revision, d.transactions))
}
