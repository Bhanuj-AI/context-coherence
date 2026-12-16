//! Private PyO3 bridge. All coherence decisions are made by co2-core.
mod equivalence;
mod provider_bridge;
mod provider_catalog;
use co2_core as core;
use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};
use std::sync::Arc;

create_exception!(_native, Co2Error, PyException);
create_exception!(_native, EmptyIdentifierError, Co2Error);
create_exception!(_native, AbandonedAttemptError, Co2Error);
create_exception!(_native, InvalidIdentityError, Co2Error);
create_exception!(_native, CapacityExceededError, Co2Error);
create_exception!(_native, ExplanationBudgetExceededError, Co2Error);
create_exception!(_native, UnknownResourceError, Co2Error);
create_exception!(_native, UnknownArtifactError, Co2Error);
create_exception!(_native, UnknownAttemptError, Co2Error);
create_exception!(_native, DuplicateAttemptError, Co2Error);
create_exception!(_native, DuplicateArtifactError, Co2Error);
create_exception!(_native, DuplicateDependencyError, Co2Error);
create_exception!(_native, DuplicateOutputError, Co2Error);
create_exception!(_native, NoOutputsError, Co2Error);
create_exception!(_native, UnexpectedDeclarationError, Co2Error);
create_exception!(_native, DependencyNotAccessibleError, Co2Error);
create_exception!(_native, StaleDependencyError, Co2Error);
create_exception!(_native, SupersededAttemptError, Co2Error);
create_exception!(_native, ExecutionClassificationMismatchError, Co2Error);
create_exception!(_native, CycleError, Co2Error);
create_exception!(_native, GenerationExhaustedError, Co2Error);
create_exception!(_native, LockPoisonedError, Co2Error);
create_exception!(_native, EngineInvariantError, Co2Error);
create_exception!(_native, EvidenceAdmissionError, Co2Error);

create_exception!(_native, AuthorityClosedError, Co2Error);
create_exception!(_native, ForkedAuthorityError, Co2Error);
create_exception!(_native, StorageError, Co2Error);
create_exception!(_native, StoreInUseError, StorageError);
create_exception!(_native, UnsupportedStorageError, StorageError);
create_exception!(_native, RecoveryRequiredError, Co2Error);
create_exception!(_native, InvalidReconciliationError, Co2Error);
create_exception!(_native, StorageCapacityError, StorageError);
create_exception!(_native, StorageRolledBackError, StorageError);
create_exception!(_native, AuthorityFaultedError, Co2Error);
create_exception!(_native, PersistenceUnavailableError, Co2Error);

fn error(err: core::Error) -> PyErr {
    let message = err.to_string();
    match err {
        core::Error::AbandonedAttempt => AbandonedAttemptError::new_err(message),
        core::Error::InvalidIdentity => InvalidIdentityError::new_err(message),
        core::Error::ExplanationBudgetExceeded { .. } => {
            ExplanationBudgetExceededError::new_err(message)
        }
        core::Error::CapacityExceeded(_) => CapacityExceededError::new_err(message),
        core::Error::EmptyIdentifier => EmptyIdentifierError::new_err(message),
        core::Error::UnknownResource(_) => UnknownResourceError::new_err(message),
        core::Error::UnknownArtifact(_) => UnknownArtifactError::new_err(message),
        core::Error::UnknownAttempt(_) => UnknownAttemptError::new_err(message),
        core::Error::DuplicateAttempt(_) => DuplicateAttemptError::new_err(message),
        core::Error::DuplicateArtifact(_) => DuplicateArtifactError::new_err(message),
        core::Error::DuplicateDependency => DuplicateDependencyError::new_err(message),
        core::Error::DuplicateOutput(_) => DuplicateOutputError::new_err(message),
        core::Error::NoOutputs => NoOutputsError::new_err(message),
        core::Error::UnexpectedDeclaration => UnexpectedDeclarationError::new_err(message),
        core::Error::DependencyNotAccessible(_) => DependencyNotAccessibleError::new_err(message),
        core::Error::StaleDependency => StaleDependencyError::new_err(message),
        core::Error::SupersededAttempt => SupersededAttemptError::new_err(message),
        core::Error::ExecutionClassificationMismatch { .. } => {
            ExecutionClassificationMismatchError::new_err(message)
        }
        core::Error::Cycle => CycleError::new_err(message),
        core::Error::GenerationExhausted => GenerationExhaustedError::new_err(message),
        core::Error::AuthorityClosed => AuthorityClosedError::new_err(message),
        core::Error::ForkedAuthority => ForkedAuthorityError::new_err(message),
        core::Error::LockPoisoned => LockPoisonedError::new_err(message),
        core::Error::Admission(_) => EvidenceAdmissionError::new_err(message),
        #[cfg(feature = "persistence")]
        core::Error::StorageRolledBack => StorageRolledBackError::new_err(message),
        #[cfg(feature = "persistence")]
        core::Error::AuthorityFaulted => AuthorityFaultedError::new_err(message),
        #[cfg(feature = "persistence")]
        core::Error::StorageError(_) => StorageError::new_err(message),
        #[cfg(feature = "persistence")]
        core::Error::StoreInUse => StoreInUseError::new_err(message),
        #[cfg(feature = "persistence")]
        core::Error::UnsupportedStorage(_) => UnsupportedStorageError::new_err(message),
        #[cfg(feature = "persistence")]
        core::Error::RecoveryRequired => RecoveryRequiredError::new_err(message),
        #[cfg(feature = "persistence")]
        core::Error::InvalidReconciliation => InvalidReconciliationError::new_err(message),
        #[cfg(feature = "persistence")]
        core::Error::StorageCapacity => StorageCapacityError::new_err(message),
        core::Error::EngineInvariant => EngineInvariantError::new_err(message),
    }
}

fn strategy(value: &str) -> PyResult<core::DependencyStrategy> {
    match value {
        "invocation_level" => Ok(core::DependencyStrategy::InvocationLevel),
        "explicit_structured" => Ok(core::DependencyStrategy::ExplicitStructured),
        "runtime_enforced" => Ok(core::DependencyStrategy::RuntimeEnforced),
        _ => Err(PyValueError::new_err("invalid dependency strategy")),
    }
}
fn execution(value: &str) -> PyResult<core::ExecutionKind> {
    match value {
        "unknown" => Ok(core::ExecutionKind::Unknown),
        "deterministic" => Ok(core::ExecutionKind::Deterministic),
        "read_only_observation" => Ok(core::ExecutionKind::ReadOnlyObservation),
        "probabilistic_reasoning" => Ok(core::ExecutionKind::ProbabilisticReasoning),
        "side_effecting_operation" => Ok(core::ExecutionKind::SideEffectingOperation),
        "irreversible_operation" => Ok(core::ExecutionKind::IrreversibleOperation),
        "human_decision" => Ok(core::ExecutionKind::HumanDecision),
        _ => Err(PyValueError::new_err("invalid execution kind")),
    }
}
fn strategy_name(value: core::DependencyStrategy) -> &'static str {
    match value {
        core::DependencyStrategy::InvocationLevel => "invocation_level",
        core::DependencyStrategy::ExplicitStructured => "explicit_structured",
        core::DependencyStrategy::RuntimeEnforced => "runtime_enforced",
    }
}
fn execution_name(value: core::ExecutionKind) -> &'static str {
    match value {
        core::ExecutionKind::Unknown => "unknown",
        core::ExecutionKind::Deterministic => "deterministic",
        core::ExecutionKind::ReadOnlyObservation => "read_only_observation",
        core::ExecutionKind::ProbabilisticReasoning => "probabilistic_reasoning",
        core::ExecutionKind::SideEffectingOperation => "side_effecting_operation",
        core::ExecutionKind::IrreversibleOperation => "irreversible_operation",
        core::ExecutionKind::HumanDecision => "human_decision",
    }
}
fn assurance_name(value: core::DependencyAssurance) -> &'static str {
    match value {
        core::DependencyAssurance::InvocationLevel => "invocation_level",
        core::DependencyAssurance::DeveloperDeclared => "developer_declared",
        core::DependencyAssurance::LlmFallback => "llm_fallback",
        core::DependencyAssurance::MissingDeclarationFallback => "missing_declaration_fallback",
        core::DependencyAssurance::ObservedOmissionFallback => "observed_omission_fallback",
        core::DependencyAssurance::RuntimeObservedFallback => "runtime_observed_fallback",
        core::DependencyAssurance::ScopedRuntimeEnforced => "scoped_runtime_enforced",
    }
}
fn action_name(value: core::PlanAction) -> &'static str {
    match value {
        core::PlanAction::Reuse => "reuse",
        core::PlanAction::Refresh => "refresh",
        core::PlanAction::Recompute => "recompute",
        core::PlanAction::Revalidate => "revalidate",
        core::PlanAction::Block => "block",
        core::PlanAction::Escalate => "escalate",
    }
}
fn validity_name(value: core::ContextValidity) -> &'static str {
    match value {
        core::ContextValidity::Valid => "valid",
        core::ContextValidity::Stale => "stale",
    }
}
fn source_name(value: core::DeclarationSource) -> &'static str {
    match value {
        core::DeclarationSource::Developer => "developer",
        core::DeclarationSource::Llm => "llm",
    }
}

fn observation<'py>(py: Python<'py>, value: &core::Observation) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("resource", value.resource.as_str())?;
    d.set_item("version", value.version.as_str())?;
    d.set_item("generation", value.generation)?;
    Ok(d)
}
fn dep_ref<'py>(py: Python<'py>, value: &core::DependencyRef) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    match value {
        core::DependencyRef::Resource(id) => {
            d.set_item("kind", "resource")?;
            d.set_item("id", id.as_str())?;
        }
        core::DependencyRef::Artifact(id) => {
            d.set_item("kind", "artifact")?;
            d.set_item("id", id.as_str())?;
        }
    }
    Ok(d)
}
fn dependency<'py>(py: Python<'py>, value: &core::Dependency) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    match value {
        core::Dependency::Resource(obs) => {
            d.set_item("kind", "resource")?;
            d.set_item("observation", observation(py, obs)?)?;
        }
        core::Dependency::Artifact(id) => {
            d.set_item("kind", "artifact")?;
            d.set_item("id", id.as_str())?;
        }
    }
    Ok(d)
}
fn declaration<'py>(py: Python<'py>, value: &core::Declaration) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("source", source_name(value.source))?;
    let deps = PyList::empty(py);
    for dep in &value.dependencies {
        deps.append(dep_ref(py, dep)?)?;
    }
    d.set_item("dependencies", deps)?;
    Ok(d)
}
fn invocation<'py>(py: Python<'py>, value: &core::Invocation) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("execution", execution_name(value.execution))?;
    d.set_item("strategy", strategy_name(value.strategy))?;
    d.set_item("attempt", value.attempt.as_str())?;
    d.set_item("computation", value.computation.as_str())?;
    let deps = PyList::empty(py);
    for dep in &value.dependencies {
        deps.append(dependency(py, dep)?)?;
    }
    d.set_item("dependencies", deps)?;
    Ok(d)
}
fn artifact<'py>(py: Python<'py>, value: &core::Artifact) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("output", value.output.as_str())?;
    d.set_item("id", value.id.as_str())?;
    d.set_item("computation", value.computation.as_str())?;
    d.set_item("attempt", value.attempt.as_str())?;
    d.set_item("value", PyBytes::new(py, &value.value))?;
    Ok(d)
}
fn record<'py>(py: Python<'py>, value: &core::ComputationRecord) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("invocation", invocation(py, &value.invocation)?)?;
    d.set_item("artifact", artifact(py, &value.artifact)?)?;
    let p = PyDict::new(py);
    p.set_item("strategy", strategy_name(value.provenance.strategy))?;
    p.set_item("assurance", assurance_name(value.provenance.assurance))?;
    match &value.provenance.declaration {
        Some(decl) => p.set_item("declaration", declaration(py, decl)?)?,
        None => p.set_item("declaration", py.None())?,
    }
    let observed = PyList::empty(py);
    for dep in &value.provenance.observed {
        observed.append(dep_ref(py, dep)?)?;
    }
    p.set_item("observed", observed)?;
    let effective = PyList::empty(py);
    for dep in &value.provenance.effective {
        effective.append(dependency(py, dep)?)?;
    }
    p.set_item("effective", effective)?;
    if let Some(e) = &value.provenance.evidence {
        let v = PyDict::new(py);
        v.set_item("provider", &e.provider)?;
        v.set_item("enrollment_generation", e.enrollment_generation)?;
        v.set_item("profile", &e.profile)?;
        v.set_item("profile_version", &e.profile_version)?;
        v.set_item("execution", &e.execution)?;
        v.set_item("scope", &e.scope)?;
        let mandatory = PyList::empty(py);
        for r in &e.mandatory {
            mandatory.append(dep_ref(py, r)?)?;
        }
        v.set_item("mandatory", mandatory)?;
        let accesses = PyList::empty(py);
        for a in &e.accesses {
            let d = PyDict::new(py);
            d.set_item("phase", &a.phase)?;
            d.set_item("dependency", dep_ref(py, &a.dependency)?)?;
            accesses.append(d)?;
        }
        v.set_item("accesses", accesses)?;
        p.set_item("evidence", v)?;
    } else {
        p.set_item("evidence", py.None())?;
    }
    d.set_item("provenance", p)?;
    Ok(d)
}
fn reason<'py>(py: Python<'py>, value: &core::PlanReason) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    let tag = match value {
        core::PlanReason::ContextValid => "context_valid",
        core::PlanReason::ContextStale => "context_stale",
        core::PlanReason::UnknownExecutionSemantics => "unknown_execution_semantics",
        core::PlanReason::DeterministicRecomputation => "deterministic_recomputation",
        core::PlanReason::ObservationRefresh => "observation_refresh",
        core::PlanReason::ProbabilisticRecomputationPermitted => {
            "probabilistic_recomputation_permitted"
        }
        core::PlanReason::ProbabilisticRecomputationNotPermitted => {
            "probabilistic_recomputation_not_permitted"
        }
        core::PlanReason::SideEffectReplayBlocked => "side_effect_replay_blocked",
        core::PlanReason::IrreversibleEscalationRequired => "irreversible_escalation_required",
        core::PlanReason::HumanRevalidationRequired => "human_revalidation_required",
        core::PlanReason::PrerequisiteNotReady {
            computation,
            output,
            artifact,
            action,
        } => {
            d.set_item("computation", computation.as_str())?;
            d.set_item("output", output.as_str())?;
            d.set_item("artifact", artifact.as_str())?;
            d.set_item("action", action_name(*action))?;
            "prerequisite_not_ready"
        }
    };
    d.set_item("kind", tag)?;
    Ok(d)
}
fn cause<'py>(py: Python<'py>, value: &core::InvalidationCause) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item(
        "path",
        value.path.iter().map(|x| x.as_str()).collect::<Vec<_>>(),
    )?;
    d.set_item(
        "artifact_path",
        value
            .artifact_path
            .iter()
            .map(|x| x.as_str())
            .collect::<Vec<_>>(),
    )?;
    match &value.reason {
        core::InvalidationReason::ContextContinuityChanged {
            artifact,
            observed_epoch,
            current_epoch,
        } => {
            d.set_item("kind", "context_continuity_changed")?;
            d.set_item("artifact", artifact.as_str())?;
            d.set_item("observed_epoch", observed_epoch)?;
            d.set_item("current_epoch", current_epoch)?;
        }
        core::InvalidationReason::ResourceChanged { observed, current } => {
            d.set_item("kind", "resource_changed")?;
            d.set_item("observed", observation(py, observed)?)?;
            d.set_item("current", observation(py, current)?)?;
        }
        core::InvalidationReason::ArtifactSuperseded { artifact, current } => {
            d.set_item("kind", "artifact_superseded")?;
            d.set_item("artifact", artifact.as_str())?;
            d.set_item("current", current.as_str())?;
        }
    }
    Ok(d)
}
fn plan<'py>(py: Python<'py>, value: &core::Plan) -> PyResult<Bound<'py, PyList>> {
    let steps = PyList::empty(py);
    for step in &value.steps {
        let d = PyDict::new(py);
        d.set_item("computation", step.computation.as_str())?;
        d.set_item("output", step.output.as_str())?;
        d.set_item("artifact", step.artifact.as_str())?;
        d.set_item("execution", execution_name(step.execution))?;
        d.set_item("validity", validity_name(step.validity))?;
        d.set_item("action", action_name(step.action))?;
        d.set_item("assurance", assurance_name(step.assurance))?;
        let reasons = PyList::empty(py);
        for entry in &step.reasons {
            reasons.append(reason(py, entry)?)?;
        }
        d.set_item("reasons", reasons)?;
        let causes = PyList::empty(py);
        for entry in &step.causes {
            causes.append(cause(py, entry)?)?;
        }
        d.set_item("causes", causes)?;
        steps.append(d)?;
    }
    Ok(steps)
}

type DeclarationInput = (String, Vec<(String, String)>);
type OutputInput = (String, String, Vec<u8>, Option<DeclarationInput>);
fn parse_declaration(input: DeclarationInput) -> PyResult<core::Declaration> {
    let source = match input.0.as_str() {
        "developer" => core::DeclarationSource::Developer,
        "llm" => core::DeclarationSource::Llm,
        _ => return Err(PyValueError::new_err("invalid declaration source")),
    };
    let dependencies = input
        .1
        .into_iter()
        .map(|(kind, id)| match kind.as_str() {
            "resource" => Ok(core::DependencyRef::Resource(id.into())),
            "artifact" => Ok(core::DependencyRef::Artifact(id.into())),
            _ => Err(PyValueError::new_err("invalid dependency kind")),
        })
        .collect::<PyResult<Vec<_>>>()?;
    Ok(core::Declaration {
        source,
        dependencies,
    })
}

fn identity_kind(kind: &str) -> PyResult<core::IdentityKind> {
    match kind {
        "attempt" => Ok(core::IdentityKind::Attempt),
        "artifact" => Ok(core::IdentityKind::Artifact),
        "execution" => Ok(core::IdentityKind::Execution),
        _ => Err(PyValueError::new_err("invalid identity kind")),
    }
}
#[pyfunction]
fn bounded_lifecycle_config<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
    let value = core::LifecycleConfig::bounded();
    let d = PyDict::new(py);
    d.set_item("managed_identities", value.managed_identities)?;
    d.set_item(
        "retention",
        value
            .retention
            .map(|p| (p.historical_artifacts, p.terminal_attempts)),
    )?;
    d.set_item("max_resources", value.max_resources)?;
    d.set_item("max_computations", value.max_computations)?;
    d.set_item("max_outputs", value.max_outputs)?;
    d.set_item("max_attempts", value.max_attempts)?;
    d.set_item("max_records", value.max_records)?;
    d.set_item("max_provider_runs", value.max_provider_runs)?;
    d.set_item("max_providers", value.max_providers)?;
    d.set_item("max_legacy_identities", value.max_legacy_identities)?;
    d.set_item(
        "max_outstanding_identities",
        value.max_outstanding_identities,
    )?;
    d.set_item("max_identifier_bytes", value.max_identifier_bytes)?;
    d.set_item("max_value_bytes", value.max_value_bytes)?;
    d.set_item("max_dependencies", value.max_dependencies)?;
    d.set_item(
        "max_outputs_per_registration",
        value.max_outputs_per_registration,
    )?;
    d.set_item("max_provider_accesses", value.max_provider_accesses)?;
    d.set_item("max_profiles", value.max_profiles)?;
    d.set_item("max_workload_bytes", value.max_workload_bytes)?;
    Ok(d)
}
fn statistics<'py>(
    py: Python<'py>,
    value: &core::LifecycleStatistics,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("active_attempts", value.active_attempts)?;
    d.set_item("completed_attempts", value.completed_attempts)?;
    d.set_item("failed_attempts", value.failed_attempts)?;
    d.set_item("abandoned_attempts", value.abandoned_attempts)?;
    d.set_item("current_artifacts", value.current_artifacts)?;
    d.set_item("historical_artifacts", value.historical_artifacts)?;
    d.set_item("retained_snapshots", value.retained_snapshots)?;
    d.set_item("retained_evidence", value.retained_evidence)?;
    d.set_item("provider_runs", value.provider_runs)?;
    d.set_item("active_provider_runs", value.active_provider_runs)?;
    d.set_item("terminal_provider_runs", value.terminal_provider_runs)?;
    d.set_item("active_providers", value.active_providers)?;
    d.set_item("revoked_providers", value.revoked_providers)?;
    d.set_item("workload_bindings", value.workload_bindings)?;
    d.set_item("legacy_replay_identities", value.legacy_replay_identities)?;
    d.set_item("outstanding_identities", value.outstanding_identities)?;
    d.set_item("issued_identities", value.issued_identities)?;
    d.set_item("effective_edges", value.effective_edges)?;
    d.set_item("logical_payload_bytes", value.logical_payload_bytes)?;
    d.set_item("reclaimed_artifacts", value.reclaimed_artifacts)?;
    d.set_item("reclaimed_attempts", value.reclaimed_attempts)?;
    d.set_item("reclaimed_runs", value.reclaimed_runs)?;
    d.set_item("collections", value.collections)?;
    d.set_item("engine_rebuilds", value.engine_rebuilds)?;
    d.set_item("capacity_rejections", value.capacity_rejections)?;
    let engine = PyDict::new(py);
    engine.set_item("resource_inputs", value.engine.resource_inputs)?;
    engine.set_item("node_inputs", value.engine.node_inputs)?;
    engine.set_item("edges", value.engine.edges)?;
    engine.set_item("measured_struct_slots", value.engine.measured_struct_slots)?;
    engine.set_item("measured_memos", value.engine.measured_memos)?;
    engine.set_item(
        "measured_fields_and_metadata_bytes",
        value.engine.measured_fields_and_metadata_bytes,
    )?;
    engine.set_item("measured_pages", value.engine.measured_pages)?;
    d.set_item("engine", engine)?;
    let capacities = PyDict::new(py);
    for (name, c) in &value.capacities {
        capacities.set_item(name, (c.retained, c.limit))?;
    }
    d.set_item("capacities", capacities)?;
    Ok(d)
}

#[cfg(feature = "persistence")]
fn durable_python_runtime(py: Python<'_>) -> PyResult<()> {
    let v = py.version_info();
    let gil_disabled: Option<u8> = py
        .import("sysconfig")?
        .call_method1("get_config_var", ("Py_GIL_DISABLED",))?
        .extract()?;
    if (v.major, v.minor) != (3, 14)
        || gil_disabled == Some(1)
        || py
            .import("sys")?
            .getattr("implementation")?
            .getattr("name")?
            .extract::<String>()?
            != "cpython"
    {
        return Err(UnsupportedStorageError::new_err(
            "durable SDK support requires standard GIL-enabled CPython 3.14",
        ));
    }
    Ok(())
}
fn parse_config(config: Option<Bound<'_, PyDict>>) -> PyResult<core::LifecycleConfig> {
    let mut parsed = core::LifecycleConfig::default();
    if let Some(d) = config {
        if let Some(v) = d.get_item("managed_identities")? {
            parsed.managed_identities = v.extract()?;
        }
        if let Some(v) = d.get_item("retention")?
            && !v.is_none()
        {
            let (historical_artifacts, terminal_attempts): (usize, usize) = v.extract()?;
            parsed.retention = Some(core::RetentionPolicy {
                historical_artifacts,
                terminal_attempts,
            });
        }
        if let Some(v) = d.get_item("max_resources")? {
            parsed.max_resources = v.extract()?;
        }
        if let Some(v) = d.get_item("max_computations")? {
            parsed.max_computations = v.extract()?;
        }
        if let Some(v) = d.get_item("max_outputs")? {
            parsed.max_outputs = v.extract()?;
        }
        if let Some(v) = d.get_item("max_attempts")? {
            parsed.max_attempts = v.extract()?;
        }
        if let Some(v) = d.get_item("max_records")? {
            parsed.max_records = v.extract()?;
        }
        if let Some(v) = d.get_item("max_provider_runs")? {
            parsed.max_provider_runs = v.extract()?;
        }
        if let Some(v) = d.get_item("max_providers")? {
            parsed.max_providers = v.extract()?;
        }
        if let Some(v) = d.get_item("max_legacy_identities")? {
            parsed.max_legacy_identities = v.extract()?;
        }
        if let Some(v) = d.get_item("max_outstanding_identities")? {
            parsed.max_outstanding_identities = v.extract()?;
        }
        if let Some(v) = d.get_item("max_identifier_bytes")? {
            parsed.max_identifier_bytes = v.extract()?;
        }
        if let Some(v) = d.get_item("max_value_bytes")? {
            parsed.max_value_bytes = v.extract()?;
        }
        if let Some(v) = d.get_item("max_dependencies")? {
            parsed.max_dependencies = v.extract()?;
        }
        if let Some(v) = d.get_item("max_outputs_per_registration")? {
            parsed.max_outputs_per_registration = v.extract()?;
        }
        if let Some(v) = d.get_item("max_provider_accesses")? {
            parsed.max_provider_accesses = v.extract()?;
        }
        if let Some(v) = d.get_item("max_profiles")? {
            parsed.max_profiles = v.extract()?;
        }
        if let Some(v) = d.get_item("max_workload_bytes")? {
            parsed.max_workload_bytes = v.extract()?;
        }
    }
    Ok(parsed)
}
#[pyfunction]
fn persistence_available() -> bool {
    cfg!(feature = "persistence")
}
/// Owns the same Rust authority shared by its scoped contexts.
#[pyclass(frozen)]
struct NativeCoherence {
    inner: Arc<core::Coherence>,
}
#[pymethods]
impl NativeCoherence {
    #[staticmethod]
    #[pyo3(signature=(config=None, limits=(1024,4096)))]
    fn with_dependency_equivalence(
        py: Python<'_>,
        config: Option<Bound<'_, PyDict>>,
        limits: (usize, usize),
    ) -> PyResult<Self> {
        let config = parse_config(config)?;
        let limits = core::equivalence::EquivalenceLimits {
            max_witnesses: limits.0,
            max_guard_entries: limits.1,
        };
        let inner = py
            .detach(|| core::Coherence::with_dependency_equivalence(config, limits))
            .map_err(|e| equivalence::error(py, e))?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }
    #[staticmethod]
    #[pyo3(signature=(path,config=None,limits=(1024,4096)))]
    fn create_durable_with_dependency_equivalence(
        py: Python<'_>,
        path: String,
        config: Option<Bound<'_, PyDict>>,
        limits: (usize, usize),
    ) -> PyResult<Self> {
        #[cfg(feature = "persistence")]
        {
            durable_python_runtime(py)?;
            let config = parse_config(config)?;
            let limits = core::equivalence::EquivalenceLimits {
                max_witnesses: limits.0,
                max_guard_entries: limits.1,
            };
            let inner = py
                .detach(|| {
                    core::Coherence::create_durable_with_dependency_equivalence(
                        path, config, limits,
                    )
                })
                .map_err(error)?;
            Ok(Self {
                inner: Arc::new(inner),
            })
        }
        #[cfg(not(feature = "persistence"))]
        {
            let _ = (py, path, config, limits);
            Err(PersistenceUnavailableError::new_err(
                "rebuild with the explicit persistence native feature",
            ))
        }
    }
    #[staticmethod]
    fn open_durable_with_dependency_equivalence(py: Python<'_>, path: String) -> PyResult<Self> {
        #[cfg(feature = "persistence")]
        {
            durable_python_runtime(py)?;
            let inner = py
                .detach(|| core::Coherence::open_durable_with_dependency_equivalence(path))
                .map_err(error)?;
            Ok(Self {
                inner: Arc::new(inner),
            })
        }
        #[cfg(not(feature = "persistence"))]
        {
            let _ = (py, path);
            Err(PersistenceUnavailableError::new_err(
                "rebuild with the explicit persistence native feature",
            ))
        }
    }
    fn acknowledge_durable_equivalence_recovery(&self, py: Python<'_>) -> PyResult<()> {
        #[cfg(feature = "persistence")]
        {
            py.detach(|| self.inner.acknowledge_durable_equivalence_recovery())
                .map_err(error)
        }
        #[cfg(not(feature = "persistence"))]
        {
            let _ = py;
            Err(PersistenceUnavailableError::new_err(
                "persistence native feature is not enabled",
            ))
        }
    }
    fn register_mandatory_resource(
        &self,
        py: Python<'_>,
        id: String,
        version: String,
    ) -> PyResult<&'static str> {
        let v = py
            .detach(|| {
                self.inner
                    .register_mandatory_resource(id.into(), version.into())
            })
            .map_err(|e| equivalence::error(py, e))?;
        Ok(match v {
            core::VersionChange::Registered => "registered",
            core::VersionChange::Unchanged => "unchanged",
            core::VersionChange::Changed => "changed",
        })
    }
    // Matches the existing native invocation layout plus frozen contracts.
    #[allow(clippy::too_many_arguments)]
    fn begin_contracted<'py>(
        &self,
        py: Python<'py>,
        attempt: String,
        computation: String,
        resources: Vec<String>,
        artifacts: Vec<String>,
        classifications: (String, String),
        contracts: Vec<equivalence::ContractInput>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let strategy = strategy(&classifications.0)?;
        let execution = execution(&classifications.1)?;
        let contracts = equivalence::contracts(contracts)?;
        let resources = resources.into_iter().map(Into::into).collect::<Vec<_>>();
        let artifacts = artifacts.into_iter().map(Into::into).collect::<Vec<_>>();
        let result = py
            .detach(|| {
                self.inner.begin_contracted(
                    attempt.into(),
                    computation.into(),
                    &resources,
                    &artifacts,
                    strategy,
                    execution,
                    &contracts,
                )
            })
            .map_err(|e| equivalence::error(py, e))?;
        invocation(py, &result)
    }
    fn assess_reuse<'py>(&self, py: Python<'py>, artifact: String) -> PyResult<Bound<'py, PyDict>> {
        let v = py
            .detach(|| self.inner.assess_reuse(&artifact.into()))
            .map_err(|e| equivalence::error(py, e))?;
        equivalence::assessment(py, &v)
    }
    fn reconcile_reuse<'py>(
        &self,
        py: Python<'py>,
        artifact: String,
    ) -> PyResult<Bound<'py, PyDict>> {
        let v = py
            .detach(|| self.inner.reconcile_reuse(&artifact.into()))
            .map_err(|e| equivalence::error(py, e))?;
        equivalence::outcome(py, &v)
    }
    fn current_validity<'py>(
        &self,
        py: Python<'py>,
        artifact: String,
    ) -> PyResult<Bound<'py, PyDict>> {
        let v = py
            .detach(|| self.inner.current_validity(&artifact.into()))
            .map_err(|e| equivalence::error(py, e))?;
        equivalence::current(py, &v)
    }
    fn continuity_witness<'py>(
        &self,
        py: Python<'py>,
        artifact: String,
        epoch: u64,
    ) -> PyResult<Option<Bound<'py, PyDict>>> {
        let v = py
            .detach(|| self.inner.continuity_witness(&artifact.into(), epoch))
            .map_err(|e| equivalence::error(py, e))?;
        v.as_ref().map(|w| equivalence::witness(py, w)).transpose()
    }
    fn equivalence_statistics<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let v = py
            .detach(|| self.inner.equivalence_statistics())
            .map_err(|e| equivalence::error(py, e))?;
        equivalence::statistics(py, &v)
    }
    fn collect_with_witness_budget<'py>(
        &self,
        py: Python<'py>,
        maximum: usize,
    ) -> PyResult<Bound<'py, PyDict>> {
        let v = py
            .detach(|| self.inner.collect_with_witness_budget(maximum))
            .map_err(error)?;
        statistics(py, &v)
    }

    #[new]
    #[pyo3(signature=(config=None))]
    fn new(config: Option<Bound<'_, PyDict>>) -> PyResult<Self> {
        let parsed = parse_config(config)?;
        Ok(Self {
            inner: Arc::new(core::Coherence::with_lifecycle(parsed)),
        })
    }
    #[staticmethod]
    #[pyo3(signature=(path,config=None))]
    fn create_durable(
        py: Python<'_>,
        path: String,
        config: Option<Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        #[cfg(feature = "persistence")]
        {
            durable_python_runtime(py)?;
            let config = parse_config(config)?;
            Ok(Self {
                inner: Arc::new(
                    py.detach(|| core::Coherence::create_durable(path, config))
                        .map_err(error)?,
                ),
            })
        }
        #[cfg(not(feature = "persistence"))]
        {
            let _ = (py, path, config);
            Err(PersistenceUnavailableError::new_err(
                "rebuild with the explicit persistence native feature",
            ))
        }
    }
    #[staticmethod]
    fn open_durable(py: Python<'_>, path: String) -> PyResult<Self> {
        #[cfg(feature = "persistence")]
        {
            durable_python_runtime(py)?;
            Ok(Self {
                inner: Arc::new(
                    py.detach(|| core::Coherence::open_durable(path))
                        .map_err(error)?,
                ),
            })
        }
        #[cfg(not(feature = "persistence"))]
        {
            let _ = (py, path);
            Err(PersistenceUnavailableError::new_err(
                "rebuild with the explicit persistence native feature",
            ))
        }
    }
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        py.detach(|| self.inner.close()).map_err(error)
    }
    fn authority_status<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        #[cfg(feature = "persistence")]
        {
            let s = py.detach(|| self.inner.authority_status()).map_err(error)?;
            d.set_item(
                "readiness",
                match s.readiness {
                    core::AuthorityReadiness::Ready => "ready",
                    core::AuthorityReadiness::RecoveryRequired => "recovery_required",
                    core::AuthorityReadiness::Faulted => "faulted",
                    core::AuthorityReadiness::Closed => "closed",
                },
            )?;
            d.set_item("durable", s.durable)?;
            d.set_item("namespace", s.namespace)?;
            d.set_item("boot", s.boot)?;
            d.set_item(
                "pending_sources",
                s.pending_sources
                    .into_iter()
                    .map(|r| r.as_str().to_owned())
                    .collect::<Vec<_>>(),
            )?;
            d.set_item("pending_providers", s.pending_providers)?;
        }
        #[cfg(not(feature = "persistence"))]
        {
            d.set_item(
                "readiness",
                if self.inner.is_closed().map_err(error)? {
                    "closed"
                } else {
                    "ready"
                },
            )?;
            d.set_item("durable", false)?;
            d.set_item("namespace", py.None())?;
            d.set_item("boot", py.None())?;
            d.set_item("pending_sources", Vec::<String>::new())?;
            d.set_item("pending_providers", Vec::<String>::new())?;
        }
        Ok(d)
    }
    fn revoke_provider(&self, py: Python<'_>, provider: String) -> PyResult<()> {
        py.detach(|| self.inner.revoke_local(&provider))
            .map_err(error)
    }
    fn reconcile_source<'py>(
        &self,
        py: Python<'py>,
        resource: String,
        version: String,
    ) -> PyResult<Bound<'py, PyDict>> {
        #[cfg(feature = "persistence")]
        {
            let o = py
                .detach(|| self.inner.reconcile_source(resource.into(), version.into()))
                .map_err(error)?;
            observation(py, &o)
        }
        #[cfg(not(feature = "persistence"))]
        {
            let _ = (py, resource, version);
            Err(PersistenceUnavailableError::new_err(
                "persistence native feature is not enabled",
            ))
        }
    }
    fn historical_artifact<'py>(
        &self,
        py: Python<'py>,
        id: String,
    ) -> PyResult<Bound<'py, PyDict>> {
        #[cfg(feature = "persistence")]
        {
            let h = py
                .detach(|| self.inner.historical_artifact(&id.into()))
                .map_err(error)?;
            let d = PyDict::new(py);
            d.set_item("record", h.record.map(|r| record(py, &r)).transpose()?)?;
            d.set_item("identity_fenced", h.identity_fenced)?;
            Ok(d)
        }
        #[cfg(not(feature = "persistence"))]
        {
            let _ = (py, id);
            Err(PersistenceUnavailableError::new_err(
                "persistence native feature is not enabled",
            ))
        }
    }
    fn historical_attempt<'py>(&self, py: Python<'py>, id: String) -> PyResult<Bound<'py, PyDict>> {
        #[cfg(feature = "persistence")]
        {
            let h = py
                .detach(|| self.inner.historical_attempt(&id.into()))
                .map_err(error)?;
            let d = PyDict::new(py);
            d.set_item(
                "state",
                match h.state {
                    core::HistoricalAttemptState::Pending => "pending",
                    core::HistoricalAttemptState::Completed => "completed",
                    core::HistoricalAttemptState::Failed => "failed",
                    core::HistoricalAttemptState::Abandoned => "abandoned",
                    core::HistoricalAttemptState::UnknownOrCollected => "unknown_or_collected",
                },
            )?;
            d.set_item(
                "retained_artifacts",
                h.retained_artifacts
                    .into_iter()
                    .map(|a| a.as_str().to_owned())
                    .collect::<Vec<_>>(),
            )?;
            Ok(d)
        }
        #[cfg(not(feature = "persistence"))]
        {
            let _ = (py, id);
            Err(PersistenceUnavailableError::new_err(
                "persistence native feature is not enabled",
            ))
        }
    }
    fn storage_statistics<'py>(
        &self,
        py: Python<'py>,
        compact: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        #[cfg(feature = "persistence")]
        {
            let s = py
                .detach(|| {
                    if compact {
                        self.inner.compact()
                    } else {
                        self.inner.storage_statistics()
                    }
                })
                .map_err(error)?;
            let d = PyDict::new(py);
            d.set_item("sqlite_version", s.sqlite_version)?;
            d.set_item("logical_image_bytes", s.logical_image_bytes)?;
            d.set_item("database_bytes", s.database_bytes)?;
            d.set_item("journal_bytes", s.journal_bytes)?;
            d.set_item("owner_file_bytes", s.owner_file_bytes)?;
            d.set_item("observed_store_bytes", s.observed_store_bytes)?;
            d.set_item("page_size", s.page_size)?;
            d.set_item("pages", s.pages)?;
            d.set_item("free_pages", s.free_pages)?;
            d.set_item("available_bytes", s.available_bytes)?;
            d.set_item("compaction_headroom_bytes", s.compaction_headroom_bytes)?;
            Ok(d)
        }
        #[cfg(not(feature = "persistence"))]
        {
            let _ = (py, compact);
            Err(PersistenceUnavailableError::new_err(
                "persistence native feature is not enabled",
            ))
        }
    }
    fn new_identity(&self, py: Python<'_>, kind: &str) -> PyResult<String> {
        let kind = identity_kind(kind)?;
        py.detach(|| self.inner.new_identity(kind)).map_err(error)
    }
    fn new_identities(&self, py: Python<'_>, kinds: Vec<String>) -> PyResult<Vec<String>> {
        let kinds = kinds
            .iter()
            .map(|k| identity_kind(k))
            .collect::<PyResult<Vec<_>>>()?;
        py.detach(|| self.inner.new_identities(&kinds))
            .map(|values| values.into_iter().map(|r| r.value).collect())
            .map_err(error)
    }
    fn discard_identity(&self, py: Python<'_>, kind: &str, id: String) -> PyResult<()> {
        let kind = identity_kind(kind)?;
        py.detach(|| self.inner.discard_identity(kind, &id))
            .map_err(error)
    }
    fn abandon(&self, py: Python<'_>, attempt: String) -> PyResult<()> {
        py.detach(|| self.inner.abandon(&attempt.into()))
            .map_err(error)
    }
    fn collect<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let value = py.detach(|| self.inner.collect()).map_err(error)?;
        statistics(py, &value)
    }
    fn lifecycle_statistics<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let value = py
            .detach(|| self.inner.lifecycle_statistics())
            .map_err(error)?;
        statistics(py, &value)
    }

    fn register_resource(
        &self,
        py: Python<'_>,
        id: String,
        version: String,
    ) -> PyResult<&'static str> {
        let result = py
            .detach(|| self.inner.register_resource(id.into(), version.into()))
            .map_err(error)?;
        Ok(match result {
            core::VersionChange::Registered => "registered",
            core::VersionChange::Unchanged => "unchanged",
            core::VersionChange::Changed => "changed",
        })
    }
    fn begin<'py>(
        &self,
        py: Python<'py>,
        attempt: String,
        computation: String,
        resources: Vec<String>,
        artifacts: Vec<String>,
        classifications: (String, String),
    ) -> PyResult<Bound<'py, PyDict>> {
        let strategy = strategy(&classifications.0)?;
        let execution = execution(&classifications.1)?;
        let resources = resources.into_iter().map(Into::into).collect::<Vec<_>>();
        let artifacts = artifacts.into_iter().map(Into::into).collect::<Vec<_>>();
        let result = py
            .detach(|| {
                self.inner.begin_with_strategy_and_execution(
                    attempt.into(),
                    computation.into(),
                    &resources,
                    &artifacts,
                    strategy,
                    execution,
                )
            })
            .map_err(error)?;
        invocation(py, &result)
    }
    fn complete<'py>(
        &self,
        py: Python<'py>,
        attempt: String,
        artifact_id: String,
        value: Vec<u8>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let result = py
            .detach(|| {
                self.inner
                    .complete(&attempt.into(), artifact_id.into(), value)
            })
            .map_err(error)?;
        record(py, &result)
    }
    fn complete_outputs<'py>(
        &self,
        py: Python<'py>,
        attempt: String,
        outputs: Vec<OutputInput>,
    ) -> PyResult<Bound<'py, PyList>> {
        let outputs = outputs
            .into_iter()
            .map(|(output, artifact, value, declaration)| {
                Ok(core::OutputSubmission {
                    output: output.into(),
                    artifact: artifact.into(),
                    value,
                    declaration: declaration.map(parse_declaration).transpose()?,
                })
            })
            .collect::<PyResult<Vec<_>>>()?;
        let result = py
            .detach(|| self.inner.complete_outputs(&attempt.into(), outputs))
            .map_err(error)?;
        let entries = PyList::empty(py);
        for value in result {
            entries.append(record(py, &value)?)?;
        }
        Ok(entries)
    }
    fn record<'py>(&self, py: Python<'py>, artifact_id: String) -> PyResult<Bound<'py, PyDict>> {
        let result = py
            .detach(|| self.inner.record(&artifact_id.into()))
            .map_err(error)?;
        record(py, &result)
    }
    fn artifact_status<'py>(
        &self,
        py: Python<'py>,
        artifact_id: String,
    ) -> PyResult<Bound<'py, PyDict>> {
        let result = py
            .detach(|| self.inner.artifact_status(&artifact_id.into()))
            .map_err(error)?;
        let d = PyDict::new(py);
        match result {
            core::ArtifactStatus::Current(value) => {
                d.set_item("kind", "current")?;
                d.set_item("validity", validity_name(value))?;
            }
            core::ArtifactStatus::Superseded { current } => {
                d.set_item("kind", "superseded")?;
                d.set_item("current", current.as_str())?;
            }
        }
        Ok(d)
    }
    #[pyo3(signature = (allow_probabilistic_recomputation, max_explanation_bytes=16_777_216))]
    fn plan<'py>(
        &self,
        py: Python<'py>,
        allow_probabilistic_recomputation: bool,
        max_explanation_bytes: u64,
    ) -> PyResult<Bound<'py, PyList>> {
        let policy = core::PlanPolicy {
            allow_probabilistic_recomputation,
        };
        let result = py
            .detach(|| {
                self.inner.plan_with_budget(
                    policy,
                    core::ExplanationBudget {
                        max_bytes: max_explanation_bytes,
                    },
                )
            })
            .map_err(error)?;
        plan(py, &result)
    }
    fn plan_actions<'py>(
        &self,
        py: Python<'py>,
        allow_probabilistic_recomputation: bool,
    ) -> PyResult<Bound<'py, PyList>> {
        let result = py
            .detach(|| {
                self.inner.plan_actions_with_policy(core::PlanPolicy {
                    allow_probabilistic_recomputation,
                })
            })
            .map_err(error)?;
        let steps = result
            .steps
            .into_iter()
            .map(|s| core::PlanStep {
                execution: s.execution,
                validity: s.validity,
                reasons: s.reasons,
                output: s.output,
                assurance: s.assurance,
                computation: s.computation,
                artifact: s.artifact,
                action: s.action,
                causes: Vec::new(),
            })
            .collect();
        plan(py, &core::Plan { steps })
    }
    #[pyo3(signature = (artifact, allow_probabilistic_recomputation, max_explanation_bytes=16_777_216))]
    fn explain_artifact<'py>(
        &self,
        py: Python<'py>,
        artifact: String,
        allow_probabilistic_recomputation: bool,
        max_explanation_bytes: u64,
    ) -> PyResult<Bound<'py, PyList>> {
        let step = py
            .detach(|| {
                self.inner.explain_artifact_with_budget(
                    &artifact.into(),
                    core::PlanPolicy {
                        allow_probabilistic_recomputation,
                    },
                    core::ExplanationBudget {
                        max_bytes: max_explanation_bytes,
                    },
                )
            })
            .map_err(error)?;
        plan(py, &core::Plan { steps: vec![step] })
    }
    fn context(&self, py: Python<'_>, attempt: String) -> PyResult<NativeContext> {
        let attempt_id = core::AttemptId::from(attempt);
        py.detach(|| self.inner.context(&attempt_id).map(|_| ()))
            .map_err(error)?;
        Ok(NativeContext {
            inner: self.inner.clone(),
            attempt: attempt_id,
        })
    }
}

#[pyclass(frozen)]
struct NativeContext {
    inner: Arc<core::Coherence>,
    attempt: core::AttemptId,
}
#[pymethods]
impl NativeContext {
    fn resource<'py>(&self, py: Python<'py>, id: String) -> PyResult<Bound<'py, PyDict>> {
        let result = py
            .detach(|| self.inner.context(&self.attempt)?.resource(&id.into()))
            .map_err(error)?;
        observation(py, &result)
    }
    fn artifact<'py>(&self, py: Python<'py>, id: String) -> PyResult<Bound<'py, PyDict>> {
        let result = py
            .detach(|| self.inner.context(&self.attempt)?.artifact(&id.into()))
            .map_err(error)?;
        artifact(py, &result)
    }
}

#[pymodule(gil_used = true)]
fn _native(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<NativeCoherence>()?;
    m.add_function(wrap_pyfunction!(persistence_available, m)?)?;
    m.add_function(wrap_pyfunction!(bounded_lifecycle_config, m)?)?;
    m.add_class::<NativeContext>()?;
    provider_bridge::register(m)?;
    equivalence::register(m)?;
    provider_catalog::register(m)?;
    macro_rules! add_exceptions { ($($name:ident),+ $(,)?) => { $(m.add(stringify!($name), py.get_type::<$name>())?;)+ }; }
    add_exceptions!(
        Co2Error,
        EmptyIdentifierError,
        AbandonedAttemptError,
        InvalidIdentityError,
        CapacityExceededError,
        ExplanationBudgetExceededError,
        UnknownResourceError,
        UnknownArtifactError,
        UnknownAttemptError,
        DuplicateAttemptError,
        DuplicateArtifactError,
        DuplicateDependencyError,
        DuplicateOutputError,
        NoOutputsError,
        UnexpectedDeclarationError,
        DependencyNotAccessibleError,
        StaleDependencyError,
        SupersededAttemptError,
        ExecutionClassificationMismatchError,
        CycleError,
        GenerationExhaustedError,
        LockPoisonedError,
        EngineInvariantError,
        EvidenceAdmissionError,
        AuthorityClosedError,
        ForkedAuthorityError,
        StorageError,
        StoreInUseError,
        UnsupportedStorageError,
        RecoveryRequiredError,
        InvalidReconciliationError,
        StorageCapacityError,
        StorageRolledBackError,
        AuthorityFaultedError,
        PersistenceUnavailableError
    );
    Ok(())
}
