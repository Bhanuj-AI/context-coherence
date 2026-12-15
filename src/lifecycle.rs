//! Explicit, synchronous lifecycle management. No execution cancellation or persistence.
use crate::domain::*;
use crate::engine::{DependencyEngine, Input, SalsaEngine};
use crate::store::{Attempt, Coherence, State, slot_of};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum IdentityKind {
    Attempt,
    Artifact,
    Execution,
}
/// One authority-issued reservation, in the same order as its requested kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReservedIdentity {
    pub kind: IdentityKind,
    pub value: String,
}
impl IdentityKind {
    fn index(self) -> usize {
        match self {
            Self::Attempt => 0,
            Self::Artifact => 1,
            Self::Execution => 2,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Attempt => "attempt",
            Self::Artifact => "artifact",
            Self::Execution => "execution",
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RetentionPolicy {
    pub historical_artifacts: usize,
    pub terminal_attempts: usize,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LifecycleConfig {
    pub managed_identities: bool,
    pub retention: Option<RetentionPolicy>,
    pub max_resources: Option<usize>,
    pub max_computations: Option<usize>,
    pub max_outputs: Option<usize>,
    pub max_attempts: Option<usize>,
    pub max_records: Option<usize>,
    pub max_provider_runs: Option<usize>,
    pub max_providers: Option<usize>,
    pub max_legacy_identities: Option<usize>,
    pub max_outstanding_identities: Option<usize>,
    pub max_identifier_bytes: Option<usize>,
    pub max_value_bytes: Option<usize>,
    pub max_dependencies: Option<usize>,
    pub max_outputs_per_registration: Option<usize>,
    pub max_provider_accesses: Option<usize>,
    pub max_profiles: Option<usize>,
    pub max_workload_bytes: Option<usize>,
}
impl LifecycleConfig {
    /// All retained collections and variable-sized entries are capped. Cleanup is explicit.
    pub fn bounded() -> Self {
        Self {
            managed_identities: true,
            retention: Some(RetentionPolicy::default()),
            max_resources: Some(1024),
            max_computations: Some(256),
            max_outputs: Some(512),
            max_attempts: Some(128),
            max_records: Some(256),
            max_provider_runs: Some(128),
            max_providers: Some(16),
            max_legacy_identities: Some(0),
            max_outstanding_identities: Some(256),
            max_identifier_bytes: Some(4096),
            max_value_bytes: Some(1024 * 1024),
            max_dependencies: Some(256),
            max_outputs_per_registration: Some(64),
            max_provider_accesses: Some(4096),
            max_profiles: Some(32),
            max_workload_bytes: Some(65536),
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineStatistics {
    pub resource_inputs: usize,
    pub node_inputs: usize,
    pub edges: usize,
    pub measured_struct_slots: usize,
    pub measured_memos: usize,
    pub measured_fields_and_metadata_bytes: usize,
    pub measured_pages: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapacityUsage {
    pub retained: usize,
    pub limit: Option<usize>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LifecycleStatistics {
    pub active_attempts: usize,
    pub completed_attempts: usize,
    pub failed_attempts: usize,
    pub abandoned_attempts: usize,
    pub current_artifacts: usize,
    pub historical_artifacts: usize,
    pub retained_snapshots: usize,
    pub retained_evidence: usize,
    pub provider_runs: usize,
    pub active_provider_runs: usize,
    pub terminal_provider_runs: usize,
    pub active_providers: usize,
    pub revoked_providers: usize,
    pub workload_bindings: usize,
    pub legacy_replay_identities: usize,
    pub outstanding_identities: usize,
    pub issued_identities: u64,
    pub effective_edges: usize,
    pub logical_payload_bytes: usize,
    pub reclaimed_artifacts: u64,
    pub reclaimed_attempts: u64,
    pub reclaimed_runs: u64,
    pub collections: u64,
    pub engine_rebuilds: u64,
    pub capacity_rejections: u64,
    pub engine: EngineStatistics,
    pub capacities: BTreeMap<String, CapacityUsage>,
}
#[derive(Clone, Default)]
pub(crate) struct LifecycleState {
    #[cfg(feature = "persistence-sqlite")]
    pub(crate) namespace: Option<[u8; 16]>,
    pub config: LifecycleConfig,
    pub(crate) issued: [u64; 3],
    pub(crate) outstanding: BTreeSet<(IdentityKind, u64)>,
    pub(crate) legacy: BTreeSet<(IdentityKind, String)>,
    pub record_generations: BTreeMap<ArtifactId, u64>,
    pub record_order: BTreeMap<ArtifactId, u64>,
    pub attempt_order: BTreeMap<AttemptId, u64>,
    pub clock: u64,
    pub reclaimed_artifacts: u64,
    pub reclaimed_attempts: u64,
    pub reclaimed_runs: u64,
    pub collections: u64,
    pub engine_rebuilds: u64,
    pub capacity_rejections: u64,
}
impl LifecycleState {
    pub fn check(
        &mut self,
        category: &'static str,
        retained: usize,
        add: usize,
        limit: Option<usize>,
    ) -> Result<(), Error> {
        if limit.is_some_and(|n| retained.checked_add(add).is_none_or(|sum| sum > n)) {
            self.capacity_rejections = self.capacity_rejections.saturating_add(1);
            return Err(Error::CapacityExceeded(category.into()));
        }
        Ok(())
    }
    pub fn text(&mut self, text: &str) -> Result<(), Error> {
        self.check(
            "identifier_bytes",
            0,
            text.len(),
            self.config.max_identifier_bytes,
        )
    }
    pub fn value(&mut self, bytes: usize) -> Result<(), Error> {
        self.check("value_bytes", 0, bytes, self.config.max_value_bytes)
    }
    fn prefix(authority: u64, kind: IdentityKind) -> String {
        format!("\0co2-id:{authority}:{}:", kind.name())
    }
    fn identity_prefix(&self, authority: u64, kind: IdentityKind) -> String {
        #[cfg(feature = "persistence-sqlite")]
        if let Some(namespace) = self.namespace {
            let hex = namespace
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            return format!("\0co2-durable:2:{hex}:{}:", kind.name());
        }
        Self::prefix(authority, kind)
    }
    fn serial(&self, authority: u64, kind: IdentityKind, id: &str) -> Result<Option<u64>, Error> {
        let reserved = id.starts_with("\0co2-id:");
        #[cfg(feature = "persistence-sqlite")]
        let reserved = reserved || (self.namespace.is_some() && id.starts_with("\0co2-durable:"));
        if !reserved {
            return if self.config.managed_identities {
                Err(Error::InvalidIdentity)
            } else {
                Ok(None)
            };
        }
        let prefix = self.identity_prefix(authority, kind);
        let n = id
            .strip_prefix(&prefix)
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(Error::InvalidIdentity)?;
        if id != format!("{prefix}{n}") || n == 0 || n > self.issued[kind.index()] {
            return Err(Error::InvalidIdentity);
        }
        Ok(Some(n))
    }
    pub fn check_ids(
        &mut self,
        authority: u64,
        kind: IdentityKind,
        ids: &[&str],
    ) -> Result<(), Error> {
        self.check_mixed_ids(
            authority,
            &ids.iter().map(|id| (kind, *id)).collect::<Vec<_>>(),
        )
    }
    pub fn check_mixed_ids(
        &mut self,
        authority: u64,
        ids: &[(IdentityKind, &str)],
    ) -> Result<(), Error> {
        let mut legacy_add = 0;
        for &(kind, id) in ids {
            self.text(id)?;
            let used = match self.serial(authority, kind, id)? {
                Some(n) => !self.outstanding.contains(&(kind, n)),
                None => {
                    legacy_add += 1;
                    self.legacy.contains(&(kind, id.to_owned()))
                }
            };
            if used {
                return Err(match kind {
                    IdentityKind::Attempt => Error::DuplicateAttempt(id.into()),
                    IdentityKind::Artifact => Error::DuplicateArtifact(id.into()),
                    IdentityKind::Execution => Error::Admission(AdmissionFailure::Replay),
                });
            }
        }
        self.check(
            "legacy_identities",
            self.legacy.len(),
            legacy_add,
            self.config.max_legacy_identities,
        )
    }
    pub fn was_consumed(&self, authority: u64, kind: IdentityKind, id: &str) -> bool {
        match self.serial(authority, kind, id) {
            Ok(Some(n)) => !self.outstanding.contains(&(kind, n)),
            Ok(None) => self.legacy.contains(&(kind, id.to_owned())),
            Err(_) => false,
        }
    }
    pub fn burn_if_reserved(&mut self, authority: u64, kind: IdentityKind, id: &str) {
        if let Ok(Some(n)) = self.serial(authority, kind, id) {
            self.outstanding.remove(&(kind, n));
        }
    }
    pub fn consume(&mut self, authority: u64, kind: IdentityKind, id: &str) {
        match self
            .serial(authority, kind, id)
            .expect("preflight identity")
        {
            Some(n) => {
                self.outstanding.remove(&(kind, n));
            }
            None => {
                self.legacy.insert((kind, id.to_owned()));
            }
        }
    }
    fn allocate(&mut self, authority: u64, kind: IdentityKind) -> Result<String, Error> {
        self.check(
            "outstanding_identities",
            self.outstanding.len(),
            1,
            self.config.max_outstanding_identities,
        )?;
        let n = self.issued[kind.index()]
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        let id = format!("{}{n}", self.identity_prefix(authority, kind));
        self.text(&id)?;
        self.issued[kind.index()] = n;
        self.outstanding.insert((kind, n));
        Ok(id)
    }
    fn allocate_batch(
        &mut self,
        authority: u64,
        kinds: &[IdentityKind],
    ) -> Result<Vec<ReservedIdentity>, Error> {
        self.check(
            "outstanding_identities",
            self.outstanding.len(),
            kinds.len(),
            self.config.max_outstanding_identities,
        )?;
        let mut issued = self.issued;
        let mut reserved = Vec::with_capacity(kinds.len());
        // Preflight the complete request; on error only documented diagnostics
        // may change. No serial is issued and no reservation is partly installed.
        for &kind in kinds {
            let serial = issued[kind.index()]
                .checked_add(1)
                .ok_or(Error::GenerationExhausted)?;
            let value = format!("{}{serial}", self.identity_prefix(authority, kind));
            self.text(&value)?;
            issued[kind.index()] = serial;
            reserved.push((serial, ReservedIdentity { kind, value }));
        }
        self.issued = issued;
        for (serial, identity) in &reserved {
            self.outstanding.insert((identity.kind, *serial));
        }
        Ok(reserved.into_iter().map(|(_, identity)| identity).collect())
    }
}
impl Coherence {
    pub fn with_lifecycle(config: LifecycleConfig) -> Self {
        let mut state = State::default();
        state.lifecycle.config = config;
        Self::from_state(state, false)
    }
    pub fn new_identity(&self, kind: IdentityKind) -> Result<String, Error> {
        self.mutate_lifecycle(|lifecycle, authority| lifecycle.allocate(authority, kind))
    }
    /// Atomically reserve every requested kind or none, preserving request order.
    /// Durable reservations are acknowledged only after their shared commit.
    /// An empty request is a readiness-checked no-op. Diagnostics can persist on error.
    pub fn new_identities(&self, kinds: &[IdentityKind]) -> Result<Vec<ReservedIdentity>, Error> {
        self.mutate_lifecycle(|lifecycle, authority| lifecycle.allocate_batch(authority, kinds))
    }
    /// Burn an unused issued identity; it can never be used afterward.
    pub fn discard_identity(&self, kind: IdentityKind, id: &str) -> Result<(), Error> {
        self.mutate_lifecycle(|lifecycle, authority| {
            let n = lifecycle
                .serial(authority, kind, id)?
                .ok_or(Error::InvalidIdentity)?;
            if !lifecycle.outstanding.remove(&(kind, n)) {
                return Err(Error::InvalidIdentity);
            }
            Ok(())
        })
    }
    /// Prevent publication; does not cancel any external work. Idempotent for retained abandonment.
    pub fn abandon(&self, attempt: &AttemptId) -> Result<(), Error> {
        self.mutate(|s| {
            match s.attempts.get(attempt) {
                Some(Attempt::Pending(_)) => (),
                Some(Attempt::Abandoned) => return Ok(()),
                Some(Attempt::Completed) => return Err(Error::DuplicateAttempt(attempt.clone())),
                Some(Attempt::Failed) => {
                    return Err(Error::Admission(AdmissionFailure::AttemptFailed));
                }
                None => return Err(Error::UnknownAttempt(attempt.clone())),
            }
            for artifact in s.admission.abandon_attempt(attempt) {
                s.lifecycle.burn_if_reserved(
                    s.admission.authority,
                    IdentityKind::Artifact,
                    artifact.as_str(),
                );
            }
            #[cfg(feature = "dependency-equivalence")]
            if let Some(eq) = s.equivalence.as_mut() {
                eq.pending.remove(attempt);
            }
            s.attempts.insert(attempt.clone(), Attempt::Abandoned);
            Ok(())
        })
    }
    pub fn collect(&self) -> Result<LifecycleStatistics, Error> {
        self.mutate(|s| {
            #[cfg(feature = "dependency-equivalence")]
            if s.equivalence.is_some() {
                let policy = s
                    .lifecycle
                    .config
                    .retention
                    .clone()
                    .unwrap_or(RetentionPolicy {
                        historical_artifacts: usize::MAX,
                        terminal_attempts: usize::MAX,
                    });
                s.reclaim_with_witness_budget(&policy, None)?;
                return Ok(s.statistics());
            }
            if let Some(policy) = s.lifecycle.config.retention.clone() {
                s.reclaim(&policy)?;
            }
            Ok(s.statistics())
        })
    }
    /// Native-only collection target. Required support is never evicted to meet it.
    /// If the target is smaller than the live witness set, nothing is collected.
    #[cfg(feature = "dependency-equivalence")]
    pub fn collect_with_witness_budget(
        &self,
        maximum: usize,
    ) -> Result<LifecycleStatistics, Error> {
        self.mutate(|s| {
            if s.equivalence.is_none() {
                return Err(Error::CapacityExceeded("equivalence is disabled".into()));
            }
            let policy = s
                .lifecycle
                .config
                .retention
                .clone()
                .unwrap_or(RetentionPolicy {
                    historical_artifacts: usize::MAX,
                    terminal_attempts: usize::MAX,
                });
            s.reclaim_with_witness_budget(&policy, Some(maximum))?;
            Ok(s.statistics())
        })
    }
    pub fn lifecycle_statistics(&self) -> Result<LifecycleStatistics, Error> {
        Ok(self.lock()?.statistics())
    }
}
impl State<SalsaEngine> {
    fn reclaim(&mut self, policy: &RetentionPolicy) -> Result<(), Error> {
        self.reclaim_with_witness_budget(policy, None)
    }
    fn reclaim_with_witness_budget(
        &mut self,
        policy: &RetentionPolicy,
        witness_budget: Option<usize>,
    ) -> Result<(), Error> {
        #[cfg(not(feature = "dependency-equivalence"))]
        let _ = witness_budget;
        let mut live: BTreeSet<ArtifactId> = self.latest.values().cloned().collect();
        for attempt in self.attempts.values() {
            if let Attempt::Pending(p) = attempt {
                for dep in &p.invocation.dependencies {
                    if let Dependency::Artifact(id) = dep {
                        live.insert(id.clone());
                    }
                }
            }
        }
        let mut historical: Vec<_> = self
            .lifecycle
            .record_order
            .iter()
            .filter(|(id, _)| !live.contains(*id))
            .collect();
        historical.sort_by_key(|(_, order)| **order);
        for (id, _) in historical
            .into_iter()
            .rev()
            .take(policy.historical_artifacts)
        {
            live.insert(id.clone());
        }
        #[cfg(feature = "dependency-equivalence")]
        let witnesses = if self.equivalence.is_some() {
            self.mark_equivalence_support(&mut live)?
        } else {
            BTreeSet::new()
        };
        let mut queue: Vec<_> = live.iter().cloned().collect();
        while let Some(id) = queue.pop() {
            let record = self.records.get(&id).ok_or(Error::EngineInvariant)?;
            // Preserve full immutable snapshots, even inputs omitted from effective edges.
            for dep in &record.invocation.dependencies {
                if let Dependency::Artifact(a) = dep
                    && live.insert(a.clone())
                {
                    queue.push(a.clone());
                }
            }
        }
        #[cfg(feature = "dependency-equivalence")]
        if let Some(eq) = &self.equivalence {
            let maximum = witness_budget
                .unwrap_or(eq.limits.max_witnesses)
                .min(eq.limits.max_witnesses);
            if witnesses.len() > maximum {
                return Err(Error::CapacityExceeded(
                    "required continuity witnesses".into(),
                ));
            }
        }
        // Preflight ALL fallible reconstruction before deletion. This also validates
        // that the reconstructed projection agrees with the native authority.
        let engine = self.rebuild_engine()?;
        let structure = self.reconstructed_structure()?;
        #[cfg(feature = "dependency-equivalence")]
        if self.equivalence.is_some() {
            let (_, validity) = self.action_plan(PlanPolicy::default())?;
            for (slot, expected) in validity {
                if engine.is_valid(&self.engine_keys[&slot]) != expected {
                    return Err(Error::EngineInvariant);
                }
            }
        }
        let old = self.records.len();
        self.records.retain(|id, _| live.contains(id));
        self.lifecycle
            .record_order
            .retain(|id, _| live.contains(id));
        self.lifecycle
            .record_generations
            .retain(|id, _| live.contains(id));
        self.lifecycle.reclaimed_artifacts = self
            .lifecycle
            .reclaimed_artifacts
            .saturating_add((old - self.records.len()) as u64);
        let mut terminal: Vec<_> = self
            .lifecycle
            .attempt_order
            .iter()
            .filter(|(id, _)| !matches!(self.attempts.get(*id), Some(Attempt::Pending(_))))
            .map(|(id, order)| (id.clone(), *order))
            .collect();
        terminal.sort_by_key(|(_, order)| *order);
        let remove = terminal.len().saturating_sub(policy.terminal_attempts);
        for (id, _) in terminal.into_iter().take(remove) {
            self.attempts.remove(&id);
            self.lifecycle.attempt_order.remove(&id);
            self.lifecycle.reclaimed_attempts = self.lifecycle.reclaimed_attempts.saturating_add(1);
        }
        self.lifecycle.reclaimed_runs = self
            .lifecycle
            .reclaimed_runs
            .saturating_add(self.admission.reclaim_runs() as u64);
        #[cfg(feature = "dependency-equivalence")]
        if let Some(eq) = self.equivalence.as_mut() {
            let before = eq.witnesses.len();
            eq.witnesses.retain(|key, _| witnesses.contains(key));
            eq.reclaimed_witnesses = eq
                .reclaimed_witnesses
                .saturating_add((before - eq.witnesses.len()) as u64);
            eq.records.retain(|id, _| live.contains(id));
            eq.pending.retain(|attempt, _| {
                matches!(self.attempts.get(attempt), Some(Attempt::Pending(_)))
            });
            // Slot floors and mandatory resource roles are never reclaimed.
        }
        self.engine = engine;
        self.structure = structure;
        self.lifecycle.engine_rebuilds = self.lifecycle.engine_rebuilds.saturating_add(1);
        self.lifecycle.collections = self.lifecycle.collections.saturating_add(1);
        Ok(())
    }
    #[cfg(feature = "persistence-sqlite")]
    pub(crate) fn rebuild_structure(&mut self) -> Result<(), Error> {
        self.structure = self.reconstructed_structure()?;
        Ok(())
    }
    fn reconstructed_structure(
        &self,
    ) -> Result<crate::graph::StructuralGraph<crate::store::Slot>, Error> {
        let mut edges = BTreeMap::new();
        for (slot, id) in &self.latest {
            let deps = self
                .effective_dependencies(id)?
                .iter()
                .filter_map(|d| match d {
                    Dependency::Artifact(a) => Some(a),
                    _ => None,
                })
                .map(|a| {
                    self.records
                        .get(a)
                        .map(|r| slot_of(&r.artifact))
                        .ok_or(Error::EngineInvariant)
                })
                .collect::<Result<Vec<_>, _>>()?;
            edges.insert(slot.clone(), deps);
        }
        crate::graph::StructuralGraph::from_edges(edges).ok_or(Error::EngineInvariant)
    }
    /// Shared reconstruction for collection and private mutation preparation.
    pub(crate) fn rebuild_engine(&self) -> Result<SalsaEngine, Error> {
        // Drop the entire old private database. Recreate edges with CAPTURED artifact generations.
        let mut engine = SalsaEngine::default();
        for obs in self.resources.values() {
            engine.resource_changed(&obs.resource, obs.generation);
        }
        for (slot, key) in &self.engine_keys {
            engine.replace(key, self.engine_epoch(slot), &[]);
        }
        for (slot, id) in &self.latest {
            let mut inputs = Vec::new();
            for dep in self.effective_dependencies(id)? {
                inputs.push(match dep {
                    Dependency::Resource(o) => Input::Resource(o.resource.clone(), o.generation),
                    Dependency::Artifact(a) => {
                        let producer = slot_of(&self.records[a].artifact);
                        Input::Computation(
                            self.engine_keys[&producer].clone(),
                            self.captured_engine_epoch(id, a)?,
                        )
                    }
                });
            }
            engine.replace(&self.engine_keys[slot], self.engine_epoch(slot), &inputs);
        }
        Ok(engine)
    }
    pub(crate) fn statistics(&mut self) -> LifecycleStatistics {
        let mut s = LifecycleStatistics::default();
        for a in self.attempts.values() {
            match a {
                Attempt::Pending(p) => {
                    s.active_attempts += 1;
                    s.logical_payload_bytes += p.required.as_ref().map_or(0, |r| r.logical_bytes());
                    s.logical_payload_bytes += invocation_bytes(&p.invocation)
                        + p.observed.iter().map(ref_bytes).sum::<usize>();
                }
                Attempt::Completed => s.completed_attempts += 1,
                Attempt::Failed => s.failed_attempts += 1,
                Attempt::Abandoned => s.abandoned_attempts += 1,
            }
        }
        s.current_artifacts = self.latest.len();
        s.historical_artifacts = self.records.len() - self.latest.len();
        s.retained_snapshots = s.active_attempts + self.records.len();
        for r in self.records.values() {
            s.logical_payload_bytes += invocation_bytes(&r.invocation)
                + r.artifact.value.len()
                + 2 * r.artifact.id.as_str().len()
                + r.artifact.attempt.as_str().len()
                + r.artifact.computation.as_str().len()
                + r.artifact.output.as_str().len();
            s.logical_payload_bytes += r.provenance.effective.iter().map(dep_bytes).sum::<usize>()
                + r.provenance.observed.iter().map(ref_bytes).sum::<usize>();
            if let Some(d) = &r.provenance.declaration {
                s.logical_payload_bytes += d.dependencies.iter().map(ref_bytes).sum::<usize>();
            }
            if let Some(e) = &r.provenance.evidence {
                s.retained_evidence += 1;
                s.logical_payload_bytes += e.provider.len()
                    + e.profile.len()
                    + e.profile_version.len()
                    + e.execution.len()
                    + e.scope.len()
                    + e.mandatory.iter().map(ref_bytes).sum::<usize>()
                    + e.accesses
                        .iter()
                        .map(|a| a.phase.len() + ref_bytes(&a.dependency))
                        .sum::<usize>();
            }
            s.effective_edges += self
                .effective_dependencies(&r.artifact.id)
                .map_or(0, |d| d.len());
        }
        let admission = self.admission.statistics();
        s.provider_runs = admission.0;
        s.active_provider_runs = admission.1;
        s.terminal_provider_runs = s.provider_runs - s.active_provider_runs;
        s.active_providers = admission.2;
        s.revoked_providers = admission.3;
        s.workload_bindings = admission.4;
        s.logical_payload_bytes += admission.5;
        s.retained_evidence += admission.6;
        s.legacy_replay_identities = self.lifecycle.legacy.len();
        s.outstanding_identities = self.lifecycle.outstanding.len();
        s.issued_identities = self
            .lifecycle
            .issued
            .iter()
            .copied()
            .fold(0, u64::saturating_add);
        s.logical_payload_bytes += self
            .resources
            .values()
            .map(|o| 2 * o.resource.as_str().len() + o.version.as_str().len())
            .sum::<usize>();
        s.logical_payload_bytes += self
            .attempts
            .keys()
            .map(|a| a.as_str().len())
            .sum::<usize>()
            + self
                .lifecycle
                .attempt_order
                .keys()
                .map(|a| a.as_str().len())
                .sum::<usize>();
        for (slot, id) in &self.latest {
            s.logical_payload_bytes +=
                slot.0.as_str().len() + slot.1.as_str().len() + id.as_str().len();
        }
        for slot in self.slot_generations.keys() {
            s.logical_payload_bytes += slot.0.as_str().len() + slot.1.as_str().len();
        }
        for (slot, key) in &self.engine_keys {
            s.logical_payload_bytes +=
                slot.0.as_str().len() + slot.1.as_str().len() + key.as_str().len();
        }
        s.logical_payload_bytes += self
            .computation_generations
            .keys()
            .map(|c| c.as_str().len())
            .sum::<usize>();
        s.logical_payload_bytes += self
            .lifecycle
            .legacy
            .iter()
            .map(|(_, id)| id.len())
            .sum::<usize>()
            + self
                .lifecycle
                .record_order
                .keys()
                .chain(self.lifecycle.record_generations.keys())
                .map(|a| a.as_str().len())
                .sum::<usize>();
        s.reclaimed_artifacts = self.lifecycle.reclaimed_artifacts;
        s.reclaimed_attempts = self.lifecycle.reclaimed_attempts;
        s.reclaimed_runs = self.lifecycle.reclaimed_runs;
        s.collections = self.lifecycle.collections;
        s.engine_rebuilds = self.lifecycle.engine_rebuilds;
        s.capacity_rejections = self.lifecycle.capacity_rejections;
        s.engine = self.engine.statistics();
        let c = &self.lifecycle.config;
        for (name, n, limit) in [
            ("resources", self.resources.len(), c.max_resources),
            (
                "computations",
                self.computation_generations.len(),
                c.max_computations,
            ),
            ("outputs", self.latest.len(), c.max_outputs),
            ("attempts", self.attempts.len(), c.max_attempts),
            ("records", self.records.len(), c.max_records),
            ("provider_runs", s.provider_runs, c.max_provider_runs),
            (
                "providers",
                s.active_providers + s.revoked_providers,
                c.max_providers,
            ),
            (
                "legacy_identities",
                s.legacy_replay_identities,
                c.max_legacy_identities,
            ),
            (
                "outstanding_identities",
                s.outstanding_identities,
                c.max_outstanding_identities,
            ),
        ] {
            s.capacities
                .insert(name.into(), CapacityUsage { retained: n, limit });
        }
        #[cfg(feature = "dependency-equivalence")]
        if let Some(eq) = &self.equivalence {
            let usage = eq.statistics();
            s.logical_payload_bytes = s
                .logical_payload_bytes
                .saturating_add(usage.logical_metadata_bytes);
            s.capacities.insert(
                "continuity_witnesses".into(),
                CapacityUsage {
                    retained: usage.retained_witnesses,
                    limit: Some(eq.limits.max_witnesses),
                },
            );
            s.capacities.insert(
                "guard_entries_per_record".into(),
                CapacityUsage {
                    retained: eq
                        .records
                        .values()
                        .map(|p| p.guards.len())
                        .max()
                        .unwrap_or(0),
                    limit: Some(eq.limits.max_guard_entries),
                },
            );
        }
        s
    }
    fn captured_engine_epoch(&self, owner: &ArtifactId, input: &ArtifactId) -> Result<u64, Error> {
        #[cfg(feature = "dependency-equivalence")]
        if self.equivalence.is_some() {
            return self.captured_continuity_epoch(owner, input);
        }
        let _ = owner;
        self.lifecycle
            .record_generations
            .get(input)
            .copied()
            .ok_or(Error::EngineInvariant)
    }
}
pub(crate) fn ref_bytes(r: &DependencyRef) -> usize {
    match r {
        DependencyRef::Resource(a) => a.as_str().len(),
        DependencyRef::Artifact(a) => a.as_str().len(),
    }
}
pub(crate) fn dep_bytes(d: &Dependency) -> usize {
    match d {
        Dependency::Resource(o) => o.resource.as_str().len() + o.version.as_str().len(),
        Dependency::Artifact(a) => a.as_str().len(),
    }
}
fn invocation_bytes(i: &Invocation) -> usize {
    i.attempt.as_str().len()
        + i.computation.as_str().len()
        + i.dependencies.iter().map(dep_bytes).sum::<usize>()
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    #[test]
    fn exhausted_kind_does_not_issue_other_kinds_or_partial_reservations() {
        let mut s = LifecycleState::default();
        s.issued[IdentityKind::Artifact.index()] = u64::MAX;
        let before = s.issued;
        assert_eq!(
            s.allocate_batch(7, &[IdentityKind::Attempt, IdentityKind::Artifact]),
            Err(Error::GenerationExhausted)
        );
        assert_eq!(s.issued, before);
        assert!(s.outstanding.is_empty());
        s.issued[IdentityKind::Artifact.index()] = u64::MAX - 1;
        assert_eq!(
            s.allocate_batch(7, &[IdentityKind::Artifact, IdentityKind::Artifact]),
            Err(Error::GenerationExhausted)
        );
        assert_eq!(s.issued[1], u64::MAX - 1);
        assert!(s.outstanding.is_empty());
    }
    #[test]
    fn later_identifier_failure_preserves_all_issuance_floors() {
        let mut s = LifecycleState::default();
        // execution has a longer canonical kind prefix than attempt.
        s.config.max_identifier_bytes =
            Some(LifecycleState::prefix(7, IdentityKind::Attempt).len() + 1);
        assert!(matches!(
            s.allocate_batch(7, &[IdentityKind::Attempt, IdentityKind::Execution]),
            Err(Error::CapacityExceeded(_))
        ));
        assert_eq!(s.issued, [0; 3]);
        assert!(s.outstanding.is_empty());
        assert_eq!(s.capacity_rejections, 1);
    }
}
