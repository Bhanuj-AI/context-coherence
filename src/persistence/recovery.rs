//! Durable lifecycle and boot-local readiness. No execution or trust restoration.
use super::{
    driver::{DurableState, Fault},
    model::*,
    ownership::{self, OwnerGuard},
    sqlite::SqliteFoundation,
};
use crate::engine::SalsaEngine;
use crate::store::{Attempt, State};
use crate::{
    ArtifactId, AttemptId, Coherence, ComputationRecord, Error, LifecycleConfig, Observation,
    ResourceId, ResourceVersion,
};
use std::{
    collections::{BTreeSet, VecDeque},
    path::Path,
    sync::atomic::Ordering,
};
#[derive(Clone, Debug, Default)]
pub(crate) struct RecoveryState {
    pub equivalence_acknowledgment: bool,
    pub sources: BTreeSet<ResourceId>,
    pub providers: BTreeSet<String>,
}
impl RecoveryState {
    pub(crate) fn ready(&self) -> bool {
        !self.equivalence_acknowledgment && self.sources.is_empty() && self.providers.is_empty()
    }
    pub(crate) fn provider_decision(&self, name: &str) -> Result<(), Error> {
        if !self.ready() && !self.providers.contains(name) {
            return Err(Error::InvalidReconciliation);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityReadiness {
    Ready,
    RecoveryRequired,
    Faulted,
    Closed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorityStatus {
    pub readiness: AuthorityReadiness,
    pub durable: bool,
    pub namespace: Option<String>,
    pub boot: Option<u64>,
    pub pending_sources: Vec<ResourceId>,
    pub pending_providers: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalArtifact {
    pub record: Option<ComputationRecord>,
    pub identity_fenced: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoricalAttemptState {
    Pending,
    Completed,
    Failed,
    Abandoned,
    UnknownOrCollected,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalAttempt {
    pub state: HistoricalAttemptState,
    pub retained_artifacts: Vec<ArtifactId>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageStatistics {
    pub sqlite_version: String,
    pub logical_image_bytes: u64,
    pub database_bytes: u64,
    pub journal_bytes: u64,
    pub owner_file_bytes: u64,
    pub observed_store_bytes: u64,
    pub page_size: u64,
    pub pages: u64,
    pub free_pages: u64,
    pub available_bytes: u64,
    pub compaction_headroom_bytes: u64,
}
pub(crate) fn map_error(e: super::FoundationError) -> Error {
    match e {
        super::FoundationError::Unsupported(s) => Error::UnsupportedStorage(s.into()),
        super::FoundationError::Sqlite(e)
            if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) =>
        {
            Error::StorageCapacity
        }
        other => Error::StorageError(format!("{other:?}")),
    }
}
fn backend(sqlite: SqliteFoundation, image: DomainImage, owner: OwnerGuard) -> DurableState {
    DurableState {
        sqlite,
        image,
        fault: None,
        transactions: 1,
        logical_bytes: 0,
        journal_bytes: 0,
        samples: VecDeque::new(),
        inject: Default::default(),
        owner: Some(owner),
    }
}
pub(crate) fn create(path: &Path, config: LifecycleConfig) -> Result<Coherence, Error> {
    create_inner(path, config, None)
}
fn create_inner(
    path: &Path,
    config: LifecycleConfig,
    limits: Option<(usize, usize)>,
) -> Result<Coherence, Error> {
    if limits.is_some() && !cfg!(feature = "experimental-durable-equivalence") {
        return Err(Error::UnsupportedStorage(
            "experimental feature required".into(),
        ));
    }
    if limits.is_some_and(|(w, g)| w == 0 || g == 0) {
        return Err(Error::UnsupportedStorage(
            "nonzero equivalence capacities required".into(),
        ));
    }
    let owner = OwnerGuard::acquire(path, true)?;
    let namespace = ownership::namespace()?;
    let mut state = State::<SalsaEngine>::default();
    state.lifecycle.config = config;
    #[cfg(feature = "experimental-durable-equivalence")]
    if let Some((max_witnesses, max_guard_entries)) = limits {
        if max_witnesses == 0 || max_guard_entries == 0 {
            return Err(Error::UnsupportedStorage(
                "nonzero equivalence capacities required".into(),
            ));
        }
        state.equivalence = Some(crate::equivalence::EquivalenceState::new(
            crate::equivalence::EquivalenceLimits {
                max_witnesses,
                max_guard_entries,
            },
        ));
    }
    state.lifecycle.namespace = Some(namespace);
    state.admission.incarnation = Some((namespace, 1));
    let image = DomainImage::capture(
        &state,
        IdentityContext {
            namespace,
            boot: 1,
            revision: 0,
            captured_memory_scope: 0,
        },
    )
    .map_err(map_error)?;
    let sqlite = SqliteFoundation::initialize(owner.path(), &image, true).map_err(map_error)?;
    state.durable = Some(backend(sqlite, image, owner));
    Ok(Coherence::from_state(state, true))
}
#[allow(clippy::field_reassign_with_default)]
fn state_from(image: &DomainImage) -> Result<State<SalsaEngine>, Error> {
    let mut state = State::<SalsaEngine>::default();
    state.lifecycle = image.replay_state();
    state.resources = image.resources.clone();
    state.latest = image
        .slots
        .iter()
        .map(|(k, s)| (k.clone(), s.artifact.clone()))
        .collect();
    state.slot_generations = image
        .slots
        .iter()
        .map(|(k, s)| (k.clone(), s.generation))
        .collect();
    state.computation_generations = image
        .computations
        .iter()
        .map(|(k, c)| (k.clone(), c.generation))
        .collect();
    state.records = image.records.clone();
    #[cfg(feature = "dependency-equivalence")]
    {
        state.equivalence = image.equivalence.clone();
    }
    state.attempts = image
        .attempts
        .iter()
        .map(|(k, a)| {
            Ok((
                k.clone(),
                match a {
                    AttemptImage::Completed => Attempt::Completed,
                    AttemptImage::Abandoned => Attempt::Abandoned,
                    AttemptImage::Failed => Attempt::Failed,
                    AttemptImage::Pending(_) => return Err(Error::EngineInvariant),
                },
            ))
        })
        .collect::<Result<_, Error>>()?;
    for (i, slot) in state.latest.keys().enumerate() {
        state
            .engine_keys
            .insert(slot.clone(), format!("\0co2-output:{}", i + 1).into());
    }
    state.next_engine_id = state.latest.len() as u64;
    state.admission.incarnation = Some((image.identity.namespace, image.identity.boot));
    state.admission.providers = image
        .providers
        .iter()
        .map(|(k, p)| {
            (
                k.clone(),
                crate::local_admission::Provider {
                    generation: p.generation,
                    active: p.active,
                    profiles: p.profiles.clone(),
                },
            )
        })
        .collect();
    state.admission.workloads = image.workloads.clone();
    state.admission.next_workload = image.next_workload;
    state.admission.history_journal = image.executions.clone();
    state.engine = state.rebuild_engine()?;
    state.rebuild_structure()?;
    #[cfg(feature = "dependency-equivalence")]
    if state.equivalence.is_some() {
        state.action_plan(crate::PlanPolicy::default())?;
    }
    state.recovery = RecoveryState {
        equivalence_acknowledgment: image.record_codec() == EQUIVALENCE_RECORD_CODEC,
        sources: image
            .resources
            .keys()
            .filter(|r| !r.as_str().starts_with("\0co2-control:"))
            .cloned()
            .collect(),
        providers: image
            .providers
            .iter()
            .filter(|(_, p)| p.active)
            .map(|(id, _)| id.clone())
            .collect(),
    };
    Ok(state)
}
pub(crate) fn open(path: &Path) -> Result<Coherence, Error> {
    open_inner(path, false)
}
fn open_inner(path: &Path, equivalence: bool) -> Result<Coherence, Error> {
    let owner = OwnerGuard::acquire(path, false)?;
    let mut sqlite = SqliteFoundation::open(owner.path()).map_err(map_error)?;
    let previous = sqlite.read().map_err(map_error)?;
    if previous.identity.captured_memory_scope != 0 {
        return Err(Error::UnsupportedStorage(
            "in-memory authority images cannot be imported".into(),
        ));
    }
    if (previous.record_codec() == EQUIVALENCE_RECORD_CODEC) != equivalence {
        return Err(Error::UnsupportedStorage(
            "explicit matching strict/equivalence open required; no conversion".into(),
        ));
    }
    let mut recovered = previous.clone();
    recovered.identity.boot = recovered
        .identity
        .boot
        .checked_add(1)
        .ok_or(Error::GenerationExhausted)?;
    recovered.identity.revision = recovered
        .identity
        .revision
        .checked_add(1)
        .ok_or(Error::GenerationExhausted)?;
    recovered.lifecycle.outstanding.clear();
    for attempt in recovered.attempts.values_mut() {
        if matches!(attempt, AttemptImage::Pending(_)) {
            *attempt = AttemptImage::Abandoned
        }
    }
    for run in recovered.executions.values_mut() {
        if matches!(
            run.phase,
            ExecutionPhase::Prepared | ExecutionPhase::Running | ExecutionPhase::Verified
        ) {
            run.phase = ExecutionPhase::Interrupted
        }
    }
    #[cfg(feature = "dependency-equivalence")]
    if let Some(eq) = &mut recovered.equivalence {
        eq.pending.clear();
    }
    recovered.validate().map_err(map_error)?;
    let mut state = state_from(&recovered)?;
    sqlite.recovering = true;
    sqlite
        .replace_bound(previous.identity.revision, &recovered, Some(&previous))
        .map_err(map_error)?;
    sqlite.recovering = false;
    #[cfg(test)]
    super::driver::crash_pause("recovery_before_install");
    state.durable = Some(backend(sqlite, recovered, owner));
    let core = Coherence::from_state(state, true);
    #[cfg(test)]
    super::driver::crash_pause("recovery_after_install");
    Ok(core)
}
impl Coherence {
    /// Experimental native-only fresh authority; no strict-store conversion or SDK exposure.
    #[cfg(feature = "experimental-durable-equivalence")]
    pub fn create_durable_with_dependency_equivalence(
        path: impl AsRef<Path>,
        config: LifecycleConfig,
        limits: crate::equivalence::EquivalenceLimits,
    ) -> Result<Self, Error> {
        create_inner(
            path.as_ref(),
            config,
            Some((limits.max_witnesses, limits.max_guard_entries)),
        )
    }
    #[cfg(feature = "experimental-durable-equivalence")]
    pub fn open_durable_with_dependency_equivalence(path: impl AsRef<Path>) -> Result<Self, Error> {
        open_inner(path.as_ref(), true)
    }
    /// Boot-local host acknowledgment after source reconciliation/provider decisions and full audit.
    #[cfg(feature = "experimental-durable-equivalence")]
    pub fn acknowledge_durable_equivalence_recovery(&self) -> Result<(), Error> {
        if !self.durable_mode {
            return Err(Error::InvalidReconciliation);
        }
        self.mutate_admin(|s| {
            if s.equivalence.is_none()
                || !s.recovery.equivalence_acknowledgment
                || !s.recovery.sources.is_empty()
                || !s.recovery.providers.is_empty()
            {
                return Err(Error::InvalidReconciliation);
            }
            s.action_plan(crate::PlanPolicy::default())?;
            s.recovery.equivalence_acknowledgment = false;
            Ok(())
        })
    }

    /// Explicit owner revocation, also available without a runtime installation.
    pub fn revoke_provider(&self, provider: &str) -> Result<(), Error> {
        self.revoke_local(provider)
    }
    pub fn create_durable(path: impl AsRef<Path>, config: LifecycleConfig) -> Result<Self, Error> {
        create(path.as_ref(), config)
    }
    pub fn open_durable(path: impl AsRef<Path>) -> Result<Self, Error> {
        open(path.as_ref())
    }
    pub fn authority_status(&self) -> Result<AuthorityStatus, Error> {
        self.check_process()?;
        if self.closed.load(Ordering::Acquire) {
            return Ok(AuthorityStatus {
                readiness: AuthorityReadiness::Closed,
                durable: self.durable_mode,
                namespace: None,
                boot: None,
                pending_sources: vec![],
                pending_providers: vec![],
            });
        }
        let mut s = match self.state.lock() {
            Ok(s) => s,
            Err(_) => {
                return Ok(AuthorityStatus {
                    readiness: AuthorityReadiness::Faulted,
                    durable: self.durable_mode,
                    namespace: None,
                    boot: None,
                    pending_sources: vec![],
                    pending_providers: vec![],
                });
            }
        };
        if self.closed.load(Ordering::Acquire) {
            return Ok(AuthorityStatus {
                readiness: AuthorityReadiness::Closed,
                durable: self.durable_mode,
                namespace: None,
                boot: None,
                pending_sources: vec![],
                pending_providers: vec![],
            });
        }
        if let Some(d) = s.durable.as_mut()
            && d.owner.as_ref().is_some_and(|o| o.verify().is_err())
        {
            d.fault = Some(Fault::Lineage);
        }
        let d = s.durable.as_ref();
        Ok(AuthorityStatus {
            readiness: if d.is_some_and(|d| d.fault.is_some()) {
                AuthorityReadiness::Faulted
            } else if s.recovery.ready() {
                AuthorityReadiness::Ready
            } else {
                AuthorityReadiness::RecoveryRequired
            },
            durable: d.is_some(),
            namespace: d.map(|d| {
                d.image
                    .identity
                    .namespace
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect()
            }),
            boot: d.map(|d| d.image.identity.boot),
            pending_sources: s.recovery.sources.iter().cloned().collect(),
            pending_providers: s.recovery.providers.iter().cloned().collect(),
        })
    }
    /// Host assertion that the supplied version matches the currently observed source.
    /// Always advances generation, even when labels match; no continuity shortcut.
    pub fn reconcile_source(
        &self,
        resource: ResourceId,
        version: ResourceVersion,
    ) -> Result<Observation, Error> {
        self.mutate_admin(|s| {
            if !s.recovery.sources.contains(&resource) || version.as_str().is_empty() {
                return Err(Error::InvalidReconciliation);
            }
            s.lifecycle.text(version.as_str())?;
            let old = s.resources.get(&resource).ok_or(Error::EngineInvariant)?;
            let generation = old
                .generation
                .checked_add(1)
                .ok_or(Error::GenerationExhausted)?;
            let next = Observation {
                resource: resource.clone(),
                version,
                generation,
            };
            use crate::engine::DependencyEngine;
            s.engine.resource_changed(&resource, generation);
            s.resources.insert(resource.clone(), next.clone());
            s.recovery.sources.remove(&resource);
            Ok(next)
        })
    }
    /// Historical data only. Absence means no retained record, never proof of nonpublication.
    pub fn historical_artifact(&self, artifact: &ArtifactId) -> Result<HistoricalArtifact, Error> {
        let s = self.lock_admin()?;
        Ok(HistoricalArtifact {
            record: s.records.get(artifact).map(|r| r.as_ref().clone()),
            identity_fenced: s.lifecycle.was_consumed(
                s.admission.authority,
                crate::IdentityKind::Artifact,
                artifact.as_str(),
            ),
        })
    }
    pub fn historical_attempt(&self, attempt: &AttemptId) -> Result<HistoricalAttempt, Error> {
        let s = self.lock_admin()?;
        Ok(HistoricalAttempt {
            state: match s.attempts.get(attempt) {
                Some(Attempt::Pending(_)) => HistoricalAttemptState::Pending,
                Some(Attempt::Completed) => HistoricalAttemptState::Completed,
                Some(Attempt::Failed) => HistoricalAttemptState::Failed,
                Some(Attempt::Abandoned) => HistoricalAttemptState::Abandoned,
                None => HistoricalAttemptState::UnknownOrCollected,
            },
            retained_artifacts: s
                .records
                .values()
                .filter(|r| &r.invocation.attempt == attempt)
                .map(|r| r.artifact.id.clone())
                .collect(),
        })
    }
    pub fn storage_statistics(&self) -> Result<StorageStatistics, Error> {
        let s = self.lock_admin()?;
        statistics_for(&s)
    }
    pub fn compact(&self) -> Result<StorageStatistics, Error> {
        let mut s = self.lock()?;
        let headroom = statistics_for(&s)?;
        if headroom.available_bytes < headroom.compaction_headroom_bytes {
            return Err(Error::StorageCapacity);
        }
        let d = s
            .durable
            .as_mut()
            .ok_or_else(|| Error::UnsupportedStorage("not a durable authority".into()))?;
        if d.sqlite.raw().execute_batch("VACUUM").is_err()
            || !d.sqlite.read().is_ok_and(|i| i == d.image)
        {
            d.fault = Some(Fault::Lineage);
            return Err(Error::AuthorityFaulted);
        }
        statistics_for(&s)
    }
}

fn statistics_for(s: &State<SalsaEngine>) -> Result<StorageStatistics, Error> {
    let d = s
        .durable
        .as_ref()
        .ok_or_else(|| Error::UnsupportedStorage("not a durable authority".into()))?;
    let owner = d.owner.as_ref().ok_or(Error::EngineInvariant)?;
    let path = owner.path();
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let database_bytes = size(path);
    let journal_bytes = size(&std::path::PathBuf::from(format!(
        "{}-journal",
        path.display()
    )));
    let owner_file_bytes = owner.owner_bytes()?;
    let read = |name: &str| {
        d.sqlite
            .raw()
            .pragma_query_value(None, name, |r| r.get::<_, i64>(0))
            .map_err(|e| map_error(e.into()))
            .and_then(|n| u64::try_from(n).map_err(|_| Error::EngineInvariant))
    };
    Ok(StorageStatistics {
        sqlite_version: d
            .sqlite
            .raw()
            .query_row("SELECT sqlite_version()", [], |r| r.get(0))
            .map_err(|e| map_error(e.into()))?,
        logical_image_bytes: super::codec::encode(&d.image).map_err(map_error)?.len() as u64,
        database_bytes,
        journal_bytes,
        owner_file_bytes,
        observed_store_bytes: database_bytes
            .saturating_add(journal_bytes)
            .saturating_add(owner_file_bytes),
        page_size: read("page_size")?,
        pages: read("page_count")?,
        free_pages: read("freelist_count")?,
        available_bytes: owner.available_bytes()?,
        compaction_headroom_bytes: database_bytes
            .saturating_mul(3)
            .saturating_add(8 * 1024 * 1024),
    })
}
