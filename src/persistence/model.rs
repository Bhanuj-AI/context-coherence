//! Durable domain images only. No live authority, proof key, grant bytes or provider installation.
use super::{FoundationError, Result, require};
use crate::domain::*;
use crate::engine::SalsaEngine;
use crate::lifecycle::{IdentityKind, LifecycleConfig, LifecycleState};
use crate::store::{Attempt, Slot, State, dep_ref, slot_of};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const SCHEMA_VERSION: u64 = 1;
pub(crate) const RECORD_CODEC: u64 = 2;
pub(crate) const EQUIVALENCE_RECORD_CODEC: u64 = 3;
pub(crate) const IDENTITY_CODEC: u64 = 2;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IdentityContext {
    pub namespace: [u8; 16],
    pub boot: u64,
    pub revision: u64,
    /// Historical in-memory v1 capture scope; never a restored native authority key.
    pub captured_memory_scope: u64,
}
impl IdentityContext {
    pub fn persistent_id(&self, kind: IdentityKind, serial: u64) -> Result<String> {
        require(
            self.namespace != [0; 16] && serial > 0,
            "invalid persistent identity",
        )?;
        let name = match kind {
            IdentityKind::Attempt => "attempt",
            IdentityKind::Artifact => "artifact",
            IdentityKind::Execution => "execution",
        };
        let ns = self
            .namespace
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        Ok(format!("\0co2-durable:2:{ns}:{name}:{serial}"))
    }
    pub fn parse_id(&self, kind: IdentityKind, value: &str) -> Result<u64> {
        let n = value
            .rsplit(':')
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(FoundationError::Invalid("identity encoding"))?;
        require(
            self.persistent_id(kind, n)? == value,
            "identity namespace/kind/canonical form",
        )?;
        Ok(n)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComputationImage {
    pub generation: u64,
    pub execution: ExecutionKind,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlotImage {
    pub generation: u64,
    pub artifact: ArtifactId,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingImage {
    pub invocation: Invocation,
    pub computation_generation: u64,
    pub observed: BTreeSet<DependencyRef>,
    pub evidence_required: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AttemptImage {
    Pending(PendingImage),
    Completed,
    Failed,
    Abandoned,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProviderImage {
    pub generation: u64,
    pub active: bool,
    pub profiles: BTreeMap<String, String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExecutionPhase {
    Prepared,
    Running,
    Verified,
    Admitted,
    Failed,
    Interrupted,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExecutionImage {
    pub attempt: AttemptId,
    pub artifact: ArtifactId,
    pub provider: String,
    pub enrollment_generation: u64,
    pub profile: String,
    pub profile_version: String,
    pub phase: ExecutionPhase,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LifecycleImage {
    pub config: LifecycleConfig,
    pub issued: [u64; 3],
    pub outstanding: BTreeSet<(IdentityKind, u64)>,
    pub legacy: BTreeSet<(IdentityKind, String)>,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DomainImage {
    #[cfg(feature = "dependency-equivalence")]
    pub equivalence: Option<crate::equivalence::EquivalenceState>,
    pub identity: IdentityContext,
    pub resources: BTreeMap<ResourceId, Observation>,
    pub computations: BTreeMap<ComputationId, ComputationImage>,
    pub slots: BTreeMap<Slot, SlotImage>,
    pub records: BTreeMap<ArtifactId, std::sync::Arc<ComputationRecord>>,
    pub attempts: BTreeMap<AttemptId, AttemptImage>,
    pub lifecycle: LifecycleImage,
    pub providers: BTreeMap<String, ProviderImage>,
    pub workloads: BTreeMap<ComputationId, (Vec<u8>, u64)>,
    pub next_workload: u64,
    pub executions: BTreeMap<String, ExecutionImage>,
}
impl DomainImage {
    pub fn capture(s: &State<SalsaEngine>, mut identity: IdentityContext) -> Result<Self> {
        #[cfg(feature = "dependency-equivalence")]
        require(
            s.equivalence.is_none()
                || (cfg!(feature = "experimental-durable-equivalence")
                    && s.lifecycle.namespace.is_some()),
            "in-memory equivalence cannot be serialized",
        )?;
        identity.captured_memory_scope = if let Some(namespace) = s.lifecycle.namespace {
            require(
                namespace == identity.namespace
                    && s.admission.incarnation == Some((namespace, identity.boot)),
                "durable namespace/incarnation mismatch",
            )?;
            0
        } else {
            s.admission.authority
        };
        let l = &s.lifecycle;
        let computations = s
            .computation_generations
            .iter()
            .map(|(id, g)| {
                let record = s
                    .latest
                    .iter()
                    .find(|(slot, _)| &slot.0 == id)
                    .and_then(|(_, a)| s.records.get(a))
                    .ok_or(crate::Error::EngineInvariant)?;
                Ok((
                    id.clone(),
                    ComputationImage {
                        generation: *g,
                        execution: record.invocation.execution,
                    },
                ))
            })
            .collect::<std::result::Result<_, crate::Error>>()?;
        let image = Self {
            #[cfg(feature = "dependency-equivalence")]
            equivalence: {
                let eq = s.equivalence.clone();
                #[cfg(test)]
                let eq = eq.map(|mut state| {
                    state.fail_reconcile = false;
                    state
                });
                eq
            },
            identity,
            resources: s.resources.clone(),
            computations,
            slots: s
                .latest
                .iter()
                .map(|(slot, a)| {
                    (
                        slot.clone(),
                        SlotImage {
                            generation: s.slot_generations[slot],
                            artifact: a.clone(),
                        },
                    )
                })
                .collect(),
            records: s.records.clone(),
            attempts: s
                .attempts
                .iter()
                .map(|(a, v)| {
                    (
                        a.clone(),
                        match v {
                            Attempt::Pending(p) => AttemptImage::Pending(PendingImage {
                                invocation: p.invocation.clone(),
                                computation_generation: p.computation_generation,
                                observed: p.observed.clone(),
                                evidence_required: p.required.is_some(),
                            }),
                            Attempt::Completed => AttemptImage::Completed,
                            Attempt::Failed => AttemptImage::Failed,
                            Attempt::Abandoned => AttemptImage::Abandoned,
                        },
                    )
                })
                .collect(),
            lifecycle: LifecycleImage {
                config: l.config.clone(),
                issued: l.issued,
                outstanding: l.outstanding.clone(),
                legacy: l.legacy.clone(),
                record_generations: l.record_generations.clone(),
                record_order: l.record_order.clone(),
                attempt_order: l.attempt_order.clone(),
                clock: l.clock,
                reclaimed_artifacts: l.reclaimed_artifacts,
                reclaimed_attempts: l.reclaimed_attempts,
                reclaimed_runs: l.reclaimed_runs,
                collections: l.collections,
                engine_rebuilds: l.engine_rebuilds,
                capacity_rejections: l.capacity_rejections,
            },
            providers: s
                .admission
                .providers
                .iter()
                .map(|(id, p)| {
                    (
                        id.clone(),
                        ProviderImage {
                            generation: p.generation,
                            active: p.active,
                            profiles: p.profiles.clone(),
                        },
                    )
                })
                .collect(),
            workloads: s.admission.workloads.clone(),
            next_workload: s.admission.next_workload,
            executions: s.admission.journal(),
        };
        image.validate()?;
        Ok(image)
    }
    pub(crate) fn replay_state(&self) -> LifecycleState {
        let l = &self.lifecycle;
        LifecycleState {
            namespace: (self.identity.captured_memory_scope == 0)
                .then_some(self.identity.namespace),
            config: l.config.clone(),
            issued: l.issued,
            outstanding: l.outstanding.clone(),
            legacy: l.legacy.clone(),
            record_generations: l.record_generations.clone(),
            record_order: l.record_order.clone(),
            attempt_order: l.attempt_order.clone(),
            clock: l.clock,
            reclaimed_artifacts: l.reclaimed_artifacts,
            reclaimed_attempts: l.reclaimed_attempts,
            reclaimed_runs: l.reclaimed_runs,
            collections: l.collections,
            engine_rebuilds: l.engine_rebuilds,
            capacity_rejections: l.capacity_rejections,
        }
    }
    pub(crate) fn record_codec(&self) -> u64 {
        #[cfg(feature = "dependency-equivalence")]
        if self.equivalence.is_some() {
            return EQUIVALENCE_RECORD_CODEC;
        }
        RECORD_CODEC
    }
    pub fn validate(&self) -> Result<()> {
        #[cfg(feature = "dependency-equivalence")]
        if let Some(eq) = &self.equivalence {
            require(
                cfg!(feature = "experimental-durable-equivalence")
                    && self.identity.captured_memory_scope == 0,
                "experimental durable equivalence required",
            )?;
            let _ = eq;
        }
        // Validate persisted capacities through the same Core checks. The copy's
        // diagnostic increments are discarded on invalid storage.
        let mut bounds = self.replay_state();
        let c = bounds.config.clone();
        for (name, count, limit) in [
            ("resources", self.resources.len(), c.max_resources),
            ("computations", self.computations.len(), c.max_computations),
            ("outputs", self.slots.len(), c.max_outputs),
            ("records", self.records.len(), c.max_records),
            ("attempts", self.attempts.len(), c.max_attempts),
            ("providers", self.providers.len(), c.max_providers),
            ("provider_runs", self.executions.len(), c.max_provider_runs),
            ("workloads", self.workloads.len(), c.max_computations),
            (
                "legacy_identities",
                self.lifecycle.legacy.len(),
                c.max_legacy_identities,
            ),
            (
                "outstanding_identities",
                self.lifecycle.outstanding.len(),
                c.max_outstanding_identities,
            ),
        ] {
            bounds.check(name, count, 0, limit)?;
        }
        for (id, o) in &self.resources {
            bounds.text(id.as_str())?;
            bounds.text(o.version.as_str())?;
        }
        for record in self.records.values() {
            bounds.value(record.artifact.value.len())?;
            bounds.text(record.artifact.id.as_str())?;
            bounds.text(record.artifact.attempt.as_str())?;
            bounds.text(record.artifact.computation.as_str())?;
            bounds.text(record.artifact.output.as_str())?;
            bounds.check(
                "dependencies",
                record.invocation.dependencies.len(),
                0,
                c.max_dependencies,
            )?;
        }
        for p in self.providers.values() {
            bounds.check("profiles", p.profiles.len(), 0, c.max_profiles)?;
        }
        for (bytes, _) in self.workloads.values() {
            bounds.check("workload_bytes", bytes.len(), 0, c.max_workload_bytes)?;
        }
        require(
            self.identity.namespace != [0; 16] && self.identity.boot > 0,
            "authority namespace/boot",
        )?;
        for (id, o) in &self.resources {
            require(
                !id.as_str().is_empty()
                    && id == &o.resource
                    && !o.version.as_str().is_empty()
                    && o.generation > 0,
                "resource identity/generation",
            )?;
        }
        let replay = self.replay_state();
        for (id, r) in &self.records {
            require(
                replay.was_consumed(
                    self.identity.captured_memory_scope,
                    IdentityKind::Artifact,
                    id.as_str(),
                ) && replay.was_consumed(
                    self.identity.captured_memory_scope,
                    IdentityKind::Attempt,
                    r.invocation.attempt.as_str(),
                ),
                "record replay bindings",
            )?;
            if let Some(e) = &r.provenance.evidence {
                require(
                    replay.was_consumed(
                        self.identity.captured_memory_scope,
                        IdentityKind::Execution,
                        &e.execution,
                    ),
                    "published execution replay binding",
                )?;
            }
        }
        for id in self.attempts.keys() {
            require(
                replay.was_consumed(
                    self.identity.captured_memory_scope,
                    IdentityKind::Attempt,
                    id.as_str(),
                ),
                "attempt replay binding",
            )?;
        }
        for id in self.executions.keys() {
            require(
                replay.was_consumed(
                    self.identity.captured_memory_scope,
                    IdentityKind::Execution,
                    id,
                ),
                "execution replay binding",
            )?;
        }
        let record_ids: BTreeSet<_> = self.records.keys().cloned().collect();
        require(
            self.lifecycle
                .record_generations
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>()
                == record_ids
                && self
                    .lifecycle
                    .record_order
                    .keys()
                    .cloned()
                    .collect::<BTreeSet<_>>()
                    == record_ids,
            "record generation/order index",
        )?;
        require(
            self.lifecycle
                .attempt_order
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>()
                == self.attempts.keys().cloned().collect(),
            "attempt order index",
        )?;
        let mut graph: BTreeMap<Slot, Vec<Slot>> = BTreeMap::new();
        let mut history = BTreeMap::new();
        for (id, r) in &self.records {
            require(
                id == &r.artifact.id
                    && !id.as_str().is_empty()
                    && !r.artifact.output.as_str().is_empty()
                    && !r.artifact.computation.as_str().is_empty()
                    && r.artifact.attempt == r.invocation.attempt
                    && r.artifact.computation == r.invocation.computation,
                "record bindings",
            )?;
            require(
                self.lifecycle.record_generations[id] > 0
                    && self.lifecycle.record_order[id] <= self.lifecycle.clock,
                "record generation/ordering",
            )?;
            let comp = self
                .computations
                .get(&r.artifact.computation)
                .ok_or(FoundationError::Invalid("record computation missing"))?;
            require(
                comp.execution == r.invocation.execution && comp.generation > 0,
                "execution classification/generation",
            )?;
            require(
                self.lifecycle.record_generations[id] <= comp.generation
                    && self
                        .attempts
                        .get(&r.invocation.attempt)
                        .is_none_or(|a| matches!(a, AttemptImage::Completed)),
                "published record generation/attempt status",
            )?;
            let full = self.validate_dependencies(&r.invocation.dependencies)?;
            let observed: BTreeSet<_> = r.provenance.observed.iter().cloned().collect();
            require(
                observed.len() == r.provenance.observed.len()
                    && observed.is_subset(&full)
                    && r.provenance.strategy == r.invocation.strategy,
                "observed dependencies/strategy",
            )?;
            let effective = self.validate_dependencies(&r.provenance.effective)?;
            require(
                effective.is_subset(&full)
                    && r.provenance
                        .effective
                        .iter()
                        .all(|d| r.invocation.dependencies.contains(d)),
                "effective captured snapshot",
            )?;
            if let Some(declaration) = &r.provenance.declaration {
                let declared: BTreeSet<_> = declaration.dependencies.iter().cloned().collect();
                require(
                    declared.len() == declaration.dependencies.len()
                        && declared.is_subset(&full)
                        && r.invocation.strategy == DependencyStrategy::ExplicitStructured,
                    "declaration refs",
                )?;
            }
            match r.provenance.assurance {
                DependencyAssurance::ScopedRuntimeEnforced => {
                    let e = r
                        .provenance
                        .evidence
                        .as_ref()
                        .ok_or(FoundationError::Invalid("scoped evidence missing"))?;
                    require(
                        r.invocation.strategy == DependencyStrategy::RuntimeEnforced
                            && !e.provider.is_empty()
                            && !e.profile.is_empty()
                            && !e.profile_version.is_empty()
                            && !e.execution.is_empty()
                            && e.scope == "locally-trusted-broker-only-guest-v1"
                            && e.enrollment_generation > 0
                            && !e.mandatory.is_empty(),
                        "evidence binding",
                    )?;
                    let refs: BTreeSet<_> = e
                        .mandatory
                        .iter()
                        .cloned()
                        .chain(e.accesses.iter().map(|a| a.dependency.clone()))
                        .collect();
                    require(
                        refs == effective
                            && refs.is_subset(&full)
                            && e.accesses
                                .iter()
                                .all(|a| !a.phase.is_empty() && a.phase.len() <= 64),
                        "evidence dependency refs",
                    )?;
                    require(
                        self.providers
                            .get(&e.provider)
                            .is_some_and(|p| p.generation >= e.enrollment_generation),
                        "evidence provider metadata missing",
                    )?;
                    if let Some(run) = self.executions.get(&e.execution) {
                        require(
                            run.phase == ExecutionPhase::Admitted
                                && run.attempt == r.invocation.attempt
                                && run.artifact == r.artifact.id
                                && run.provider == e.provider
                                && run.enrollment_generation == e.enrollment_generation
                                && run.profile == e.profile
                                && run.profile_version == e.profile_version,
                            "published evidence/journal binding",
                        )?;
                    }
                }
                _ => {
                    require(r.provenance.evidence.is_none(), "ordinary evidence")?;
                    let pending = crate::store::Pending {
                        invocation: r.invocation.clone(),
                        computation_generation: 0,
                        observed,
                        required: None,
                    };
                    let (assurance, effective) = crate::store::select_dependencies(
                        &pending,
                        &full,
                        &r.provenance.declaration,
                    )?;
                    require(
                        assurance == r.provenance.assurance && effective == r.provenance.effective,
                        "dependency selection mismatch",
                    )?;
                }
            }
            history.insert(
                id.clone(),
                r.invocation
                    .dependencies
                    .iter()
                    .filter_map(|d| match d {
                        Dependency::Artifact(a) => Some(a.clone()),
                        _ => None,
                    })
                    .collect(),
            );
        }
        for (slot, value) in &self.slots {
            let r = self
                .records
                .get(&value.artifact)
                .ok_or(FoundationError::Invalid("latest record missing"))?;
            require(
                slot == &slot_of(&r.artifact)
                    && value.generation == self.lifecycle.record_generations[&value.artifact],
                "slot binding/generation",
            )?;
            graph.insert(
                slot.clone(),
                r.provenance
                    .effective
                    .iter()
                    .filter_map(|d| match d {
                        Dependency::Artifact(a) => Some(slot_of(&self.records[a].artifact)),
                        _ => None,
                    })
                    .collect(),
            );
        }
        require(
            self.records.values().all(|r| {
                self.slots.get(&slot_of(&r.artifact)).is_some_and(|s| {
                    s.generation >= self.lifecycle.record_generations[&r.artifact.id]
                })
            }),
            "historical slot generation floor",
        )?;
        require(
            self.computations
                .keys()
                .all(|c| self.slots.keys().any(|s| &s.0 == c)),
            "computation without slot",
        )?;
        require(
            !crate::graph::has_cycle(&graph) && !crate::graph::has_cycle(&history),
            "dependency cycle",
        )?;
        for (id, a) in &self.attempts {
            require(
                !id.as_str().is_empty() && self.lifecycle.attempt_order[id] <= self.lifecycle.clock,
                "attempt identity/order",
            )?;
            if let AttemptImage::Pending(p) = a {
                require(
                    &p.invocation.attempt == id && !p.invocation.computation.as_str().is_empty(),
                    "pending bindings",
                )?;
                let refs = self.validate_dependencies(&p.invocation.dependencies)?;
                require(p.observed.is_subset(&refs), "pending observations")?;
                let generation = self
                    .computations
                    .get(&p.invocation.computation)
                    .map_or(0, |c| c.generation);
                require(
                    p.computation_generation <= generation,
                    "future pending generation",
                )?;
                if p.evidence_required {
                    require(
                        self.executions.values().any(|e| &e.attempt == id),
                        "required execution journal missing",
                    )?;
                }
            }
        }
        for (name, p) in &self.providers {
            require(
                !name.is_empty()
                    && p.generation > 0
                    && !p.profiles.is_empty()
                    && p.profiles
                        .iter()
                        .all(|(k, v)| !k.is_empty() && !v.is_empty()),
                "provider metadata",
            )?;
        }
        for (id, e) in &self.executions {
            require(
                !id.is_empty()
                    && !e.attempt.as_str().is_empty()
                    && !e.artifact.as_str().is_empty()
                    && !e.profile.is_empty()
                    && !e.profile_version.is_empty()
                    && self
                        .providers
                        .get(&e.provider)
                        .is_some_and(|p| p.generation >= e.enrollment_generation)
                    && e.enrollment_generation > 0,
                "execution journal bindings",
            )?;
            if matches!(
                e.phase,
                ExecutionPhase::Prepared | ExecutionPhase::Running | ExecutionPhase::Verified
            ) {
                require(
                    matches!(self.attempts.get(&e.attempt), Some(AttemptImage::Pending(p)) if p.evidence_required),
                    "unfinished execution without pending evidence attempt",
                )?;
            }
        }
        for (c, (bytes, g)) in &self.workloads {
            require(
                !c.as_str().is_empty() && !bytes.is_empty() && *g > 0 && *g <= self.next_workload,
                "workload binding/revision",
            )?;
        }
        for (kind, serial) in &self.lifecycle.outstanding {
            let index = match kind {
                IdentityKind::Attempt => 0,
                IdentityKind::Artifact => 1,
                IdentityKind::Execution => 2,
            };
            require(
                *serial > 0 && *serial <= self.lifecycle.issued[index],
                "outstanding identity floor",
            )?;
        }
        require(
            self.lifecycle.legacy.iter().all(|(_, s)| !s.is_empty()),
            "empty legacy identity",
        )?;
        #[cfg(feature = "dependency-equivalence")]
        if let Some(eq) = &self.equivalence {
            super::equivalence::validate(self, eq)?;
        }
        Ok(())
    }
    fn validate_dependencies(&self, deps: &[Dependency]) -> Result<BTreeSet<DependencyRef>> {
        let mut refs = BTreeSet::new();
        for d in deps {
            require(refs.insert(dep_ref(d)), "duplicate dependency")?;
            match d {
                Dependency::Resource(o) => require(
                    self.resources.get(&o.resource).is_some_and(|r| {
                        o.generation > 0
                            && o.generation <= r.generation
                            && (o.generation != r.generation || o == r)
                            && !o.version.as_str().is_empty()
                    }),
                    "resource capture/floor",
                )?,
                Dependency::Artifact(a) => {
                    require(self.records.contains_key(a), "artifact reference missing")?
                }
            }
        }
        Ok(refs)
    }
}
