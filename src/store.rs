use crate::domain::*;
use crate::engine::{DependencyEngine, Input, SalsaEngine};
use crate::lifecycle::{IdentityKind, LifecycleState};
use crate::local_admission::{AdmissionState, RequiredAdmission};
use std::collections::{BTreeMap, BTreeSet};
use std::mem::ManuallyDrop;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

#[cfg(all(
    test,
    feature = "native-bench-instrumentation",
    not(feature = "persistence-sqlite")
))]
type StateGuard<'a> = crate::native_bench::HeldGuard<'a>;
#[cfg(not(all(
    test,
    feature = "native-bench-instrumentation",
    not(feature = "persistence-sqlite")
)))]
type StateGuard<'a> = std::sync::MutexGuard<'a, State<SalsaEngine>>;

pub(crate) type Slot = (ComputationId, OutputId);

#[derive(Clone)]
pub(crate) struct Pending {
    pub(crate) invocation: Invocation,
    pub(crate) computation_generation: u64,
    pub(crate) observed: BTreeSet<DependencyRef>,
    pub(crate) required: Option<Box<RequiredAdmission>>,
}

#[derive(Clone)]
pub(crate) enum Attempt {
    Pending(Pending),
    Completed,
    Abandoned,
    #[cfg_attr(not(feature = "provider-admission"), allow(dead_code))]
    Failed,
}

pub(crate) struct State<E> {
    #[cfg(feature = "dependency-equivalence")]
    pub(crate) equivalence: Option<crate::equivalence::EquivalenceState>,
    #[cfg(feature = "persistence-sqlite")]
    pub(crate) durable: Option<crate::persistence::driver::DurableState>,
    #[cfg(feature = "persistence-sqlite")]
    pub(crate) recovery: crate::persistence::recovery::RecoveryState,
    pub(crate) engine: E,
    pub(crate) structure: crate::graph::StructuralGraph<Slot>,
    pub(crate) lifecycle: LifecycleState,
    pub(crate) resources: BTreeMap<ResourceId, Observation>,
    pub(crate) latest: BTreeMap<Slot, ArtifactId>,
    pub(crate) slot_generations: BTreeMap<Slot, u64>,
    pub(crate) engine_keys: BTreeMap<Slot, ComputationId>,
    pub(crate) next_engine_id: u64,
    pub(crate) computation_generations: BTreeMap<ComputationId, u64>,
    pub(crate) records: BTreeMap<ArtifactId, std::sync::Arc<ComputationRecord>>,
    pub(crate) attempts: BTreeMap<AttemptId, Attempt>,
    #[cfg_attr(not(feature = "provider-admission"), allow(dead_code))]
    pub(crate) admission: AdmissionState,
    #[cfg(test)]
    pub(crate) fail_before_publish: bool,
}
impl<E: Default> Default for State<E> {
    fn default() -> Self {
        Self {
            #[cfg(feature = "persistence-sqlite")]
            durable: None,
            #[cfg(feature = "persistence-sqlite")]
            recovery: Default::default(),
            admission: AdmissionState::default(),
            lifecycle: LifecycleState::default(),
            #[cfg(test)]
            fail_before_publish: false,
            engine: E::default(),
            structure: Default::default(),
            #[cfg(feature = "dependency-equivalence")]
            equivalence: None,
            resources: BTreeMap::new(),
            latest: BTreeMap::new(),
            slot_generations: BTreeMap::new(),
            engine_keys: BTreeMap::new(),
            next_engine_id: 0,
            computation_generations: BTreeMap::new(),
            records: BTreeMap::new(),
            attempts: BTreeMap::new(),
        }
    }
}

/// Single in-process authority; share this instance for all updates and commits.
pub struct Coherence {
    pub(crate) state: ManuallyDrop<Mutex<State<SalsaEngine>>>,
    pub(crate) creator_pid: u32,
    #[cfg_attr(not(feature = "persistence-sqlite"), allow(dead_code))]
    pub(crate) durable_mode: bool,
    pub(crate) closed: AtomicBool,
}
impl Default for Coherence {
    fn default() -> Self {
        Self::from_state(State::default(), false)
    }
}
impl Drop for Coherence {
    fn drop(&mut self) {
        // Do not touch inherited SQLite/Salsa/mutexes after fork. OS descriptors
        // disappear at process exit; the child never owns the parent's record locks.
        if self.creator_pid == std::process::id() {
            unsafe {
                ManuallyDrop::drop(&mut self.state);
            }
        }
    }
}

/// Capability for reads scoped to the invocation's host-declared accessible set.
/// It cannot prevent ambient reads or establish isolation of arbitrary host code.
pub struct ScopedContext<'a> {
    core: &'a Coherence,
    attempt: AttemptId,
}

impl ScopedContext<'_> {
    /// Authorize and record a resource observation. The host owns the resource
    /// bytes and must ensure they match this observation's version.
    pub fn resource(&self, id: &ResourceId) -> Result<Observation, Error> {
        self.core.mutate(|state| {
            let pending = state.pending(&self.attempt)?.clone();
            if pending.required.is_some() {
                return Err(Error::Admission(AdmissionFailure::EvidenceRequired));
            }
            let key = DependencyRef::Resource(id.clone());
            let observation = pending
                .invocation
                .dependencies
                .iter()
                .find_map(|dep| match dep {
                    Dependency::Resource(obs) if &obs.resource == id => Some(obs.clone()),
                    _ => None,
                })
                .ok_or_else(|| Error::DependencyNotAccessible(key.clone()))?;
            if state.resources.get(id) != Some(&observation) {
                return Err(Error::StaleDependency);
            }
            state.pending_mut(&self.attempt)?.observed.insert(key);
            Ok(observation)
        })
    }

    /// Read an accessible, current artifact and record its use.
    pub fn artifact(&self, id: &ArtifactId) -> Result<Artifact, Error> {
        self.core.mutate(|state| {
            let pending = state.pending(&self.attempt)?;
            if pending.required.is_some() {
                return Err(Error::Admission(AdmissionFailure::EvidenceRequired));
            }
            let key = DependencyRef::Artifact(id.clone());
            if !pending
                .invocation
                .dependencies
                .iter()
                .any(|dep| matches!(dep, Dependency::Artifact(a) if a == id))
            {
                return Err(Error::DependencyNotAccessible(key));
            }
            #[cfg(feature = "dependency-equivalence")]
            state.validate_captured_equivalence(&self.attempt)?;
            let record = state.records.get(id).ok_or(Error::EngineInvariant)?;
            let slot = slot_of(&record.artifact);
            if state.latest.get(&slot) != Some(id) || !state.output_is_valid(&slot)? {
                return Err(Error::StaleDependency);
            }
            let artifact = record.artifact.clone();
            state.pending_mut(&self.attempt)?.observed.insert(key);
            Ok(artifact)
        })
    }
}

pub(crate) fn slot_of(artifact: &Artifact) -> Slot {
    (artifact.computation.clone(), artifact.output.clone())
}
pub(crate) fn dep_ref(dep: &Dependency) -> DependencyRef {
    match dep {
        Dependency::Resource(obs) => DependencyRef::Resource(obs.resource.clone()),
        Dependency::Artifact(id) => DependencyRef::Artifact(id.clone()),
    }
}

impl Coherence {
    pub fn new() -> Self {
        Self::default()
    }
    pub(crate) fn from_state(state: State<SalsaEngine>, durable_mode: bool) -> Self {
        Self {
            state: ManuallyDrop::new(Mutex::new(state)),
            creator_pid: std::process::id(),
            durable_mode,
            closed: AtomicBool::new(false),
        }
    }
    pub(crate) fn check_process(&self) -> Result<(), Error> {
        if self.creator_pid != std::process::id() {
            return Err(Error::ForkedAuthority);
        }
        Ok(())
    }
    pub(crate) fn lock_admin(&self) -> Result<StateGuard<'_>, Error> {
        self.check_process()?;
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::AuthorityClosed);
        }
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        let lock_started = crate::native_bench::lock_started();
        let guard = self.state.lock().map_err(|_| Error::LockPoisoned)?;
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        crate::native_bench::lock_acquired(lock_started);
        #[cfg(all(
            test,
            feature = "native-bench-instrumentation",
            not(feature = "persistence-sqlite")
        ))]
        let guard = crate::native_bench::HeldGuard::new(guard);
        #[cfg(feature = "persistence-sqlite")]
        let mut guard = guard;
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::AuthorityClosed);
        }
        #[cfg(feature = "persistence-sqlite")]
        if let Some(d) = guard.durable.as_mut()
            && d.owner.as_ref().is_some_and(|o| o.verify().is_err())
        {
            d.fault = Some(crate::persistence::driver::Fault::Lineage);
        }
        #[cfg(feature = "persistence-sqlite")]
        if guard.durable.as_ref().is_some_and(|d| d.fault.is_some()) {
            return Err(Error::AuthorityFaulted);
        }
        Ok(guard)
    }
    pub(crate) fn lock(&self) -> Result<StateGuard<'_>, Error> {
        let guard = self.lock_admin()?;
        #[cfg(feature = "persistence-sqlite")]
        if !guard.recovery.ready() {
            return Err(Error::RecoveryRequired);
        }
        Ok(guard)
    }
    pub fn is_closed(&self) -> Result<bool, Error> {
        self.check_process()?;
        Ok(self.closed.load(Ordering::Acquire))
    }
    #[doc(hidden)]
    pub fn check_runtime_access(&self) -> Result<(), Error> {
        drop(self.lock()?);
        Ok(())
    }
    #[doc(hidden)]
    pub fn check_runtime_admin_access(&self) -> Result<(), Error> {
        drop(self.lock_admin()?);
        Ok(())
    }
    pub fn close(&self) -> Result<(), Error> {
        self.check_process()?;
        let _state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        #[cfg(feature = "persistence-sqlite")]
        {
            let mut state = _state;
            drop(state.durable.take());
        }
        Ok(())
    }
    #[cfg(any(feature = "persistence-sqlite", feature = "provider-admission"))]
    pub(crate) fn mutate_admin<T>(
        &self,
        operation: impl FnOnce(&mut State<SalsaEngine>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        #[cfg(feature = "persistence-sqlite")]
        {
            let mut guard = self.lock_admin()?;
            if guard.durable.is_some() {
                return crate::persistence::driver::apply(&mut guard, operation);
            }
            operation(&mut guard)
        }
        #[cfg(not(feature = "persistence-sqlite"))]
        {
            self.mutate(operation)
        }
    }

    /// Sole entry point for live authoritative mutations. No external execution here.
    pub(crate) fn mutate<T>(
        &self,
        operation: impl FnOnce(&mut State<SalsaEngine>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut guard = self.lock()?;
        #[cfg(feature = "persistence-sqlite")]
        if guard.durable.is_some() {
            return crate::persistence::driver::apply(&mut guard, operation);
        }
        operation(&mut guard)
    }

    pub(crate) fn mutate_lifecycle<T>(
        &self,
        operation: impl FnOnce(&mut LifecycleState, u64) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut guard = self.lock()?;
        #[cfg(feature = "persistence-sqlite")]
        if guard.durable.is_some() {
            return crate::persistence::driver::apply_lifecycle(&mut guard, operation);
        }
        let authority = guard.admission.authority;
        operation(&mut guard.lifecycle, authority)
    }

    pub fn register_resource(
        &self,
        resource: ResourceId,
        version: ResourceVersion,
    ) -> Result<VersionChange, Error> {
        self.mutate(|state| {
            if resource.as_str().is_empty() || version.as_str().is_empty() {
                return Err(Error::EmptyIdentifier);
            }
            if resource.as_str().starts_with("\0co2-control:") {
                return Err(Error::Admission(AdmissionFailure::ReservedControl));
            }
            state.put_resource(resource, version)
        })
    }
}

impl<E: DependencyEngine> State<E> {
    pub(crate) fn put_resource(
        &mut self,
        resource: ResourceId,
        version: ResourceVersion,
    ) -> Result<VersionChange, Error> {
        self.lifecycle.text(resource.as_str())?;
        self.lifecycle.text(version.as_str())?;
        self.lifecycle.check(
            "resources",
            self.resources.len(),
            usize::from(!self.resources.contains_key(&resource)),
            self.lifecycle.config.max_resources,
        )?;
        let state = self;
        let (generation, change) = match state.resources.get(&resource) {
            Some(previous) if previous.version == version => return Ok(VersionChange::Unchanged),
            Some(previous) => (
                previous
                    .generation
                    .checked_add(1)
                    .ok_or(Error::GenerationExhausted)?,
                VersionChange::Changed,
            ),
            None => (1, VersionChange::Registered),
        };
        state.engine.resource_changed(&resource, generation);
        state.resources.insert(
            resource.clone(),
            Observation {
                resource,
                version,
                generation,
            },
        );
        Ok(change)
    }
}

impl Coherence {
    /// Missing execution semantics are unknown and therefore conservatively blocked.
    pub fn begin(
        &self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
    ) -> Result<Invocation, Error> {
        self.begin_with_strategy_and_execution(
            attempt,
            computation,
            resources,
            artifacts,
            DependencyStrategy::InvocationLevel,
            ExecutionKind::Unknown,
        )
    }

    pub fn begin_with_execution(
        &self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
        execution: ExecutionKind,
    ) -> Result<Invocation, Error> {
        self.begin_with_strategy_and_execution(
            attempt,
            computation,
            resources,
            artifacts,
            DependencyStrategy::InvocationLevel,
            execution,
        )
    }

    pub fn begin_with_strategy(
        &self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
        strategy: DependencyStrategy,
    ) -> Result<Invocation, Error> {
        self.begin_with_strategy_and_execution(
            attempt,
            computation,
            resources,
            artifacts,
            strategy,
            ExecutionKind::Unknown,
        )
    }

    /// Capture the entire accessible context; classification is host-supplied.
    pub fn begin_with_strategy_and_execution(
        &self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
        strategy: DependencyStrategy,
        execution: ExecutionKind,
    ) -> Result<Invocation, Error> {
        self.mutate(|s| {
            s.begin_invocation(
                attempt,
                computation,
                resources,
                artifacts,
                strategy,
                execution,
            )
        })
    }

    pub fn context(&self, attempt: &AttemptId) -> Result<ScopedContext<'_>, Error> {
        if self.lock()?.pending(attempt)?.required.is_some() {
            return Err(Error::Admission(AdmissionFailure::EvidenceRequired));
        }
        Ok(ScopedContext {
            core: self,
            attempt: attempt.clone(),
        })
    }

    /// Backward-compatible single default output. Structured calls without a
    /// declaration conservatively use the full accessible context.
    pub fn complete(
        &self,
        attempt: &AttemptId,
        artifact: ArtifactId,
        value: Vec<u8>,
    ) -> Result<ComputationRecord, Error> {
        let mut records = self.complete_outputs(
            attempt,
            vec![OutputSubmission {
                output: OutputId::default(),
                artifact,
                value,
                declaration: None,
            }],
        )?;
        Ok(records.remove(0))
    }

    /// Validate the entire invocation snapshot and atomically publish all outputs.
    /// Each declared reference is bound to that snapshot, never to a new version.
    pub fn complete_outputs(
        &self,
        attempt: &AttemptId,
        outputs: Vec<OutputSubmission>,
    ) -> Result<Vec<ComputationRecord>, Error> {
        self.mutate(|s| s.publish_outputs(attempt, outputs, None))
    }

    pub fn record(&self, artifact: &ArtifactId) -> Result<ComputationRecord, Error> {
        self.lock()?
            .records
            .get(artifact)
            .map(|r| r.as_ref().clone())
            .ok_or_else(|| Error::UnknownArtifact(artifact.clone()))
    }
    /// Current freshness or supersession, independently of planning policy.
    pub fn artifact_status(&self, artifact: &ArtifactId) -> Result<ArtifactStatus, Error> {
        let state = self.lock()?;
        let record = state
            .records
            .get(artifact)
            .ok_or_else(|| Error::UnknownArtifact(artifact.clone()))?;
        let slot = slot_of(&record.artifact);
        let current = state.latest.get(&slot).ok_or(Error::EngineInvariant)?;
        if current != artifact {
            return Ok(ArtifactStatus::Superseded {
                current: current.clone(),
            });
        }
        let valid = state.output_is_valid(&slot)?;
        Ok(ArtifactStatus::Current(if valid {
            ContextValidity::Valid
        } else {
            ContextValidity::Stale
        }))
    }

    /// A conservative planning snapshot. No disposition authorizes or executes work.
    pub fn plan(&self) -> Result<Plan, Error> {
        self.plan_with_policy(PlanPolicy::default())
    }

    pub fn plan_with_policy(&self, policy: PlanPolicy) -> Result<Plan, Error> {
        self.plan_with_budget(policy, ExplanationBudget::default())
    }
    /// Complete detailed planning, or a typed error before causal path allocation.
    pub fn plan_with_budget(
        &self,
        policy: PlanPolicy,
        budget: ExplanationBudget,
    ) -> Result<Plan, Error> {
        self.lock()?.plan_budget(policy, budget)
    }
    /// Same dispositions and independent validity checks as detailed planning,
    /// without eagerly materialising causal paths. This is not execution permission.
    pub fn plan_actions(&self) -> Result<ActionPlan, Error> {
        self.plan_actions_with_policy(PlanPolicy::default())
    }
    pub fn plan_actions_with_policy(&self, policy: PlanPolicy) -> Result<ActionPlan, Error> {
        Ok(self.lock()?.action_plan(policy)?.0)
    }
    /// Inspect one CURRENT artifact with complete causal paths and current policy.
    /// Superseded artifacts return StaleDependency; immutable history remains in record().
    pub fn explain_artifact(&self, artifact: &ArtifactId) -> Result<PlanStep, Error> {
        self.explain_artifact_with_policy(artifact, PlanPolicy::default())
    }
    pub fn explain_artifact_with_policy(
        &self,
        artifact: &ArtifactId,
        policy: PlanPolicy,
    ) -> Result<PlanStep, Error> {
        self.explain_artifact_with_budget(artifact, policy, ExplanationBudget::default())
    }
    /// Budget only the requested current output; unrelated explanations do not consume it.
    pub fn explain_artifact_with_budget(
        &self,
        artifact: &ArtifactId,
        policy: PlanPolicy,
        budget: ExplanationBudget,
    ) -> Result<PlanStep, Error> {
        self.lock()?
            .explain_artifact_budget(artifact, policy, budget)
    }
}

impl<E: DependencyEngine> State<E> {
    pub(crate) fn begin_invocation(
        &mut self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
        strategy: DependencyStrategy,
        execution: ExecutionKind,
    ) -> Result<Invocation, Error> {
        if attempt.as_str().is_empty()
            || computation.as_str().is_empty()
            || resources.iter().any(|x| x.as_str().is_empty())
            || artifacts.iter().any(|x| x.as_str().is_empty())
        {
            return Err(Error::EmptyIdentifier);
        }
        let resource_set: BTreeSet<_> = resources.iter().cloned().collect();
        let artifact_set: BTreeSet<_> = artifacts.iter().cloned().collect();
        if resource_set.len() != resources.len() || artifact_set.len() != artifacts.len() {
            return Err(Error::DuplicateDependency);
        }
        self.lifecycle.text(computation.as_str())?;
        self.lifecycle.check(
            "computations",
            self.computation_generations.len(),
            usize::from(!self.computation_generations.contains_key(&computation)),
            self.lifecycle.config.max_computations,
        )?;
        self.lifecycle.check(
            "dependencies",
            0,
            resources.len() + artifacts.len(),
            self.lifecycle.config.max_dependencies,
        )?;
        self.lifecycle.check(
            "attempts",
            self.attempts.len(),
            1,
            self.lifecycle.config.max_attempts,
        )?;
        self.lifecycle.check_ids(
            self.admission.authority,
            IdentityKind::Attempt,
            &[attempt.as_str()],
        )?;
        self.lifecycle
            .clock
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        let state = self;
        if state.attempts.contains_key(&attempt) {
            return Err(Error::DuplicateAttempt(attempt));
        }
        let mut dependencies = Vec::with_capacity(resources.len() + artifacts.len());
        for id in resource_set {
            dependencies.push(Dependency::Resource(
                state
                    .resources
                    .get(&id)
                    .cloned()
                    .ok_or(Error::UnknownResource(id))?,
            ));
        }
        for id in artifact_set {
            let record = state
                .records
                .get(&id)
                .ok_or_else(|| Error::UnknownArtifact(id.clone()))?;
            let slot = slot_of(&record.artifact);
            if slot.0 == computation {
                return Err(Error::Cycle);
            }
            dependencies.push(Dependency::Artifact(id));
        }
        state.validate_snapshot(&dependencies)?;
        // Keep execution semantics stable for an identity after its first
        // successful registration; a new identity is needed for changed semantics.
        if let Some((_, existing)) = state.latest.iter().find(|(slot, _)| slot.0 == computation) {
            let expected = state.records[existing].invocation.execution;
            if expected != execution {
                return Err(Error::ExecutionClassificationMismatch {
                    expected,
                    actual: execution,
                });
            }
        }
        let computation_generation = state
            .computation_generations
            .get(&computation)
            .copied()
            .unwrap_or(0);
        let invocation = Invocation {
            execution,
            strategy,
            attempt: attempt.clone(),
            computation,
            dependencies,
        };
        #[cfg(feature = "dependency-equivalence")]
        let captured = if state.equivalence.is_some() {
            Some(state.capture_equivalence(&invocation.dependencies)?)
        } else {
            None
        };
        state.lifecycle.consume(
            state.admission.authority,
            IdentityKind::Attempt,
            attempt.as_str(),
        );
        state.lifecycle.clock += 1;
        state
            .lifecycle
            .attempt_order
            .insert(attempt.clone(), state.lifecycle.clock);
        #[cfg(feature = "dependency-equivalence")]
        if let Some(captured) = captured {
            state
                .equivalence
                .as_mut()
                .unwrap()
                .pending
                .insert(attempt.clone(), captured);
        }
        state.attempts.insert(
            attempt,
            Attempt::Pending(Pending {
                invocation: invocation.clone(),
                computation_generation,
                observed: BTreeSet::new(),
                required: None,
            }),
        );
        Ok(invocation)
    }
}

impl<E: DependencyEngine> State<E> {
    pub(crate) fn publish_outputs(
        &mut self,
        attempt: &AttemptId,
        outputs: Vec<OutputSubmission>,
        verified: Option<ExecutionEvidenceProvenance>,
    ) -> Result<Vec<ComputationRecord>, Error> {
        if attempt.as_str().is_empty() {
            return Err(Error::EmptyIdentifier);
        }
        if outputs.is_empty() {
            return Err(Error::NoOutputs);
        }
        self.lifecycle.check(
            "outputs_per_registration",
            0,
            outputs.len(),
            self.lifecycle.config.max_outputs_per_registration,
        )?;
        self.lifecycle.check(
            "records",
            self.records.len(),
            outputs.len(),
            self.lifecycle.config.max_records,
        )?;
        self.lifecycle
            .clock
            .checked_add(outputs.len() as u64)
            .ok_or(Error::GenerationExhausted)?;
        for out in &outputs {
            self.lifecycle.text(out.output.as_str())?;
            self.lifecycle.value(out.value.len())?;
        }
        let mut output_ids = BTreeSet::new();
        let mut artifact_ids = BTreeSet::new();
        for out in &outputs {
            if out.output.as_str().is_empty() || out.artifact.as_str().is_empty() {
                return Err(Error::EmptyIdentifier);
            }
            if !output_ids.insert(out.output.clone()) {
                return Err(Error::DuplicateOutput(out.output.clone()));
            }
            if !artifact_ids.insert(out.artifact.clone()) {
                return Err(Error::DuplicateArtifact(out.artifact.clone()));
            }
        }
        let state = self;
        let pending = state.pending(attempt)?.clone();
        match (&pending.required, &verified) {
            (Some(_), None) => return Err(Error::Admission(AdmissionFailure::EvidenceRequired)),
            (None, Some(_)) => return Err(Error::Admission(AdmissionFailure::InvalidEvidence)),
            _ => (),
        }
        let computation = pending.invocation.computation.clone();
        if state
            .computation_generations
            .get(&computation)
            .copied()
            .unwrap_or(0)
            != pending.computation_generation
        {
            return Err(Error::SupersededAttempt);
        }
        state.lifecycle.check(
            "computations",
            state.computation_generations.len(),
            usize::from(!state.computation_generations.contains_key(&computation)),
            state.lifecycle.config.max_computations,
        )?;
        let next_computation_generation = pending
            .computation_generation
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        for out in &outputs {
            if state.records.contains_key(&out.artifact) {
                return Err(Error::DuplicateArtifact(out.artifact.clone()));
            }
        }
        state.lifecycle.check_ids(
            state.admission.authority,
            IdentityKind::Artifact,
            &outputs
                .iter()
                .map(|o| o.artifact.as_str())
                .collect::<Vec<_>>(),
        )?;
        #[cfg(feature = "dependency-equivalence")]
        state.validate_captured_equivalence(attempt)?;
        // Validate *all* accessible inputs, including ones a trusted developer
        // later narrows for an individual output.
        state.validate_snapshot(&pending.invocation.dependencies)?;

        let accessible: BTreeSet<_> = pending
            .invocation
            .dependencies
            .iter()
            .map(dep_ref)
            .collect();
        let mut prepared = Vec::with_capacity(outputs.len());
        let mut replacements: BTreeMap<Slot, Vec<Slot>> = BTreeMap::new();
        let mut new_key_count = 0u64;
        for out in outputs {
            let slot = (computation.clone(), out.output.clone());
            let generation = state
                .slot_generations
                .get(&slot)
                .copied()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or(Error::GenerationExhausted)?;
            if !state.engine_keys.contains_key(&slot) {
                new_key_count = new_key_count
                    .checked_add(1)
                    .ok_or(Error::GenerationExhausted)?;
            }
            let (assurance, effective) = if let Some(evidence) = &verified {
                let refs: BTreeSet<_> = evidence
                    .mandatory
                    .iter()
                    .cloned()
                    .chain(evidence.accesses.iter().map(|a| a.dependency.clone()))
                    .collect();
                if !refs.is_subset(&accessible) || out.declaration.is_some() {
                    return Err(Error::Admission(AdmissionFailure::InvalidEvidence));
                }
                (
                    DependencyAssurance::ScopedRuntimeEnforced,
                    pending
                        .invocation
                        .dependencies
                        .iter()
                        .filter(|d| refs.contains(&dep_ref(d)))
                        .cloned()
                        .collect(),
                )
            } else {
                select_dependencies(&pending, &accessible, &out.declaration)?
            };
            let mut edges = Vec::new();
            for dep in &effective {
                if let Dependency::Artifact(id) = dep {
                    edges.push(slot_of(
                        &state
                            .records
                            .get(id)
                            .ok_or(Error::EngineInvariant)?
                            .artifact,
                    ));
                }
            }
            replacements.insert(slot.clone(), edges);
            prepared.push((slot, generation, out, assurance, effective));
        }
        state.lifecycle.check(
            "outputs",
            state.latest.len(),
            new_key_count as usize,
            state.lifecycle.config.max_outputs,
        )?;
        state
            .next_engine_id
            .checked_add(new_key_count)
            .ok_or(Error::GenerationExhausted)?;
        let structural = {
            #[cfg(all(test, feature = "native-bench-instrumentation"))]
            let _stage = crate::native_bench::stage("structural_preflight");
            state.structure.prepare(&replacements)
        };
        #[cfg(test)]
        {
            #[cfg(feature = "native-bench-instrumentation")]
            let _stage = crate::native_bench::stage("test_cycle_oracle");
            assert_eq!(
                structural.is_none(),
                state.prospective_has_cycle(&replacements)?
            );
        }
        let structural = structural.ok_or(Error::Cycle)?;
        // A batch must not invalidate an artifact it captured through another
        // output it replaces in that same batch, even without a cycle.
        for dep in &pending.invocation.dependencies {
            if let Dependency::Artifact(id) = dep {
                let producer = slot_of(
                    &state
                        .records
                        .get(id)
                        .ok_or(Error::EngineInvariant)?
                        .artifact,
                );
                for target in replacements.keys() {
                    if state.depends_on(&producer, target, &mut BTreeSet::new())? {
                        return Err(Error::StaleDependency);
                    }
                }
            }
        }

        #[cfg(feature = "dependency-equivalence")]
        let mut equivalent = BTreeMap::new();
        #[cfg(feature = "dependency-equivalence")]
        if state.equivalence.is_some() {
            for (_, generation, out, _, effective) in &prepared {
                equivalent.insert(
                    out.artifact.clone(),
                    state.prepare_equivalent_output(attempt, out, *generation, effective)?,
                );
            }
        }
        #[cfg(test)]
        if state.fail_before_publish {
            return Err(Error::Admission(AdmissionFailure::PublicationRejected));
        }
        let mut result = Vec::with_capacity(prepared.len());
        for (slot, generation, out, assurance, effective) in prepared {
            let mut inputs = Vec::new();
            for dep in &effective {
                match dep {
                    Dependency::Resource(obs) => {
                        inputs.push(Input::Resource(obs.resource.clone(), obs.generation))
                    }
                    Dependency::Artifact(id) => {
                        let producer = slot_of(&state.records[id].artifact);
                        inputs.push(Input::Computation(
                            state.engine_keys[&producer].clone(),
                            state.engine_epoch(&producer),
                        ));
                    }
                }
            }
            let engine_key = match state.engine_keys.get(&slot) {
                Some(key) => key.clone(),
                None => {
                    state.next_engine_id += 1;
                    let key = ComputationId::from(format!("\0co2-output:{}", state.next_engine_id));
                    state.engine_keys.insert(slot.clone(), key.clone());
                    key
                }
            };
            let record = ComputationRecord {
                provenance: DependencyProvenance {
                    strategy: pending.invocation.strategy,
                    assurance,
                    declaration: out.declaration,
                    observed: pending.observed.iter().cloned().collect(),
                    effective,
                    evidence: verified.clone(),
                },
                invocation: pending.invocation.clone(),
                artifact: Artifact {
                    output: out.output,
                    id: out.artifact.clone(),
                    computation: computation.clone(),
                    attempt: attempt.clone(),
                    value: out.value,
                },
            };
            #[cfg(feature = "dependency-equivalence")]
            let publication = equivalent.remove(&out.artifact);
            #[cfg(feature = "dependency-equivalence")]
            let engine_generation = publication
                .as_ref()
                .map_or(generation, |p| p.coordinates.continuity_epoch);
            #[cfg(not(feature = "dependency-equivalence"))]
            let engine_generation = generation;
            state
                .engine
                .replace(&engine_key, engine_generation, &inputs);
            #[cfg(feature = "dependency-equivalence")]
            if let Some(publication) = publication {
                let eq = state.equivalence.as_mut().unwrap();
                eq.heads.insert(slot.clone(), publication.coordinates);
                eq.records.insert(out.artifact.clone(), publication);
            }
            state.slot_generations.insert(slot.clone(), generation);
            state.latest.insert(slot, out.artifact.clone());
            state.lifecycle.consume(
                state.admission.authority,
                IdentityKind::Artifact,
                out.artifact.as_str(),
            );
            state.lifecycle.clock += 1;
            state
                .lifecycle
                .record_order
                .insert(out.artifact.clone(), state.lifecycle.clock);
            state
                .lifecycle
                .record_generations
                .insert(out.artifact.clone(), generation);
            state
                .records
                .insert(out.artifact, std::sync::Arc::new(record.clone()));
            result.push(record);
        }
        state
            .computation_generations
            .insert(computation, next_computation_generation);
        #[cfg(feature = "dependency-equivalence")]
        if let Some(eq) = state.equivalence.as_mut() {
            eq.pending.remove(attempt);
        }
        state.attempts.insert(attempt.clone(), Attempt::Completed);
        state.structure.install(structural);
        Ok(result)
    }
}

pub(crate) fn select_dependencies(
    pending: &Pending,
    accessible: &BTreeSet<DependencyRef>,
    declaration: &Option<Declaration>,
) -> Result<(DependencyAssurance, Vec<Dependency>), Error> {
    let full = || pending.invocation.dependencies.clone();
    let Some(decl) = declaration else {
        return Ok((
            match pending.invocation.strategy {
                DependencyStrategy::InvocationLevel => DependencyAssurance::InvocationLevel,
                DependencyStrategy::ExplicitStructured => {
                    DependencyAssurance::MissingDeclarationFallback
                }
                DependencyStrategy::RuntimeEnforced => DependencyAssurance::RuntimeObservedFallback,
            },
            full(),
        ));
    };
    if pending.invocation.strategy != DependencyStrategy::ExplicitStructured {
        return Err(Error::UnexpectedDeclaration);
    }
    let mut declared = BTreeSet::new();
    for dep in &decl.dependencies {
        let empty = match dep {
            DependencyRef::Resource(id) => id.as_str().is_empty(),
            DependencyRef::Artifact(id) => id.as_str().is_empty(),
        };
        if empty {
            return Err(Error::EmptyIdentifier);
        }
        if !declared.insert(dep.clone()) {
            return Err(Error::DuplicateDependency);
        }
        if !accessible.contains(dep) {
            return Err(Error::DependencyNotAccessible(dep.clone()));
        }
    }
    if decl.source == DeclarationSource::Llm {
        return Ok((DependencyAssurance::LlmFallback, full()));
    }
    if !pending.observed.is_subset(&declared) {
        return Ok((DependencyAssurance::ObservedOmissionFallback, full()));
    }
    let effective = pending
        .invocation
        .dependencies
        .iter()
        .filter(|dep| declared.contains(&dep_ref(dep)))
        .cloned()
        .collect();
    Ok((DependencyAssurance::DeveloperDeclared, effective))
}

impl<E: DependencyEngine> State<E> {
    pub(crate) fn pending(&self, id: &AttemptId) -> Result<&Pending, Error> {
        match self.attempts.get(id) {
            Some(Attempt::Pending(p)) => Ok(p),
            Some(Attempt::Failed) => Err(Error::Admission(AdmissionFailure::AttemptFailed)),
            Some(Attempt::Completed) => Err(Error::DuplicateAttempt(id.clone())),
            Some(Attempt::Abandoned) => Err(Error::AbandonedAttempt),
            None => Err(Error::UnknownAttempt(id.clone())),
        }
    }
    pub(crate) fn pending_mut(&mut self, id: &AttemptId) -> Result<&mut Pending, Error> {
        match self.attempts.get_mut(id) {
            Some(Attempt::Pending(p)) => Ok(p),
            Some(Attempt::Failed) => Err(Error::Admission(AdmissionFailure::AttemptFailed)),
            Some(Attempt::Completed) => Err(Error::DuplicateAttempt(id.clone())),
            Some(Attempt::Abandoned) => Err(Error::AbandonedAttempt),
            None => Err(Error::UnknownAttempt(id.clone())),
        }
    }
    /// One transient native validation view per complete snapshot, under the
    /// existing authority lock. No cross-operation cache or new validity rules.
    fn validate_snapshot(&self, dependencies: &[Dependency]) -> Result<(), Error> {
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        let _stage = crate::native_bench::stage("snapshot_validation");
        #[cfg(feature = "dependency-equivalence")]
        if self.equivalence.is_some()
            && dependencies
                .iter()
                .any(|d| matches!(d, Dependency::Artifact(_)))
        {
            let roots = dependencies
                .iter()
                .filter_map(|d| {
                    if let Dependency::Artifact(id) = d {
                        Some(id)
                    } else {
                        None
                    }
                })
                .map(|id| {
                    self.records
                        .get(id)
                        .map(|r| slot_of(&r.artifact))
                        .ok_or(Error::EngineInvariant)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let (_, validity) =
                self.checked_plan_scope(PlanPolicy::default(), Some(&roots), false)?;
            for dep in dependencies {
                let valid = match dep {
                    Dependency::Resource(o) => self.resources.get(&o.resource) == Some(o),
                    Dependency::Artifact(id) => {
                        let slot =
                            slot_of(&self.records.get(id).ok_or(Error::EngineInvariant)?.artifact);
                        self.latest.get(&slot) == Some(id)
                            && *validity.get(&slot).ok_or(Error::EngineInvariant)?
                    }
                };
                if !valid {
                    return Err(Error::StaleDependency);
                }
            }
            return Ok(());
        }
        for dep in dependencies {
            self.validate_dependency(dep)?;
        }
        Ok(())
    }
    pub(crate) fn validate_dependency(&self, dep: &Dependency) -> Result<(), Error> {
        match dep {
            Dependency::Resource(obs) if self.resources.get(&obs.resource) == Some(obs) => Ok(()),
            Dependency::Resource(_) => Err(Error::StaleDependency),
            Dependency::Artifact(id) => {
                let slot = slot_of(&self.records.get(id).ok_or(Error::EngineInvariant)?.artifact);
                if self.latest.get(&slot) == Some(id) && self.output_is_valid(&slot)? {
                    Ok(())
                } else {
                    Err(Error::StaleDependency)
                }
            }
        }
    }
    fn dependencies_of(&self, slot: &Slot) -> Result<Vec<Slot>, Error> {
        let Some(id) = self.latest.get(slot) else {
            return Ok(Vec::new());
        };
        let record = self.records.get(id).ok_or(Error::EngineInvariant)?;
        self.effective_dependencies(&record.artifact.id)?
            .iter()
            .filter_map(|dep| match dep {
                Dependency::Artifact(id) => Some(id),
                _ => None,
            })
            .map(|id| {
                self.records
                    .get(id)
                    .map(|r| slot_of(&r.artifact))
                    .ok_or(Error::EngineInvariant)
            })
            .collect()
    }
    fn depends_on(
        &self,
        start: &Slot,
        target: &Slot,
        _seen: &mut BTreeSet<Slot>,
    ) -> Result<bool, Error> {
        let reachable = self.structure.reaches(start, target);
        #[cfg(test)]
        assert_eq!(
            reachable,
            self.reference_depends_on(start, target, &mut BTreeSet::new())?
        );
        Ok(reachable)
    }
    #[cfg(test)]
    fn reference_depends_on(
        &self,
        start: &Slot,
        target: &Slot,
        seen: &mut BTreeSet<Slot>,
    ) -> Result<bool, Error> {
        if start == target {
            return Ok(true);
        }
        if !seen.insert(start.clone()) {
            return Ok(false);
        }
        for next in self.dependencies_of(start)? {
            if self.reference_depends_on(&next, target, seen)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    #[cfg(test)]
    fn prospective_has_cycle(
        &self,
        replacements: &BTreeMap<Slot, Vec<Slot>>,
    ) -> Result<bool, Error> {
        let mut graph = BTreeMap::new();
        for slot in self.latest.keys().chain(replacements.keys()) {
            graph.insert(
                slot.clone(),
                match replacements.get(slot) {
                    Some(edges) => edges.clone(),
                    None => self.dependencies_of(slot)?,
                },
            );
        }
        Ok(crate::graph::reference_has_cycle(&graph))
    }

    #[cfg(test)]
    fn causes(
        &self,
        slot: &Slot,
        path: &mut Vec<ComputationId>,
        artifact_path: &mut Vec<ArtifactId>,
        output: &mut Vec<InvalidationCause>,
    ) -> Result<(), Error> {
        path.push(slot.0.clone());
        let artifact = self.latest.get(slot).ok_or(Error::EngineInvariant)?;
        artifact_path.push(artifact.clone());
        let record = self.records.get(artifact).ok_or(Error::EngineInvariant)?;
        for dep in self.effective_dependencies(&record.artifact.id)? {
            match dep {
                Dependency::Resource(observed) => {
                    let current = self
                        .resources
                        .get(&observed.resource)
                        .ok_or(Error::EngineInvariant)?;
                    if current != observed {
                        output.push(InvalidationCause {
                            path: path.clone(),
                            artifact_path: artifact_path.clone(),
                            reason: InvalidationReason::ResourceChanged {
                                observed: observed.clone(),
                                current: current.clone(),
                            },
                        });
                    }
                }
                Dependency::Artifact(artifact) => {
                    let producer = slot_of(
                        &self
                            .records
                            .get(artifact)
                            .ok_or(Error::EngineInvariant)?
                            .artifact,
                    );
                    let current = self.latest.get(&producer).ok_or(Error::EngineInvariant)?;
                    if current != artifact {
                        let mut stale_path = artifact_path.clone();
                        stale_path.push(artifact.clone());
                        output.push(InvalidationCause {
                            path: path.clone(),
                            artifact_path: stale_path,
                            reason: InvalidationReason::ArtifactSuperseded {
                                artifact: artifact.clone(),
                                current: current.clone(),
                            },
                        });
                    } else if let Some(reason) = self.binding_reason(
                        self.latest.get(slot).ok_or(Error::EngineInvariant)?,
                        artifact,
                    )? {
                        let mut stale_path = artifact_path.clone();
                        stale_path.push(artifact.clone());
                        output.push(InvalidationCause {
                            path: path.clone(),
                            artifact_path: stale_path,
                            reason,
                        });
                    } else {
                        self.causes(&producer, path, artifact_path, output)?;
                    }
                }
            }
        }
        path.pop();
        artifact_path.pop();
        Ok(())
    }
    #[cfg(test)]
    fn visit(
        &self,
        slot: &Slot,
        seen: &mut BTreeSet<Slot>,
        visiting: &mut BTreeSet<Slot>,
        order: &mut Vec<Slot>,
    ) -> Result<(), Error> {
        if seen.contains(slot) {
            return Ok(());
        }
        if !visiting.insert(slot.clone()) {
            return Err(Error::EngineInvariant);
        }
        for next in self.dependencies_of(slot)? {
            self.visit(&next, seen, visiting, order)?;
        }
        visiting.remove(slot);
        seen.insert(slot.clone());
        order.push(slot.clone());
        Ok(())
    }
    #[cfg(test)]
    fn reference_plan(&self, policy: PlanPolicy) -> Result<Plan, Error> {
        let mut order = Vec::new();
        let mut seen = BTreeSet::new();
        for slot in self.latest.keys() {
            self.visit(slot, &mut seen, &mut BTreeSet::new(), &mut order)?;
        }
        let mut steps = Vec::with_capacity(order.len());
        let mut dispositions = BTreeMap::new();
        for slot in order {
            let mut causes = Vec::new();
            self.causes(&slot, &mut Vec::new(), &mut Vec::new(), &mut causes)?;
            let valid = self.engine.is_valid(&self.engine_keys[&slot]);
            if valid != causes.is_empty() {
                return Err(Error::EngineInvariant);
            }
            let artifact = self.latest[&slot].clone();
            let record = self.records.get(&artifact).ok_or(Error::EngineInvariant)?;
            let execution = record.invocation.execution;
            let validity = if valid {
                ContextValidity::Valid
            } else {
                ContextValidity::Stale
            };
            let mut reasons = vec![if valid {
                PlanReason::ContextValid
            } else {
                PlanReason::ContextStale
            }];
            let mut action = match (execution, validity) {
                (ExecutionKind::Unknown, _) => {
                    reasons.push(PlanReason::UnknownExecutionSemantics);
                    PlanAction::Block
                }
                (_, ContextValidity::Valid) => PlanAction::Reuse,
                (ExecutionKind::Deterministic, ContextValidity::Stale) => {
                    reasons.push(PlanReason::DeterministicRecomputation);
                    PlanAction::Recompute
                }
                (ExecutionKind::ReadOnlyObservation, ContextValidity::Stale) => {
                    reasons.push(PlanReason::ObservationRefresh);
                    PlanAction::Refresh
                }
                (ExecutionKind::ProbabilisticReasoning, ContextValidity::Stale)
                    if policy.allow_probabilistic_recomputation =>
                {
                    reasons.push(PlanReason::ProbabilisticRecomputationPermitted);
                    PlanAction::Recompute
                }
                (ExecutionKind::ProbabilisticReasoning, ContextValidity::Stale) => {
                    reasons.push(PlanReason::ProbabilisticRecomputationNotPermitted);
                    PlanAction::Block
                }
                (ExecutionKind::SideEffectingOperation, ContextValidity::Stale) => {
                    reasons.push(PlanReason::SideEffectReplayBlocked);
                    PlanAction::Block
                }
                (ExecutionKind::IrreversibleOperation, ContextValidity::Stale) => {
                    reasons.push(PlanReason::IrreversibleEscalationRequired);
                    PlanAction::Escalate
                }
                (ExecutionKind::HumanDecision, ContextValidity::Stale) => {
                    reasons.push(PlanReason::HumanRevalidationRequired);
                    PlanAction::Revalidate
                }
            };
            for prerequisite in self.dependencies_of(&slot)? {
                let upstream = *dispositions
                    .get(&prerequisite)
                    .ok_or(Error::EngineInvariant)?;
                if matches!(
                    upstream,
                    PlanAction::Block | PlanAction::Escalate | PlanAction::Revalidate
                ) {
                    reasons.push(PlanReason::PrerequisiteNotReady {
                        computation: prerequisite.0.clone(),
                        output: prerequisite.1.clone(),
                        artifact: self.latest[&prerequisite].clone(),
                        action: upstream,
                    });
                    // Escalation remains visible for a stale irreversible operation,
                    // even when its prerequisites are themselves held.
                    if action != PlanAction::Escalate {
                        action = PlanAction::Block;
                    }
                }
            }
            dispositions.insert(slot.clone(), action);
            steps.push(PlanStep {
                computation: slot.0,
                output: slot.1,
                execution,
                validity,
                reasons,
                assurance: record.provenance.assurance,
                artifact,
                action,
                causes,
            });
        }
        Ok(Plan { steps })
    }
    /// One shared action/policy implementation. This transient provenance walk
    /// is independent of Salsa and is cross-checked for EVERY current output.
    pub(crate) fn action_plan(
        &self,
        policy: PlanPolicy,
    ) -> Result<(ActionPlan, BTreeMap<Slot, bool>), Error> {
        self.checked_plan_scope(policy, None, true)
    }
    /// The SAME independent checker serves full plans and operation-local input
    /// closures. No validity result survives the lock/operation that produced it.
    pub(crate) fn checked_plan_scope(
        &self,
        policy: PlanPolicy,
        roots: Option<&[Slot]>,
        include_actions: bool,
    ) -> Result<(ActionPlan, BTreeMap<Slot, bool>), Error> {
        #[cfg(all(test, feature = "native-bench-instrumentation"))]
        let _stage = crate::native_bench::stage("action_plan");
        let (graph, order) = (|| {
            #[cfg(all(test, feature = "native-bench-instrumentation"))]
            let _stage = crate::native_bench::stage("plan_topology");
            let mut graph = BTreeMap::new();
            let mut pending = roots.map_or_else(
                || self.latest.keys().cloned().collect::<Vec<_>>(),
                <[Slot]>::to_vec,
            );
            while let Some(slot) = pending.pop() {
                if graph.contains_key(&slot) {
                    continue;
                }
                if !self.latest.contains_key(&slot) {
                    return Err(Error::EngineInvariant);
                }
                let dependencies = self.dependencies_of(&slot)?;
                // Traverse actual effective provenance, NOT the structural index:
                // the native checker remains independent of the Salsa projection.
                if roots.is_some() {
                    pending.extend(dependencies.iter().cloned());
                }
                graph.insert(slot, dependencies);
            }
            let order = crate::graph::topological_order(&graph).ok_or(Error::EngineInvariant)?;
            Ok::<_, Error>((graph, order))
        })()?;

        let mut validity_by_slot = BTreeMap::<Slot, bool>::new();
        let mut dispositions = BTreeMap::new();
        let mut steps = Vec::with_capacity(if include_actions { order.len() } else { 0 });
        for slot in order {
            let artifact = self
                .latest
                .get(&slot)
                .ok_or(Error::EngineInvariant)?
                .clone();
            let record = self.records.get(&artifact).ok_or(Error::EngineInvariant)?;
            #[cfg(all(test, feature = "native-bench-instrumentation"))]
            let native_stage = crate::native_bench::stage("native_node");
            let mut independent = true;
            for dep in self.effective_dependencies(&record.artifact.id)? {
                independent &= match dep {
                    Dependency::Resource(observed) => {
                        self.resources
                            .get(&observed.resource)
                            .ok_or(Error::EngineInvariant)?
                            == observed
                    }
                    Dependency::Artifact(id) => {
                        let producer =
                            slot_of(&self.records.get(id).ok_or(Error::EngineInvariant)?.artifact);
                        let current = self.latest.get(&producer).ok_or(Error::EngineInvariant)?;
                        current == id
                            && self.binding_is_current(&artifact, id)?
                            && *validity_by_slot
                                .get(&producer)
                                .ok_or(Error::EngineInvariant)?
                    }
                };
            }
            #[cfg(all(test, feature = "native-bench-instrumentation"))]
            drop(native_stage);
            let valid = self.engine.is_valid(&self.engine_keys[&slot]);
            if valid != independent {
                return Err(Error::EngineInvariant);
            }
            validity_by_slot.insert(slot.clone(), independent);
            if !include_actions {
                continue;
            }
            let execution = record.invocation.execution;
            let validity = if valid {
                ContextValidity::Valid
            } else {
                ContextValidity::Stale
            };
            let mut reasons = vec![if valid {
                PlanReason::ContextValid
            } else {
                PlanReason::ContextStale
            }];
            let mut action = match (execution, validity) {
                (ExecutionKind::Unknown, _) => {
                    reasons.push(PlanReason::UnknownExecutionSemantics);
                    PlanAction::Block
                }
                (_, ContextValidity::Valid) => PlanAction::Reuse,
                (ExecutionKind::Deterministic, ContextValidity::Stale) => {
                    reasons.push(PlanReason::DeterministicRecomputation);
                    PlanAction::Recompute
                }
                (ExecutionKind::ReadOnlyObservation, ContextValidity::Stale) => {
                    reasons.push(PlanReason::ObservationRefresh);
                    PlanAction::Refresh
                }
                (ExecutionKind::ProbabilisticReasoning, ContextValidity::Stale)
                    if policy.allow_probabilistic_recomputation =>
                {
                    reasons.push(PlanReason::ProbabilisticRecomputationPermitted);
                    PlanAction::Recompute
                }
                (ExecutionKind::ProbabilisticReasoning, ContextValidity::Stale) => {
                    reasons.push(PlanReason::ProbabilisticRecomputationNotPermitted);
                    PlanAction::Block
                }
                (ExecutionKind::SideEffectingOperation, ContextValidity::Stale) => {
                    reasons.push(PlanReason::SideEffectReplayBlocked);
                    PlanAction::Block
                }
                (ExecutionKind::IrreversibleOperation, ContextValidity::Stale) => {
                    reasons.push(PlanReason::IrreversibleEscalationRequired);
                    PlanAction::Escalate
                }
                (ExecutionKind::HumanDecision, ContextValidity::Stale) => {
                    reasons.push(PlanReason::HumanRevalidationRequired);
                    PlanAction::Revalidate
                }
            };
            for prerequisite in graph.get(&slot).ok_or(Error::EngineInvariant)? {
                let upstream = *dispositions
                    .get(prerequisite)
                    .ok_or(Error::EngineInvariant)?;
                if matches!(
                    upstream,
                    PlanAction::Block | PlanAction::Escalate | PlanAction::Revalidate
                ) {
                    reasons.push(PlanReason::PrerequisiteNotReady {
                        computation: prerequisite.0.clone(),
                        output: prerequisite.1.clone(),
                        artifact: self.latest[prerequisite].clone(),
                        action: upstream,
                    });
                    // Escalation remains visible for a stale irreversible operation,
                    // even when its prerequisites are themselves held.
                    if action != PlanAction::Escalate {
                        action = PlanAction::Block;
                    }
                }
            }

            dispositions.insert(slot.clone(), action);
            steps.push(ActionPlanStep {
                computation: slot.0,
                output: slot.1,
                execution,
                validity,
                reasons,
                assurance: record.provenance.assurance,
                artifact,
                action,
            });
        }
        Ok((ActionPlan { steps }, validity_by_slot))
    }
    fn plan_budget(&self, policy: PlanPolicy, budget: ExplanationBudget) -> Result<Plan, Error> {
        let (actions, validity) = self.action_plan(policy)?;
        self.check_explanation_budget(&actions, &validity, budget, None)?;
        let mut steps = Vec::with_capacity(actions.steps.len());
        for step in actions.steps {
            let slot = (step.computation.clone(), step.output.clone());
            let causes = if validity[&slot] {
                Vec::new()
            } else {
                self.expand_causes(&slot, &validity)?
            };
            steps.push(step.detailed(causes));
        }
        let plan = Plan { steps };
        #[cfg(test)]
        assert_eq!(
            plan,
            self.reference_plan(policy)?,
            "detailed plan differs from frozen oracle"
        );
        Ok(plan)
    }
    fn explain_artifact_budget(
        &self,
        artifact: &ArtifactId,
        policy: PlanPolicy,
        budget: ExplanationBudget,
    ) -> Result<PlanStep, Error> {
        let record = self
            .records
            .get(artifact)
            .ok_or_else(|| Error::UnknownArtifact(artifact.clone()))?;
        let slot = slot_of(&record.artifact);
        if self.latest.get(&slot) != Some(artifact) {
            return Err(Error::StaleDependency);
        }
        let (actions, validity) = self.action_plan(policy)?;
        self.check_explanation_budget(&actions, &validity, budget, Some(artifact))?;
        let step = actions
            .steps
            .into_iter()
            .find(|s| &s.artifact == artifact)
            .ok_or(Error::EngineInvariant)?;
        let causes = if validity[&slot] {
            Vec::new()
        } else {
            self.expand_causes(&slot, &validity)?
        };
        Ok(step.detailed(causes))
    }
    /// Saturated DAG dynamic programming counts complete output without enumerating
    /// paths. It cannot overflow on exponentially many routes. No causes are cloned
    /// until the aggregate (or selected output) fits the requested budget.
    fn check_explanation_budget(
        &self,
        actions: &ActionPlan,
        validity: &BTreeMap<Slot, bool>,
        budget: ExplanationBudget,
        selected: Option<&ArtifactId>,
    ) -> Result<(), Error> {
        #[derive(Clone, Copy, Default)]
        struct Cost {
            count: u128,
            bytes: u128,
        }
        let limit = budget.max_bytes as u128;
        let cap = limit + 1;
        let mut costs = BTreeMap::<Slot, Cost>::new();
        let mut total = 0u128;
        for step in &actions.steps {
            let slot = (step.computation.clone(), step.output.clone());
            let mut cost = Cost::default();
            if !validity[&slot] {
                let prefix = 64
                    + step.computation.as_str().len() as u128
                    + step.artifact.as_str().len() as u128;
                let record = self
                    .records
                    .get(&step.artifact)
                    .ok_or(Error::EngineInvariant)?;
                for dep in self.effective_dependencies(&record.artifact.id)? {
                    let part = match dep {
                        Dependency::Resource(observed) => {
                            let current = self
                                .resources
                                .get(&observed.resource)
                                .ok_or(Error::EngineInvariant)?;
                            if observed == current {
                                Cost::default()
                            } else {
                                let reason = observed.resource.as_str().len() as u128
                                    + observed.version.as_str().len() as u128
                                    + current.resource.as_str().len() as u128
                                    + current.version.as_str().len() as u128;
                                Cost {
                                    count: 1,
                                    bytes: prefix + 1024 + reason,
                                }
                            }
                        }
                        Dependency::Artifact(id) => {
                            let producer = slot_of(
                                &self.records.get(id).ok_or(Error::EngineInvariant)?.artifact,
                            );
                            let current =
                                self.latest.get(&producer).ok_or(Error::EngineInvariant)?;
                            if current != id {
                                let old_path = 32 + id.as_str().len() as u128;
                                let reason =
                                    id.as_str().len() as u128 + current.as_str().len() as u128;
                                Cost {
                                    count: 1,
                                    bytes: prefix + 1024 + old_path + reason,
                                }
                            } else if !self.binding_is_current(&step.artifact, id)? {
                                Cost {
                                    count: 1,
                                    // Extra artifact path entry (32 + ID), reason ID and two u64 stamps.
                                    bytes: prefix + 1024 + 32 + 16 + 2 * id.as_str().len() as u128,
                                }
                            } else if !validity[&producer] {
                                let upstream =
                                    *costs.get(&producer).ok_or(Error::EngineInvariant)?;
                                Cost {
                                    count: upstream.count,
                                    bytes: upstream
                                        .bytes
                                        .saturating_add(upstream.count.saturating_mul(prefix)),
                                }
                            } else {
                                Cost::default()
                            }
                        }
                    };
                    cost.count = cost.count.saturating_add(part.count).min(cap);
                    cost.bytes = cost.bytes.saturating_add(part.bytes).min(cap);
                }
            }
            if selected.is_none_or(|id| id == &step.artifact) {
                total = total.saturating_add(cost.bytes).min(cap);
            }
            costs.insert(slot, cost);
        }
        if total > limit {
            Err(Error::ExplanationBudgetExceeded {
                max_bytes: budget.max_bytes,
            })
        } else {
            Ok(())
        }
    }

    /// Expand only invalid subgraphs, retaining every path and the original
    /// provenance edge order. Iterative frames avoid host-stack depth limits.
    fn expand_causes(
        &self,
        root: &Slot,
        validity: &BTreeMap<Slot, bool>,
    ) -> Result<Vec<InvalidationCause>, Error> {
        let mut path = vec![root.0.clone()];
        let mut artifact_path = vec![self.latest.get(root).ok_or(Error::EngineInvariant)?.clone()];
        let mut stack = vec![(root.clone(), 0usize)];
        let mut output = Vec::new();
        while let Some((slot, position)) = stack.last_mut() {
            let current = self.latest.get(slot).ok_or(Error::EngineInvariant)?;
            let deps = self.effective_dependencies(current)?;
            let Some(dep) = deps.get(*position) else {
                stack.pop();
                path.pop();
                artifact_path.pop();
                continue;
            };
            *position += 1;
            match dep {
                Dependency::Resource(observed) => {
                    let current = self
                        .resources
                        .get(&observed.resource)
                        .ok_or(Error::EngineInvariant)?;
                    if current != observed {
                        output.push(InvalidationCause {
                            path: path.clone(),
                            artifact_path: artifact_path.clone(),
                            reason: InvalidationReason::ResourceChanged {
                                observed: observed.clone(),
                                current: current.clone(),
                            },
                        });
                    }
                }
                Dependency::Artifact(artifact) => {
                    let producer = slot_of(
                        &self
                            .records
                            .get(artifact)
                            .ok_or(Error::EngineInvariant)?
                            .artifact,
                    );
                    let current = self.latest.get(&producer).ok_or(Error::EngineInvariant)?;
                    if current != artifact {
                        let mut stale_path = artifact_path.clone();
                        stale_path.push(artifact.clone());
                        output.push(InvalidationCause {
                            path: path.clone(),
                            artifact_path: stale_path,
                            reason: InvalidationReason::ArtifactSuperseded {
                                artifact: artifact.clone(),
                                current: current.clone(),
                            },
                        });
                    } else if let Some(reason) = self.binding_reason(
                        self.latest.get(slot).ok_or(Error::EngineInvariant)?,
                        artifact,
                    )? {
                        let mut stale_path = artifact_path.clone();
                        stale_path.push(artifact.clone());
                        output.push(InvalidationCause {
                            path: path.clone(),
                            artifact_path: stale_path,
                            reason,
                        });
                    } else if !*validity.get(&producer).ok_or(Error::EngineInvariant)? {
                        path.push(producer.0.clone());
                        artifact_path.push(current.clone());
                        stack.push((producer, 0));
                    }
                }
            }
        }
        Ok(output)
    }
}

impl<E: DependencyEngine> State<E> {
    pub(crate) fn effective_dependencies(&self, id: &ArtifactId) -> Result<&[Dependency], Error> {
        #[cfg(feature = "dependency-equivalence")]
        if let Some(eq) = &self.equivalence {
            let record = self.records.get(id).ok_or(Error::EngineInvariant)?;
            let slot = slot_of(&record.artifact);
            if self.latest.get(&slot) == Some(id) {
                let epoch = eq
                    .heads
                    .get(&slot)
                    .ok_or(Error::EngineInvariant)?
                    .continuity_epoch;
                if let Some(w) = eq.witnesses.get(&(id.clone(), epoch)) {
                    return Ok(&w.effective_dependencies);
                }
            }
        }
        Ok(&self
            .records
            .get(id)
            .ok_or(Error::EngineInvariant)?
            .provenance
            .effective)
    }
    pub(crate) fn engine_epoch(&self, slot: &Slot) -> u64 {
        #[cfg(feature = "dependency-equivalence")]
        if let Some(eq) = &self.equivalence {
            return eq.heads[slot].continuity_epoch;
        }
        self.slot_generations[slot]
    }
    pub(crate) fn binding_is_current(
        &self,
        owner: &ArtifactId,
        input: &ArtifactId,
    ) -> Result<bool, Error> {
        #[cfg(feature = "dependency-equivalence")]
        {
            self.binding_current(owner, input)
        }
        #[cfg(not(feature = "dependency-equivalence"))]
        {
            let _ = (owner, input);
            Ok(true)
        }
    }
    pub(crate) fn binding_reason(
        &self,
        owner: &ArtifactId,
        input: &ArtifactId,
    ) -> Result<Option<InvalidationReason>, Error> {
        #[cfg(feature = "dependency-equivalence")]
        {
            self.continuity_reason(owner, input)
        }
        #[cfg(not(feature = "dependency-equivalence"))]
        {
            let _ = (owner, input);
            Ok(None)
        }
    }
    pub(crate) fn output_is_valid(&self, slot: &Slot) -> Result<bool, Error> {
        #[cfg(feature = "dependency-equivalence")]
        if self.equivalence.is_some() {
            return self
                .checked_plan_scope(
                    PlanPolicy::default(),
                    Some(std::slice::from_ref(slot)),
                    false,
                )
                .map(|(_, v)| v[slot]);
        }
        Ok(self.engine.is_valid(&self.engine_keys[slot]))
    }
}

#[cfg(test)]
mod optimisation_tests {
    use super::*;
    #[test]
    fn lightweight_never_uses_salsa_as_its_only_validity_authority() {
        let c = Coherence::new();
        c.register_resource("r".into(), "1".into()).unwrap();
        c.begin_with_execution(
            "a".into(),
            "c".into(),
            &["r".into()],
            &[],
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete(&"a".into(), "out".into(), vec![0]).unwrap();
        assert_eq!(
            c.plan_actions().unwrap().steps[0].validity,
            ContextValidity::Valid
        );
        // Privileged fault: independent provenance changes but the private engine does not.
        c.state
            .lock()
            .unwrap()
            .resources
            .get_mut(&ResourceId::from("r"))
            .unwrap()
            .generation += 1;
        assert_eq!(c.plan_actions(), Err(Error::EngineInvariant));
        assert_eq!(c.plan(), Err(Error::EngineInvariant));
    }
    #[test]
    fn generated_publications_and_detailed_plans_match_frozen_oracles() {
        for mut seed in [12345u64, 20264, 28183] {
            let c = Coherence::new();
            for name in ["r", "s"] {
                c.register_resource(name.into(), "1".into()).unwrap();
            }
            let mut artifacts = Vec::<ArtifactId>::new();
            for i in 0..160 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let comp = format!("c{}", seed % 16);
                let at = format!("a{i}");
                let available = artifacts
                    .iter()
                    .filter(|a| {
                        matches!(
                            c.artifact_status(a),
                            Ok(ArtifactStatus::Current(ContextValidity::Valid))
                        )
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                let captured = available
                    .get(seed as usize % available.len().max(1))
                    .cloned()
                    .into_iter()
                    .collect::<Vec<_>>();
                match c.begin_with_strategy_and_execution(
                    at.as_str().into(),
                    comp.as_str().into(),
                    &["r".into(), "s".into()],
                    &captured,
                    DependencyStrategy::ExplicitStructured,
                    ExecutionKind::Deterministic,
                ) {
                    Ok(_) => {
                        let before = c.state.lock().unwrap().structure.clone();
                        let outputs = ["x", "y"]
                            .into_iter()
                            .map(|name| OutputSubmission {
                                output: name.into(),
                                artifact: format!("{at}/{name}").into(),
                                value: vec![7],
                                declaration: Some(Declaration {
                                    source: DeclarationSource::Developer,
                                    dependencies: if name == "x" {
                                        captured
                                            .iter()
                                            .cloned()
                                            .map(DependencyRef::Artifact)
                                            .collect()
                                    } else {
                                        vec![DependencyRef::Resource(if seed & 1 == 0 {
                                            "r".into()
                                        } else {
                                            "s".into()
                                        })]
                                    },
                                }),
                            })
                            .collect();
                        match c.complete_outputs(&at.as_str().into(), outputs) {
                            Ok(records) => {
                                artifacts.extend(records.into_iter().map(|r| r.artifact.id))
                            }
                            Err(_) => {
                                assert_eq!(c.state.lock().unwrap().structure, before);
                                c.abandon(&at.as_str().into()).unwrap();
                            }
                        }
                    }
                    Err(Error::Cycle) => (),
                    Err(e) => panic!("unexpected begin: {e:?}"),
                }
                if i % 11 == 0 {
                    c.register_resource("r".into(), format!("v{i}").into())
                        .unwrap();
                }
                let actual = c.plan().unwrap();
                let state = c.state.lock().unwrap();
                assert_eq!(actual, state.reference_plan(Default::default()).unwrap());
                assert_eq!(
                    actual
                        .steps
                        .iter()
                        .map(|s| (&s.computation, s.action, s.validity))
                        .collect::<Vec<_>>(),
                    state
                        .action_plan(Default::default())
                        .unwrap()
                        .0
                        .steps
                        .iter()
                        .map(|s| (&s.computation, s.action, s.validity))
                        .collect::<Vec<_>>()
                );
            }
        }
    }
}
