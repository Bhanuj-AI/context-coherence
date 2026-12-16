//! Opt-in native in-memory dependency contracts. No execution, persistence or SPI.
use crate::LifecycleConfig;
use crate::domain::*;
use crate::engine::{DependencyEngine, Input};
use crate::store::{Coherence, Slot, State, slot_of};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DependencySemantics {
    #[default]
    ArtifactVersion,
    ExactBytes,
}
/// Trusted host assertion: only bytes of these artifact inputs influence this output.
/// The mandatory controls must version consumer implementation/decoder/configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedOutputContract {
    pub output: OutputId,
    pub artifact_inputs: Vec<(ArtifactId, DependencySemantics)>,
    pub mandatory_controls: Vec<ResourceId>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputCoordinates {
    pub artifact_generation: u64,
    pub value_revision: u64,
    pub continuity_epoch: u64,
    pub mandatory_guard_revision: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactBinding {
    pub artifact: ArtifactId,
    pub coordinates: OutputCoordinates,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContinuityWitness {
    pub artifact: ArtifactId,
    pub previous_epoch: u64,
    pub epoch: u64,
    pub effective_dependencies: Vec<Dependency>,
    pub artifact_bindings: Vec<ArtifactBinding>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidityBasis {
    OriginalPublication,
    ValueContinuity { epoch: u64 },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentValidity {
    /// Frozen at original invocation capture, never rewritten by reconciliation.
    pub captured_artifact_bindings: Vec<ArtifactBinding>,
    pub contract: Option<TrustedOutputContract>,
    pub status: ArtifactStatus,
    pub coordinates: OutputCoordinates,
    pub basis: ValidityBasis,
    pub original_snapshot_current: bool,
    pub effective_dependencies: Vec<Dependency>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReuseRejection {
    Superseded,
    ExecutionNotEligible,
    PrerequisiteNotReady,
    StrictDependencyChanged,
    UpstreamUnresolved,
    ValueChanged,
    MandatoryControlChanged,
    MissingContract,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReuseEligibility {
    AlreadyReusable,
    ReconciliationEligible,
    Ineligible(ReuseRejection),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReuseAssessment {
    pub artifact: ArtifactId,
    pub context_validity: ContextValidity,
    pub action: PlanAction,
    pub eligibility: ReuseEligibility,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReconciliationOutcome {
    Unchanged,
    Reconciled(ContinuityWitness),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EquivalenceError {
    Core(Error),
    Disabled,
    UnsupportedLifecycle,
    InvalidContract,
    Ineligible(ReuseRejection),
}
impl From<Error> for EquivalenceError {
    fn from(e: Error) -> Self {
        Self::Core(e)
    }
}
impl std::fmt::Display for EquivalenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for EquivalenceError {}
/// Retained witnesses and per-record guard sets are capped; collection is explicit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EquivalenceLimits {
    pub max_witnesses: usize,
    pub max_guard_entries: usize,
}
impl Default for EquivalenceLimits {
    fn default() -> Self {
        Self {
            max_witnesses: 1024,
            max_guard_entries: 4096,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Guard {
    Resource(ResourceId, u64),
    Prerequisite(Slot, u64),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub dependencies: Vec<Dependency>,
    pub artifacts: BTreeMap<ArtifactId, OutputCoordinates>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Published {
    pub coordinates: OutputCoordinates,
    pub original: Binding,
    pub full: BTreeMap<ArtifactId, OutputCoordinates>,
    pub guards: BTreeSet<Guard>,
    pub contract: Option<TrustedOutputContract>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Captured {
    pub full: BTreeMap<ArtifactId, OutputCoordinates>,
    pub contracts: BTreeMap<OutputId, TrustedOutputContract>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EquivalenceState {
    pub limits: EquivalenceLimits,
    pub heads: BTreeMap<Slot, OutputCoordinates>,
    pub records: BTreeMap<ArtifactId, Published>,
    pub pending: BTreeMap<AttemptId, Captured>,
    pub controls: BTreeSet<ResourceId>,
    pub witnesses: BTreeMap<(ArtifactId, u64), ContinuityWitness>,
    pub reclaimed_witnesses: u64,
    #[cfg(test)]
    pub fail_reconcile: bool,
}
impl EquivalenceState {
    pub(crate) fn new(limits: EquivalenceLimits) -> Self {
        Self {
            limits,
            heads: BTreeMap::new(),
            records: BTreeMap::new(),
            pending: BTreeMap::new(),
            controls: BTreeSet::new(),
            witnesses: BTreeMap::new(),
            reclaimed_witnesses: 0,
            #[cfg(test)]
            fail_reconcile: false,
        }
    }
}
fn next(n: u64) -> Result<u64, Error> {
    n.checked_add(1).ok_or(Error::GenerationExhausted)
}
fn restricted(kind: ExecutionKind) -> bool {
    !matches!(
        kind,
        ExecutionKind::Deterministic | ExecutionKind::ProbabilisticReasoning
    )
}

impl Coherence {
    /// Creates a fresh memory authority. Existing constructors/entrypoints stay strict.
    /// Existing lifecycle retention also protects original history and continuity support.
    pub fn with_dependency_equivalence(
        config: LifecycleConfig,
        limits: EquivalenceLimits,
    ) -> Result<Self, EquivalenceError> {
        if limits.max_witnesses == 0 || limits.max_guard_entries == 0 {
            return Err(EquivalenceError::UnsupportedLifecycle);
        }
        let mut state = State::default();
        state.lifecycle.config = config;
        state.equivalence = Some(EquivalenceState::new(limits));
        Ok(Self::from_state(state, false))
    }
    /// Classifies a previously unregistered source as an application mandatory control.
    /// Subsequent register_resource updates cannot remove that role.
    pub fn register_mandatory_resource(
        &self,
        id: ResourceId,
        version: ResourceVersion,
    ) -> Result<VersionChange, EquivalenceError> {
        self.mutate(|s| {
            if s.equivalence.is_none() {
                return Err(Error::Admission(AdmissionFailure::ReservedControl));
            }
            if s.resources.contains_key(&id)
                && !s.equivalence.as_ref().unwrap().controls.contains(&id)
            {
                return Err(Error::Admission(AdmissionFailure::ReservedControl));
            }
            if id.as_str().is_empty() || version.as_str().is_empty() {
                return Err(Error::EmptyIdentifier);
            }
            if id.as_str().starts_with("\0co2-control:") {
                return Err(Error::Admission(AdmissionFailure::ReservedControl));
            }
            let result = s.put_resource(id.clone(), version)?;
            s.equivalence.as_mut().unwrap().controls.insert(id);
            Ok(result)
        })
        .map_err(Into::into)
    }
    // Preserve the existing begin parameter layout plus frozen output contracts.
    #[allow(clippy::too_many_arguments)]
    pub fn begin_contracted(
        &self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
        strategy: DependencyStrategy,
        execution: ExecutionKind,
        contracts: &[TrustedOutputContract],
    ) -> Result<Invocation, EquivalenceError> {
        self.mutate(|s| {
            Ok((|| {
                if s.equivalence.is_none() {
                    return Err(EquivalenceError::Disabled);
                }
                if execution != ExecutionKind::Deterministic {
                    return Err(EquivalenceError::InvalidContract);
                }
                let eq = s.equivalence.as_ref().unwrap();
                let mut frozen = BTreeMap::new();
                for c in contracts {
                    if c.output.as_str().is_empty()
                        || c.mandatory_controls.is_empty()
                        || frozen.contains_key(&c.output)
                    {
                        return Err(EquivalenceError::InvalidContract);
                    }
                    let mut seen = BTreeSet::new();
                    for (id, mode) in &c.artifact_inputs {
                        if !artifacts.contains(id) || !seen.insert(id) {
                            return Err(EquivalenceError::InvalidContract);
                        }
                        if *mode == DependencySemantics::ExactBytes {
                            let r = s
                                .records
                                .get(id)
                                .ok_or_else(|| Error::UnknownArtifact(id.clone()))?;
                            if restricted(r.invocation.execution) {
                                return Err(EquivalenceError::InvalidContract);
                            }
                        }
                    }
                    let mut seen = BTreeSet::new();
                    for control in &c.mandatory_controls {
                        if !resources.contains(control)
                            || !eq.controls.contains(control)
                            || !seen.insert(control)
                        {
                            return Err(EquivalenceError::InvalidContract);
                        }
                    }
                    frozen.insert(c.output.clone(), c.clone());
                }
                let invocation = s.begin_invocation(
                    attempt.clone(),
                    computation,
                    resources,
                    artifacts,
                    strategy,
                    execution,
                )?;
                s.equivalence
                    .as_mut()
                    .unwrap()
                    .pending
                    .get_mut(&attempt)
                    .ok_or(Error::EngineInvariant)?
                    .contracts = frozen;
                Ok(invocation)
            })())
        })?
    }
    pub fn assess_reuse(&self, artifact: &ArtifactId) -> Result<ReuseAssessment, EquivalenceError> {
        self.lock()?.assess_equivalence(artifact).map(|(a, _)| a)
    }
    /// One authority lock covers assessment, preflight and witness/projection installation.
    /// No callback, provider run or computation is executed here.
    pub fn reconcile_reuse(
        &self,
        artifact: &ArtifactId,
    ) -> Result<ReconciliationOutcome, EquivalenceError> {
        self.mutate(|s| {
            Ok((|| {
                let (assessment, binding) = s.assess_equivalence(artifact)?;
                match assessment.eligibility {
                    ReuseEligibility::AlreadyReusable => {
                        return Ok(ReconciliationOutcome::Unchanged);
                    }
                    ReuseEligibility::Ineligible(reason) => {
                        return Err(EquivalenceError::Ineligible(reason));
                    }
                    ReuseEligibility::ReconciliationEligible => (),
                }
                let binding = binding.ok_or(Error::EngineInvariant)?;
                let slot = slot_of(&s.records[artifact].artifact);
                let eq = s.equivalence.as_ref().ok_or(EquivalenceError::Disabled)?;
                let mut coordinates = eq.heads[&slot];
                let previous_epoch = coordinates.continuity_epoch;
                coordinates.continuity_epoch = next(previous_epoch)?;
                if eq.witnesses.len() >= eq.limits.max_witnesses {
                    return Err(Error::CapacityExceeded("equivalence witnesses".into()).into());
                }
                let witness = ContinuityWitness {
                    artifact: artifact.clone(),
                    previous_epoch,
                    epoch: coordinates.continuity_epoch,
                    effective_dependencies: binding.dependencies.clone(),
                    artifact_bindings: binding
                        .artifacts
                        .iter()
                        .map(|(a, c)| ArtifactBinding {
                            artifact: a.clone(),
                            coordinates: *c,
                        })
                        .collect(),
                };
                let inputs = s.binding_inputs(&binding)?;
                #[cfg(test)]
                if eq.fail_reconcile {
                    return Err(Error::Admission(AdmissionFailure::PublicationRejected).into());
                }
                let key = s.engine_keys[&slot].clone();
                s.engine
                    .replace(&key, coordinates.continuity_epoch, &inputs);
                let eq = s.equivalence.as_mut().unwrap();
                eq.witnesses.insert(
                    (artifact.clone(), coordinates.continuity_epoch),
                    witness.clone(),
                );
                eq.heads.insert(slot, coordinates);
                Ok(ReconciliationOutcome::Reconciled(witness))
            })())
        })?
    }
    pub fn continuity_witness(
        &self,
        artifact: &ArtifactId,
        epoch: u64,
    ) -> Result<Option<ContinuityWitness>, EquivalenceError> {
        let s = self.lock()?;
        Ok(s.equivalence
            .as_ref()
            .ok_or(EquivalenceError::Disabled)?
            .witnesses
            .get(&(artifact.clone(), epoch))
            .cloned())
    }
    pub fn current_validity(
        &self,
        artifact: &ArtifactId,
    ) -> Result<CurrentValidity, EquivalenceError> {
        let s = self.lock()?;
        let r = s
            .records
            .get(artifact)
            .ok_or_else(|| Error::UnknownArtifact(artifact.clone()))?;
        let slot = slot_of(&r.artifact);
        let eq = s.equivalence.as_ref().ok_or(EquivalenceError::Disabled)?;
        let p = eq.records.get(artifact).ok_or(Error::EngineInvariant)?;
        let current = &s.latest[&slot];
        let mut roots = vec![slot.clone()];
        for dep in &r.invocation.dependencies {
            if let Dependency::Artifact(a) = dep {
                roots.push(slot_of(
                    &s.records.get(a).ok_or(Error::EngineInvariant)?.artifact,
                ));
            }
        }
        let (_, validity) = s.checked_plan_scope(PlanPolicy::default(), Some(&roots), false)?;
        let coordinates = if current == artifact {
            eq.heads[&slot]
        } else {
            p.coordinates
        };
        let status = if current != artifact {
            ArtifactStatus::Superseded {
                current: current.clone(),
            }
        } else {
            ArtifactStatus::Current(if validity[&slot] {
                ContextValidity::Valid
            } else {
                ContextValidity::Stale
            })
        };
        let original_snapshot_current = r.invocation.dependencies.iter().all(|d| match d {
            Dependency::Resource(o) => s.resources.get(&o.resource) == Some(o),
            Dependency::Artifact(a) => {
                let producer = slot_of(&s.records[a].artifact);
                s.latest.get(&producer) == Some(a) && validity[&producer]
            }
        }) && p.full.iter().all(|(a, c)| {
            s.coordinates(a)
                .is_ok_and(|current| current.continuity_epoch == c.continuity_epoch)
        });
        let witness = eq
            .witnesses
            .get(&(artifact.clone(), coordinates.continuity_epoch));
        Ok(CurrentValidity {
            captured_artifact_bindings: p
                .full
                .iter()
                .map(|(artifact, coordinates)| ArtifactBinding {
                    artifact: artifact.clone(),
                    coordinates: *coordinates,
                })
                .collect(),
            contract: p.contract.clone(),
            status,
            coordinates,
            original_snapshot_current,
            basis: if witness.is_some() {
                ValidityBasis::ValueContinuity {
                    epoch: coordinates.continuity_epoch,
                }
            } else {
                ValidityBasis::OriginalPublication
            },
            effective_dependencies: s.effective_dependencies(artifact)?.to_vec(),
        })
    }
}
impl<E: DependencyEngine> State<E> {
    pub(crate) fn coordinates(&self, id: &ArtifactId) -> Result<OutputCoordinates, Error> {
        let slot = slot_of(&self.records.get(id).ok_or(Error::EngineInvariant)?.artifact);
        self.equivalence
            .as_ref()
            .and_then(|e| e.heads.get(&slot))
            .copied()
            .ok_or(Error::EngineInvariant)
    }
    // Borrow one stamp; edge validity must not clone the owner's complete fan-in.
    fn binding_stamp(
        &self,
        owner: &ArtifactId,
        input: &ArtifactId,
    ) -> Result<OutputCoordinates, Error> {
        let eq = self.equivalence.as_ref().ok_or(Error::EngineInvariant)?;
        let slot = slot_of(
            &self
                .records
                .get(owner)
                .ok_or(Error::EngineInvariant)?
                .artifact,
        );
        if self.latest.get(&slot) == Some(owner)
            && let Some(w) = eq
                .witnesses
                .get(&(owner.clone(), eq.heads[&slot].continuity_epoch))
        {
            // Authority-created witness bindings are stored in artifact-ID order.
            let index = w
                .artifact_bindings
                .binary_search_by(|b| b.artifact.cmp(input))
                .map_err(|_| Error::EngineInvariant)?;
            return Ok(w.artifact_bindings[index].coordinates);
        }
        eq.records
            .get(owner)
            .and_then(|p| p.original.artifacts.get(input))
            .copied()
            .ok_or(Error::EngineInvariant)
    }
    pub(crate) fn capture_equivalence(
        &self,
        dependencies: &[Dependency],
    ) -> Result<Captured, Error> {
        let mut captured = Captured::default();
        for d in dependencies {
            if let Dependency::Artifact(a) = d {
                captured.full.insert(a.clone(), self.coordinates(a)?);
            }
        }
        Ok(captured)
    }
    pub(crate) fn validate_captured_equivalence(&self, attempt: &AttemptId) -> Result<(), Error> {
        if let Some(eq) = &self.equivalence {
            let captured = eq.pending.get(attempt).ok_or(Error::EngineInvariant)?;
            for (a, c) in &captured.full {
                if self.coordinates(a)?.continuity_epoch != c.continuity_epoch {
                    return Err(Error::StaleDependency);
                }
            }
        }
        Ok(())
    }
    pub(crate) fn binding_current(
        &self,
        owner: &ArtifactId,
        input: &ArtifactId,
    ) -> Result<bool, Error> {
        if self.equivalence.is_none() {
            return Ok(true);
        }
        let c = self.binding_stamp(owner, input)?;
        Ok(self.coordinates(input)?.continuity_epoch == c.continuity_epoch)
    }
    pub(crate) fn continuity_reason(
        &self,
        owner: &ArtifactId,
        input: &ArtifactId,
    ) -> Result<Option<InvalidationReason>, Error> {
        if self.equivalence.is_none() {
            return Ok(None);
        }
        let expected = self.binding_stamp(owner, input)?.continuity_epoch;
        let current = self.coordinates(input)?.continuity_epoch;
        Ok(
            (expected != current).then(|| InvalidationReason::ContextContinuityChanged {
                artifact: input.clone(),
                observed_epoch: expected,
                current_epoch: current,
            }),
        )
    }
    fn guards(&self, dependencies: &[Dependency]) -> Result<BTreeSet<Guard>, Error> {
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        let _stage = crate::native_bench::stage("mandatory_guards");
        let eq = self.equivalence.as_ref().ok_or(Error::EngineInvariant)?;
        let mut guards = BTreeSet::new();
        for d in dependencies {
            match d {
                Dependency::Resource(o)
                    if eq.controls.contains(&o.resource)
                        || o.resource.as_str().starts_with("\0co2-control:") =>
                {
                    guards.insert(Guard::Resource(o.resource.clone(), o.generation));
                }
                Dependency::Resource(_) => (),
                Dependency::Artifact(a) => {
                    for guard in &eq.records.get(a).ok_or(Error::EngineInvariant)?.guards {
                        if !guards.contains(guard) {
                            guards.insert(guard.clone());
                        }
                    }
                    let record = &self.records[a];
                    if restricted(record.invocation.execution) {
                        guards.insert(Guard::Prerequisite(
                            slot_of(&record.artifact),
                            self.coordinates(a)?.continuity_epoch,
                        ));
                    }
                }
            }
        }
        if guards.len() > eq.limits.max_guard_entries {
            return Err(Error::CapacityExceeded("equivalence guards".into()));
        }
        Ok(guards)
    }
    fn guard_history_changed(&self, id: &ArtifactId) -> Result<bool, Error> {
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        let _stage = crate::native_bench::stage("guard_history");
        // Delayed intermediates must carry history through strict AND value edges.
        // Compare even prior inputs removed by the replacement, not a global epoch.
        for dependency in self.effective_dependencies(id)? {
            if let Dependency::Artifact(upstream) = dependency
                && self.binding_stamp(id, upstream)?.mandatory_guard_revision
                    != self.coordinates(upstream)?.mandatory_guard_revision
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(crate) fn prepare_equivalent_output(
        &self,
        attempt: &AttemptId,
        output: &OutputSubmission,
        generation: u64,
        effective: &[Dependency],
    ) -> Result<Published, Error> {
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        let _stage = crate::native_bench::stage("equivalent_output");
        let eq = self.equivalence.as_ref().ok_or(Error::EngineInvariant)?;
        let captured = eq.pending.get(attempt).ok_or(Error::EngineInvariant)?;
        let contract = captured.contracts.get(&output.output).cloned();
        if let Some(c) = &contract {
            for control in &c.mandatory_controls {
                if !effective
                    .iter()
                    .any(|d| matches!(d,Dependency::Resource(o) if &o.resource==control))
                {
                    return Err(Error::DependencyNotAccessible(DependencyRef::Resource(
                        control.clone(),
                    )));
                }
            }
            for (a, _) in &c.artifact_inputs {
                if !effective.contains(&Dependency::Artifact(a.clone())) {
                    return Err(Error::DependencyNotAccessible(DependencyRef::Artifact(
                        a.clone(),
                    )));
                }
            }
        }
        let slot = (
            self.pending(attempt)?.invocation.computation.clone(),
            output.output.clone(),
        );
        let old = eq.heads.get(&slot);
        let old_id = self.latest.get(&slot);
        let guards = self.guards(effective)?;
        let (v, c, m) = if let (Some(old), Some(id)) = (old, old_id) {
            let changed = eq.records[id].guards != guards || self.guard_history_changed(id)?;
            (
                if self.records[id].artifact.value == output.value {
                    old.value_revision
                } else {
                    next(old.value_revision)?
                },
                next(old.continuity_epoch)?,
                if changed {
                    next(old.mandatory_guard_revision)?
                } else {
                    old.mandatory_guard_revision
                },
            )
        } else {
            (1, 1, 1)
        };
        let binding = Binding {
            dependencies: effective.to_vec(),
            artifacts: effective
                .iter()
                .filter_map(|d| {
                    if let Dependency::Artifact(a) = d {
                        Some(a)
                    } else {
                        None
                    }
                })
                .map(|a| Ok((a.clone(), self.coordinates(a)?)))
                .collect::<Result<_, Error>>()?,
        };
        Ok(Published {
            coordinates: OutputCoordinates {
                artifact_generation: generation,
                value_revision: v,
                continuity_epoch: c,
                mandatory_guard_revision: m,
            },
            original: binding,
            full: captured.full.clone(),
            guards,
            contract,
        })
    }
    fn binding_inputs(&self, binding: &Binding) -> Result<Vec<Input>, Error> {
        binding
            .dependencies
            .iter()
            .map(|d| {
                Ok(match d {
                    Dependency::Resource(o) => Input::Resource(o.resource.clone(), o.generation),
                    Dependency::Artifact(a) => {
                        let slot =
                            slot_of(&self.records.get(a).ok_or(Error::EngineInvariant)?.artifact);
                        Input::Computation(
                            self.engine_keys[&slot].clone(),
                            binding
                                .artifacts
                                .get(a)
                                .ok_or(Error::EngineInvariant)?
                                .continuity_epoch,
                        )
                    }
                })
            })
            .collect()
    }
    fn assess_equivalence(
        &self,
        id: &ArtifactId,
    ) -> Result<(ReuseAssessment, Option<Binding>), EquivalenceError> {
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        let _stage = crate::native_bench::stage("reuse_validation");
        let eq = self
            .equivalence
            .as_ref()
            .ok_or(EquivalenceError::Disabled)?;
        let r = self
            .records
            .get(id)
            .ok_or_else(|| Error::UnknownArtifact(id.clone()))?;
        let slot = slot_of(&r.artifact);
        let (plan, _) = self.checked_plan_scope(
            PlanPolicy::default(),
            Some(std::slice::from_ref(&slot)),
            true,
        )?;
        let steps = plan
            .steps
            .iter()
            .map(|step| ((step.computation.clone(), step.output.clone()), step))
            .collect::<BTreeMap<_, _>>();
        let step = steps.get(&slot).ok_or(Error::EngineInvariant)?;
        let mut assessment = ReuseAssessment {
            artifact: id.clone(),
            context_validity: step.validity,
            action: step.action,
            eligibility: ReuseEligibility::AlreadyReusable,
        };
        let reject = |mut a: ReuseAssessment, reason| {
            a.eligibility = ReuseEligibility::Ineligible(reason);
            Ok((a, None))
        };
        if self.latest[&slot] != *id {
            assessment.context_validity = ContextValidity::Stale;
            assessment.action = PlanAction::Block;
            return reject(assessment, ReuseRejection::Superseded);
        }
        if step.validity == ContextValidity::Valid {
            if step.action != PlanAction::Reuse {
                return reject(assessment, ReuseRejection::PrerequisiteNotReady);
            }
            return Ok((assessment, None));
        }
        if r.invocation.execution != ExecutionKind::Deterministic {
            return reject(assessment, ReuseRejection::ExecutionNotEligible);
        }
        let p = eq.records.get(id).ok_or(Error::EngineInvariant)?;
        let Some(contract) = &p.contract else {
            return reject(assessment, ReuseRejection::MissingContract);
        };
        let old = self.effective_dependencies(id)?;
        let semantics = contract
            .artifact_inputs
            .iter()
            .map(|(origin, mode)| (slot_of(&self.records[origin].artifact), *mode))
            .collect::<BTreeMap<_, _>>();
        let mut dependencies = Vec::new();
        let mut artifacts = BTreeMap::new();
        for d in old {
            match d {
                Dependency::Resource(o) => {
                    if self.resources.get(&o.resource) != Some(o) {
                        return reject(assessment, ReuseRejection::StrictDependencyChanged);
                    }
                    dependencies.push(d.clone());
                }
                Dependency::Artifact(a) => {
                    let producer = slot_of(&self.records[a].artifact);
                    let upstream = steps.get(&producer).ok_or(Error::EngineInvariant)?;
                    if upstream.validity != ContextValidity::Valid {
                        return reject(assessment, ReuseRejection::UpstreamUnresolved);
                    }
                    if upstream.action != PlanAction::Reuse {
                        return reject(assessment, ReuseRejection::PrerequisiteNotReady);
                    }
                    let current = &self.latest[&producer];
                    let now = eq.heads[&producer];
                    let before = self.binding_stamp(id, a)?;
                    // The frozen contract refers to ORIGINAL producer slot, never a
                    // caller-supplied replacement or a global equal-value lookup.
                    let mode = semantics.get(&producer).copied().unwrap_or_default();
                    if mode == DependencySemantics::ArtifactVersion {
                        if current != a || now.continuity_epoch != before.continuity_epoch {
                            return reject(assessment, ReuseRejection::StrictDependencyChanged);
                        }
                    } else {
                        if now.value_revision != before.value_revision {
                            return reject(assessment, ReuseRejection::ValueChanged);
                        }
                        if now.mandatory_guard_revision != before.mandatory_guard_revision {
                            return reject(assessment, ReuseRejection::MandatoryControlChanged);
                        }
                    }
                    dependencies.push(Dependency::Artifact(current.clone()));
                    artifacts.insert(current.clone(), now);
                }
            }
        }
        if self.guards(&dependencies)? != p.guards || self.guard_history_changed(id)? {
            return reject(assessment, ReuseRejection::MandatoryControlChanged);
        }
        assessment.eligibility = ReuseEligibility::ReconciliationEligible;
        Ok((
            assessment,
            Some(Binding {
                dependencies,
                artifacts,
            }),
        ))
    }
}

/// Logical retained native metadata, excluding allocator and Salsa overhead.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EquivalenceStatistics {
    pub retained_witnesses: usize,
    pub retained_records: usize,
    pub captured_bindings: usize,
    pub guard_entries: usize,
    pub logical_metadata_bytes: usize,
    pub reclaimed_witnesses: u64,
}
impl EquivalenceState {
    pub(crate) fn statistics(&self) -> EquivalenceStatistics {
        use crate::lifecycle::{dep_bytes, ref_bytes};
        use std::mem::size_of;
        let mut s = EquivalenceStatistics {
            retained_witnesses: self.witnesses.len(),
            retained_records: self.records.len(),
            reclaimed_witnesses: self.reclaimed_witnesses,
            ..Default::default()
        };
        let bindings = |b: &BTreeMap<ArtifactId, OutputCoordinates>| {
            b.keys()
                .map(|id| id.as_str().len() + size_of::<OutputCoordinates>())
                .sum::<usize>()
        };
        let contract_bytes = |c: &TrustedOutputContract| {
            c.output.as_str().len()
                + c.artifact_inputs
                    .iter()
                    .map(|(id, _)| id.as_str().len() + size_of::<DependencySemantics>())
                    .sum::<usize>()
                + c.mandatory_controls
                    .iter()
                    .map(|id| id.as_str().len())
                    .sum::<usize>()
        };
        for (id, p) in &self.records {
            s.guard_entries += p.guards.len();
            s.captured_bindings += p.full.len() + p.original.artifacts.len();
            s.logical_metadata_bytes += id.as_str().len()
                + size_of::<Published>()
                + bindings(&p.full)
                + bindings(&p.original.artifacts)
                + p.original.dependencies.iter().map(dep_bytes).sum::<usize>()
                + p.contract.as_ref().map_or(0, contract_bytes)
                + p.guards
                    .iter()
                    .map(|g| match g {
                        Guard::Resource(id, _) => id.as_str().len() + 8,
                        Guard::Prerequisite((c, o), _) => c.as_str().len() + o.as_str().len() + 8,
                    })
                    .sum::<usize>();
        }
        for ((id, _), w) in &self.witnesses {
            s.captured_bindings += w.artifact_bindings.len();
            s.logical_metadata_bytes += 2 * id.as_str().len()
                + size_of::<ContinuityWitness>()
                + 8
                + w.effective_dependencies
                    .iter()
                    .map(dep_bytes)
                    .sum::<usize>()
                + w.artifact_bindings
                    .iter()
                    .map(|b| {
                        ref_bytes(&DependencyRef::Artifact(b.artifact.clone()))
                            + size_of::<OutputCoordinates>()
                    })
                    .sum::<usize>();
        }
        for (id, p) in &self.pending {
            s.captured_bindings += p.full.len();
            s.logical_metadata_bytes += id.as_str().len()
                + bindings(&p.full)
                + p.contracts.values().map(contract_bytes).sum::<usize>();
        }
        s.logical_metadata_bytes += self
            .heads
            .iter()
            .map(|((c, o), _)| c.as_str().len() + o.as_str().len() + size_of::<OutputCoordinates>())
            .sum::<usize>()
            + self
                .controls
                .iter()
                .map(|r| r.as_str().len())
                .sum::<usize>();
        s
    }
}
impl Coherence {
    pub fn equivalence_statistics(&self) -> Result<EquivalenceStatistics, EquivalenceError> {
        let s = self.lock()?;
        Ok(s.equivalence
            .as_ref()
            .ok_or(EquivalenceError::Disabled)?
            .statistics())
    }
}
impl<E: DependencyEngine> State<E> {
    pub(crate) fn captured_continuity_epoch(
        &self,
        owner: &ArtifactId,
        input: &ArtifactId,
    ) -> Result<u64, Error> {
        Ok(self.binding_stamp(owner, input)?.continuity_epoch)
    }
    /// One mark closure for immutable original snapshots, current support and
    /// captured historical continuity. previous_epoch is explicitly a weak link.
    pub(crate) fn mark_equivalence_support(
        &self,
        live: &mut BTreeSet<ArtifactId>,
    ) -> Result<BTreeSet<(ArtifactId, u64)>, Error> {
        let eq = self.equivalence.as_ref().ok_or(Error::EngineInvariant)?;
        let mut tasks: Vec<(ArtifactId, Option<OutputCoordinates>)> =
            live.iter().cloned().map(|a| (a, None)).collect();
        for (attempt, captured) in &eq.pending {
            if matches!(
                self.attempts.get(attempt),
                Some(crate::store::Attempt::Pending(_))
            ) {
                tasks.extend(captured.full.iter().map(|(id, c)| (id.clone(), Some(*c))));
            }
        }
        let mut records = BTreeSet::new();
        let mut witnesses = BTreeSet::new();
        while let Some((id, stamp)) = tasks.pop() {
            let p = eq.records.get(&id).ok_or(Error::EngineInvariant)?;
            let record = self.records.get(&id).ok_or(Error::EngineInvariant)?;
            live.insert(id.clone());
            if records.insert(id.clone()) {
                for d in &record.invocation.dependencies {
                    if let Dependency::Artifact(a) = d
                        && !p.full.contains_key(a)
                    {
                        return Err(Error::EngineInvariant);
                    }
                }
                tasks.extend(p.full.iter().map(|(a, c)| (a.clone(), Some(*c))));
                let slot = slot_of(&record.artifact);
                if self.latest.get(&slot) == Some(&id) {
                    tasks.push((
                        id.clone(),
                        Some(*eq.heads.get(&slot).ok_or(Error::EngineInvariant)?),
                    ));
                }
            }
            if let Some(c) = stamp {
                if c.artifact_generation != p.coordinates.artifact_generation
                    || c.value_revision != p.coordinates.value_revision
                    || c.mandatory_guard_revision != p.coordinates.mandatory_guard_revision
                    || c.continuity_epoch < p.coordinates.continuity_epoch
                {
                    return Err(Error::EngineInvariant);
                }
                if c.continuity_epoch == p.coordinates.continuity_epoch {
                    continue;
                }
                let key = (id.clone(), c.continuity_epoch);
                if witnesses.insert(key.clone()) {
                    let w = eq.witnesses.get(&key).ok_or(Error::EngineInvariant)?;
                    if w.artifact != id
                        || w.epoch != c.continuity_epoch
                        || w.previous_epoch >= w.epoch
                    {
                        return Err(Error::EngineInvariant);
                    }
                    let refs = w
                        .effective_dependencies
                        .iter()
                        .filter_map(|d| {
                            if let Dependency::Artifact(a) = d {
                                Some(a)
                            } else {
                                None
                            }
                        })
                        .collect::<BTreeSet<_>>();
                    if refs != w.artifact_bindings.iter().map(|b| &b.artifact).collect() {
                        return Err(Error::EngineInvariant);
                    }
                    tasks.extend(
                        w.artifact_bindings
                            .iter()
                            .map(|b| (b.artifact.clone(), Some(b.coordinates))),
                    );
                }
            }
        }
        Ok(witnesses)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(c: &Coherence, n: u64, value: &[u8]) -> Result<ComputationRecord, Error> {
        let a = AttemptId::from(format!("a{n}"));
        c.begin_with_execution(
            a.clone(),
            "A".into(),
            &["code".into(), "data".into()],
            &[],
            ExecutionKind::Deterministic,
        )?;
        c.complete(&a, format!("A{n}").into(), value.to_vec())
    }
    fn setup() -> Coherence {
        let c = Coherence::with_dependency_equivalence(
            LifecycleConfig::default(),
            EquivalenceLimits::default(),
        )
        .unwrap();
        c.register_mandatory_resource("code".into(), "1".into())
            .unwrap();
        c.register_resource("data".into(), "1".into()).unwrap();
        source(&c, 1, b"same").unwrap();
        c
    }
    fn consumer(c: &Coherence) {
        c.begin_contracted(
            "b".into(),
            "B".into(),
            &["code".into()],
            &["A1".into()],
            DependencyStrategy::InvocationLevel,
            ExecutionKind::Deterministic,
            &[TrustedOutputContract {
                output: OutputId::default(),
                artifact_inputs: vec![("A1".into(), DependencySemantics::ExactBytes)],
                mandatory_controls: vec!["code".into()],
            }],
        )
        .unwrap();
        c.complete(&"b".into(), "B".into(), vec![0, 255]).unwrap();
    }
    #[test]
    fn missing_required_witness_rejects_collection_before_any_reclamation() {
        let c = setup();
        consumer(&c);
        source(&c, 2, b"same").unwrap();
        c.reconcile_reuse(&"B".into()).unwrap();
        source(&c, 3, b"same").unwrap();
        let (ids, floors, collections) = {
            let mut s = c.lock().unwrap();
            s.lifecycle.config.retention = Some(crate::RetentionPolicy::default());
            s.equivalence
                .as_mut()
                .unwrap()
                .witnesses
                .remove(&("B".into(), 2));
            (
                s.records.keys().cloned().collect::<Vec<_>>(),
                s.equivalence.as_ref().unwrap().heads.clone(),
                s.lifecycle.collections,
            )
        };
        assert!(matches!(c.collect(), Err(Error::EngineInvariant)));
        let s = c.lock().unwrap();
        assert_eq!(s.records.keys().cloned().collect::<Vec<_>>(), ids);
        assert_eq!(s.equivalence.as_ref().unwrap().heads, floors);
        assert_eq!(s.lifecycle.collections, collections);
    }
    #[test]
    fn collection_preserves_exhausted_slot_revision_floors() {
        for field in ["generation", "value", "context", "guard"] {
            let c = setup();
            {
                let mut s = c.lock().unwrap();
                let slot = ("A".into(), OutputId::default());
                let eq = s.equivalence.as_mut().unwrap();
                let h = eq.heads.get_mut(&slot).unwrap();
                match field {
                    "generation" => h.artifact_generation = u64::MAX,
                    "value" => h.value_revision = u64::MAX,
                    "context" => h.continuity_epoch = u64::MAX,
                    _ => h.mandatory_guard_revision = u64::MAX,
                };
                let coords = *h;
                eq.records.get_mut(&"A1".into()).unwrap().coordinates = coords;
                if field == "generation" {
                    s.slot_generations.insert(slot.clone(), u64::MAX);
                    s.lifecycle.record_generations.insert("A1".into(), u64::MAX);
                }
                s.engine = s.rebuild_engine().unwrap();
            }
            c.collect().unwrap();
            let before = c.current_validity(&"A1".into()).unwrap();
            if field == "guard" {
                c.register_resource("code".into(), "2".into()).unwrap();
            }
            assert_eq!(
                source(
                    &c,
                    2,
                    if field == "value" {
                        b"different"
                    } else {
                        b"same"
                    }
                ),
                Err(Error::GenerationExhausted)
            );
            assert_eq!(
                c.current_validity(&"A1".into()).unwrap().coordinates,
                before.coordinates
            );
            assert!(c.record(&"A2".into()).is_err());
        }
    }
    #[test]
    fn scoped_checker_matches_full_audit_after_data_control_and_continuity_changes() {
        let c = setup();
        consumer(&c);
        c.register_resource("other".into(), "1".into()).unwrap();
        for (name, kind, parent) in [
            ("human", ExecutionKind::HumanDecision, Some("B")),
            ("effect", ExecutionKind::SideEffectingOperation, Some("B")),
            (
                "irreversible",
                ExecutionKind::IrreversibleOperation,
                Some("B"),
            ),
            ("unknown", ExecutionKind::Unknown, None),
            ("probabilistic", ExecutionKind::ProbabilisticReasoning, None),
            ("observation", ExecutionKind::ReadOnlyObservation, None),
            ("island", ExecutionKind::Deterministic, None),
            (
                "blocked-proxy",
                ExecutionKind::Deterministic,
                Some("unknown"),
            ),
        ] {
            let attempt = AttemptId::from(format!("{name}-1"));
            let artifacts = parent.into_iter().map(ArtifactId::from).collect::<Vec<_>>();
            c.begin_with_execution(
                attempt.clone(),
                name.into(),
                &["other".into()],
                &artifacts,
                kind,
            )
            .unwrap();
            c.complete(&attempt, name.into(), vec![]).unwrap();
        }
        for round in 1..=40 {
            if round % 5 == 0 {
                c.register_resource("other".into(), round.to_string().into())
                    .unwrap();
            }
            if round % 7 == 0 {
                c.register_resource("code".into(), round.to_string().into())
                    .unwrap();
            }
            c.register_resource("data".into(), round.to_string().into())
                .unwrap();
            source(
                &c,
                round + 1,
                if round % 3 == 0 {
                    b"different"
                } else {
                    b"same"
                },
            )
            .unwrap();
            if c.reconcile_reuse(&"B".into()).is_err() {
                let attempt = AttemptId::from(format!("b{round}"));
                c.begin_contracted(
                    attempt.clone(),
                    "B".into(),
                    &["code".into()],
                    &[format!("A{}", round + 1).into()],
                    DependencyStrategy::InvocationLevel,
                    ExecutionKind::Deterministic,
                    &[TrustedOutputContract {
                        output: OutputId::default(),
                        artifact_inputs: vec![(
                            format!("A{}", round + 1).into(),
                            DependencySemantics::ExactBytes,
                        )],
                        mandatory_controls: vec!["code".into()],
                    }],
                )
                .unwrap();
                c.complete(&attempt, format!("B{round}").into(), vec![0, 255])
                    .unwrap();
            }
            if round % 4 == 0 {
                c.collect().unwrap();
            }
            let s = c.lock().unwrap();
            for allow_probabilistic_recomputation in [false, true] {
                let policy = PlanPolicy {
                    allow_probabilistic_recomputation,
                };
                let (full, validity) = s.action_plan(policy).unwrap();
                for slot in s.latest.keys() {
                    let (scoped, view) = s
                        .checked_plan_scope(policy, Some(std::slice::from_ref(slot)), true)
                        .unwrap();
                    let actual = scoped
                        .steps
                        .iter()
                        .find(|p| p.computation == slot.0 && p.output == slot.1)
                        .unwrap();
                    let expected = full
                        .steps
                        .iter()
                        .find(|p| p.computation == slot.0 && p.output == slot.1)
                        .unwrap();
                    assert_eq!(actual, expected);
                    assert!(view.iter().all(|(k, v)| validity.get(k) == Some(v)));
                    let (no_actions, context) = s
                        .checked_plan_scope(policy, Some(std::slice::from_ref(slot)), false)
                        .unwrap();
                    assert!(no_actions.steps.is_empty());
                    assert_eq!(context, view);
                }
            }
        }
    }
    #[test]
    fn coordinate_exhaustion_never_publishes_partial_records() {
        for field in ["generation", "value", "context", "guard"] {
            let c = setup();
            {
                let mut s = c.lock().unwrap();
                let slot = ("A".into(), OutputId::default());
                if field == "generation" {
                    s.slot_generations.insert(slot.clone(), u64::MAX);
                }
                let h = s
                    .equivalence
                    .as_mut()
                    .unwrap()
                    .heads
                    .get_mut(&slot)
                    .unwrap();
                match field {
                    "value" => h.value_revision = u64::MAX,
                    "context" => h.continuity_epoch = u64::MAX,
                    "guard" => h.mandatory_guard_revision = u64::MAX,
                    _ => (),
                }
            }
            if field == "guard" {
                c.register_resource("code".into(), "2".into()).unwrap();
            }
            let before = c.current_validity(&"A1".into()).unwrap();
            let result = source(
                &c,
                2,
                if field == "value" {
                    b"changed"
                } else {
                    b"same"
                },
            );
            assert_eq!(result, Err(Error::GenerationExhausted), "{field}");
            assert!(c.record(&"A2".into()).is_err());
            assert_eq!(before, c.current_validity(&"A1".into()).unwrap());
        }
    }
    #[test]
    fn failed_reconciliation_and_epoch_exhaustion_leave_support_untouched() {
        let c = setup();
        consumer(&c);
        source(&c, 2, b"same").unwrap();
        let before = c.current_validity(&"B".into()).unwrap();
        c.lock()
            .unwrap()
            .equivalence
            .as_mut()
            .unwrap()
            .fail_reconcile = true;
        assert!(c.reconcile_reuse(&"B".into()).is_err());
        assert_eq!(c.current_validity(&"B".into()).unwrap(), before);
        assert_eq!(
            c.lock()
                .unwrap()
                .equivalence
                .as_ref()
                .unwrap()
                .witnesses
                .len(),
            0
        );
        {
            let mut s = c.lock().unwrap();
            let eq = s.equivalence.as_mut().unwrap();
            eq.fail_reconcile = false;
            eq.heads
                .get_mut(&("B".into(), OutputId::default()))
                .unwrap()
                .continuity_epoch = u64::MAX;
        }
        assert_eq!(
            c.reconcile_reuse(&"B".into()),
            Err(EquivalenceError::Core(Error::GenerationExhausted))
        );
        assert_eq!(
            c.lock()
                .unwrap()
                .equivalence
                .as_ref()
                .unwrap()
                .witnesses
                .len(),
            0
        );
    }
    #[test]
    fn witness_capacity_fails_closed_without_discarding_required_history() {
        let c = setup();
        consumer(&c);
        c.lock()
            .unwrap()
            .equivalence
            .as_mut()
            .unwrap()
            .limits
            .max_witnesses = 1;
        source(&c, 2, b"same").unwrap();
        c.reconcile_reuse(&"B".into()).unwrap();
        source(&c, 3, b"same").unwrap();
        let before = c.current_validity(&"B".into()).unwrap();
        assert!(matches!(
            c.reconcile_reuse(&"B".into()),
            Err(EquivalenceError::Core(Error::CapacityExceeded(_)))
        ));
        assert_eq!(c.current_validity(&"B".into()).unwrap(), before);
        assert!(c.continuity_witness(&"B".into(), 2).unwrap().is_some());
    }
    #[test]
    fn native_checker_detects_corrupt_binding_projection() {
        let c = setup();
        consumer(&c);
        c.lock()
            .unwrap()
            .equivalence
            .as_mut()
            .unwrap()
            .records
            .get_mut(&"B".into())
            .unwrap()
            .original
            .artifacts
            .get_mut(&"A1".into())
            .unwrap()
            .continuity_epoch += 1;
        assert_eq!(c.plan_actions(), Err(Error::EngineInvariant));
        assert_eq!(c.artifact_status(&"B".into()), Err(Error::EngineInvariant));
    }
    #[test]
    fn control_registration_rejects_empty_reserved_and_reclassified_sources() {
        let c = setup();
        assert!(
            c.register_mandatory_resource("".into(), "1".into())
                .is_err()
        );
        assert!(
            c.register_mandatory_resource("x".into(), "".into())
                .is_err()
        );
        assert!(
            c.register_mandatory_resource("\0co2-control:provider:fake".into(), "1".into())
                .is_err()
        );
        assert!(
            c.register_mandatory_resource("data".into(), "1".into())
                .is_err()
        );
    }
    #[cfg(feature = "persistence-sqlite")]
    #[test]
    fn native_equivalence_cannot_be_serialized_or_enter_durable_preparation() {
        let c = setup();
        let s = c.lock().unwrap();
        let identity = crate::persistence::model::IdentityContext {
            namespace: [9; 16],
            boot: 1,
            revision: 1,
            captured_memory_scope: 0,
        };
        assert!(crate::persistence::model::DomainImage::capture(&s, identity).is_err());
        assert!(s.fork_for_preparation().is_err());
    }

    #[cfg(feature = "provider-admission")]
    #[test]
    fn real_native_admission_controls_fence_equal_provider_outputs() {
        use crate::local_admission::{ExecutionRequest, InputSnapshot};
        let c = setup();
        let enroll = |version: &str| {
            c.enroll_local(
                "provider".into(),
                version.into(),
                BTreeMap::from([("profile".into(), "1".into())]),
            )
            .unwrap()
        };
        let run = |enrollment: &crate::local_admission::Enrollment, n: &str| {
            let k = c
                .prepare_local(
                    enrollment,
                    ExecutionRequest {
                        attempt: n.into(),
                        computation: "producer".into(),
                        execution: n.into(),
                        artifact: n.into(),
                        profile: "profile".into(),
                        workload_binding: b"code".to_vec(),
                        resources: vec![InputSnapshot {
                            resource: "data".into(),
                            version: "1".into(),
                            value: vec![7],
                        }],
                        artifacts: vec![],
                    },
                )
                .unwrap();
            c.start_local(&k).unwrap();
            c.read_local(&k, 0, "run").unwrap();
            c.seal_local(&k, vec![7]).unwrap();
            c.admit_local(&k).unwrap()
        };
        let one = run(&enroll("config1"), "P1");
        c.begin_contracted(
            "b".into(),
            "B".into(),
            &["code".into()],
            &["P1".into()],
            DependencyStrategy::InvocationLevel,
            ExecutionKind::Deterministic,
            &[TrustedOutputContract {
                output: OutputId::default(),
                artifact_inputs: vec![("P1".into(), DependencySemantics::ExactBytes)],
                mandatory_controls: vec!["code".into()],
            }],
        )
        .unwrap();
        c.complete(&"b".into(), "B".into(), vec![]).unwrap();
        let two = run(&enroll("config2"), "P2");
        assert_eq!(one.artifact.value, two.artifact.value);
        assert_eq!(
            two.provenance.assurance,
            DependencyAssurance::ScopedRuntimeEnforced
        );
        assert_eq!(
            c.current_validity(&"P2".into())
                .unwrap()
                .coordinates
                .value_revision,
            1
        );
        assert_eq!(
            c.assess_reuse(&"B".into()).unwrap().eligibility,
            ReuseEligibility::Ineligible(ReuseRejection::MandatoryControlChanged)
        );
        assert!(c.reconcile_reuse(&"B".into()).is_err());
        assert_eq!(c.record(&"P1".into()).unwrap(), one);
    }
}
