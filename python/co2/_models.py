"""Immutable public values exchanged with the Rust authority."""
from __future__ import annotations
from collections.abc import Mapping

from dataclasses import dataclass
from enum import Enum
from typing import TypeAlias


class DependencyStrategy(str, Enum):
    """Choose how a captured invocation selects dependencies for each output.

    Invocation-level retains the captured context. Structured declarations may
    narrow it when a trusted developer asserts completeness. Ordinary runtime
    observation alone falls back; scoped assurance requires admitted provider evidence.
    """
    INVOCATION_LEVEL = "invocation_level"
    EXPLICIT_STRUCTURED = "explicit_structured"
    RUNTIME_ENFORCED = "runtime_enforced"


class ExecutionKind(str, Enum):
    """Classify work so planning can choose a safe disposition.

    UNKNOWN yields a blocked disposition. Deterministic work can be recomputed,
    observations refreshed, and stale probabilistic work requires explicit policy.
    Human decisions and external effects have separate revalidation/escalation rules.
    """
    UNKNOWN = "unknown"
    DETERMINISTIC = "deterministic"
    READ_ONLY_OBSERVATION = "read_only_observation"
    PROBABILISTIC_REASONING = "probabilistic_reasoning"
    SIDE_EFFECTING_OPERATION = "side_effecting_operation"
    IRREVERSIBLE_OPERATION = "irreversible_operation"
    HUMAN_DECISION = "human_decision"


class DeclarationSource(str, Enum):
    """Identify whether an output dependency declaration is developer- or model-supplied."""
    DEVELOPER = "developer"
    LLM = "llm"


class DependencyAssurance(str, Enum):
    """Describe why the authority selected an output's effective dependencies.

    Inspect this on the published record: the requested strategy alone does not
    establish assurance. A fallback retains the captured context; it cannot repair
    an input the host failed to capture.
    """
    INVOCATION_LEVEL = "invocation_level"
    DEVELOPER_DECLARED = "developer_declared"
    LLM_FALLBACK = "llm_fallback"
    MISSING_DECLARATION_FALLBACK = "missing_declaration_fallback"
    OBSERVED_OMISSION_FALLBACK = "observed_omission_fallback"
    RUNTIME_OBSERVED_FALLBACK = "runtime_observed_fallback"
    SCOPED_RUNTIME_ENFORCED = "scoped_runtime_enforced"


class VersionChange(str, Enum):
    """Result of registering a source version: first registration, no change, or change."""
    REGISTERED = "registered"
    UNCHANGED = "unchanged"
    CHANGED = "changed"


class ContextValidity(str, Enum):
    """Report whether an artifact's recorded context is valid or stale."""
    VALID = "valid"
    STALE = "stale"


class PlanAction(str, Enum):
    """Describe the host-facing disposition of an output at planning time.

    A disposition does not run work, reserve inputs, authorize external actions,
    or guarantee that the context remains unchanged after the plan is read.
    """
    REUSE = "reuse"
    REFRESH = "refresh"
    RECOMPUTE = "recompute"
    REVALIDATE = "revalidate"
    BLOCK = "block"
    ESCALATE = "escalate"


class PlanReasonKind(str, Enum):
    """Identify the validity, execution, policy, or prerequisite reason for a plan action."""
    CONTEXT_VALID = "context_valid"
    CONTEXT_STALE = "context_stale"
    UNKNOWN_EXECUTION_SEMANTICS = "unknown_execution_semantics"
    DETERMINISTIC_RECOMPUTATION = "deterministic_recomputation"
    OBSERVATION_REFRESH = "observation_refresh"
    PROBABILISTIC_RECOMPUTATION_PERMITTED = "probabilistic_recomputation_permitted"
    PROBABILISTIC_RECOMPUTATION_NOT_PERMITTED = "probabilistic_recomputation_not_permitted"
    SIDE_EFFECT_REPLAY_BLOCKED = "side_effect_replay_blocked"
    IRREVERSIBLE_ESCALATION_REQUIRED = "irreversible_escalation_required"
    HUMAN_REVALIDATION_REQUIRED = "human_revalidation_required"
    PREREQUISITE_NOT_READY = "prerequisite_not_ready"


@dataclass(frozen=True, slots=True)
class ResourceRef:
    """Refer to a host-owned source by its resource identifier."""
    id: str


@dataclass(frozen=True, slots=True)
class ArtifactRef:
    """Refer to an existing Co2 artifact by its immutable artifact identifier."""
    id: str


DependencyRef: TypeAlias = ResourceRef | ArtifactRef


@dataclass(frozen=True, slots=True)
class Observation:
    """Captured resource identity, host-supplied version, and authority generation.

    The generation can distinguish a reported A-to-B-to-A transition even when
    the current version label matches the earlier one. The host owns source bytes.
    """
    resource: str
    version: str
    generation: int


@dataclass(frozen=True, slots=True)
class ResourceDependency:
    """A resource dependency bound to the observation captured for an invocation."""
    observation: Observation


@dataclass(frozen=True, slots=True)
class ArtifactDependency:
    """A dependency on a specific upstream artifact identity."""
    id: str


Dependency: TypeAlias = ResourceDependency | ArtifactDependency


@dataclass(frozen=True, slots=True)
class Declaration:
    """Developer source asserts completeness; LLM source always falls back."""
    source: DeclarationSource
    dependencies: tuple[DependencyRef, ...]


@dataclass(frozen=True, slots=True)
class OutputSubmission:
    """Describe one output to publish atomically with other outputs in an invocation.

    ``output`` identifies the computation's output slot; ``artifact`` identifies
    this new immutable artifact. ``value`` is host-supplied bytes. An optional
    declaration is a completeness assertion, not proof of the producer's reads.
    """
    output: str
    artifact: str
    value: bytes
    declaration: Declaration | None = None


@dataclass(frozen=True, slots=True)
class Invocation:
    """Snapshot of an attempt, its computation, classification, strategy, and captured inputs."""
    execution: ExecutionKind
    strategy: DependencyStrategy
    attempt: str
    computation: str
    dependencies: tuple[Dependency, ...]


@dataclass(frozen=True, slots=True)
class Artifact:
    """Immutable published output and its computation, attempt, slot, identity, and bytes.

    Equal bytes do not make two artifact identities or their provenance equal.
    """
    output: str
    id: str
    computation: str
    attempt: str
    value: bytes


@dataclass(frozen=True, slots=True)
class BrokerAccess:
    """One dependency access recorded by an admitted provider execution."""
    phase: str
    dependency: DependencyRef


@dataclass(frozen=True, slots=True)
class ExecutionEvidenceProvenance:
    """Provider, profile, execution, mandatory controls, and admitted access evidence.

    This describes a reviewed provider execution, not an assertion supplied by
    an arbitrary Python callback. Its guarantees remain bounded by that provider.
    """
    provider: str
    enrollment_generation: int
    profile: str
    profile_version: str
    execution: str
    scope: str
    mandatory: tuple[DependencyRef, ...]
    accesses: tuple[BrokerAccess, ...]


@dataclass(frozen=True, slots=True)
class DependencyProvenance:
    """Selection strategy, resulting assurance, and recorded dependencies for an output.

    ``observed`` contains recorded references; ``effective`` drives later
    validity. Optional provider evidence records the basis for scoped assurance.
    """
    strategy: DependencyStrategy
    assurance: DependencyAssurance
    declaration: Declaration | None
    observed: tuple[DependencyRef, ...]
    effective: tuple[Dependency, ...]
    evidence: ExecutionEvidenceProvenance | None = None


@dataclass(frozen=True, slots=True)
class ComputationRecord:
    """Immutable invocation, published artifact, and its dependency provenance."""
    invocation: Invocation
    artifact: Artifact
    provenance: DependencyProvenance


@dataclass(frozen=True, slots=True)
class CurrentArtifactStatus:
    """Validity of an artifact that is still current for its output slot."""
    validity: ContextValidity


@dataclass(frozen=True, slots=True)
class SupersededArtifactStatus:
    """A historical artifact has been replaced; ``current`` identifies its successor."""
    current: str


ArtifactStatus: TypeAlias = CurrentArtifactStatus | SupersededArtifactStatus


@dataclass(frozen=True, slots=True)
class PlanPolicy:
    """Options applied while planning, not an authorization to execute.

    Probabilistic recomputation defaults to False. Enabling it permits the
    corresponding disposition where other prerequisites also allow it.
    """
    allow_probabilistic_recomputation: bool = False


@dataclass(frozen=True, slots=True)
class Prerequisite:
    """Upstream computation and artifact whose disposition affects a dependent output."""
    computation: str
    output: str
    artifact: str
    action: PlanAction


@dataclass(frozen=True, slots=True)
class PlanReason:
    """Structured reason for a disposition, optionally naming an unready prerequisite."""
    kind: PlanReasonKind
    prerequisite: Prerequisite | None = None


@dataclass(frozen=True, slots=True)
class ResourceChanged:
    """The captured resource observation differs from its current observation."""
    observed: Observation
    current: Observation


@dataclass(frozen=True, slots=True)
class ArtifactSuperseded:
    """A dependency refers to an artifact replaced by the current artifact."""
    artifact: str
    current: str


@dataclass(frozen=True, slots=True)
class ContextContinuityChanged:
    """Supporting context changed while the historical artifact identity stayed fixed."""
    artifact: str
    observed_epoch: int
    current_epoch: int


InvalidationReason: TypeAlias = ResourceChanged | ArtifactSuperseded | ContextContinuityChanged


@dataclass(frozen=True, slots=True)
class InvalidationCause:
    """An invalidation reason and the computation/artifact path through which it propagates."""
    path: tuple[str, ...]
    artifact_path: tuple[str, ...]
    reason: InvalidationReason


@dataclass(frozen=True, slots=True)
class PlanStep:
    """Detailed point-in-time disposition for one current output, including causal paths."""
    execution: ExecutionKind
    validity: ContextValidity
    reasons: tuple[PlanReason, ...]
    output: str
    assurance: DependencyAssurance
    computation: str
    artifact: str
    action: PlanAction
    causes: tuple[InvalidationCause, ...]


@dataclass(frozen=True, slots=True)
class ExplanationBudget:
    """Conservative causal-output accounting; not a whole-process memory quota."""
    max_bytes: int = 16 * 1024 * 1024


@dataclass(frozen=True, slots=True)
class ActionPlanStep:
    """Disposition for one current output without causal path vectors."""
    execution: ExecutionKind
    validity: ContextValidity
    reasons: tuple[PlanReason, ...]
    output: str
    assurance: DependencyAssurance
    computation: str
    artifact: str
    action: PlanAction

@dataclass(frozen=True, slots=True)
class ActionPlan:
    """Point-in-time output dispositions without detailed invalidation paths."""
    steps: tuple[ActionPlanStep, ...]

@dataclass(frozen=True, slots=True)
class Plan:
    """Point-in-time output dispositions with detailed invalidation causes."""
    steps: tuple[PlanStep, ...]


class IdentityKind(str, Enum):
    """Kinds of authority-issued identities used for attempts, artifacts, and executions."""
    ATTEMPT = "attempt"
    ARTIFACT = "artifact"
    EXECUTION = "execution"

@dataclass(frozen=True, slots=True)
class ReservedIdentity:
    """A single-use authority-issued identity and its kind; discard an unused reservation."""
    kind: IdentityKind
    value: str

@dataclass(frozen=True, slots=True)
class RetentionPolicy:
    """Retention counts for historical artifacts and terminal attempts during collection."""
    historical_artifacts: int = 0
    terminal_attempts: int = 0

@dataclass(frozen=True, slots=True)
class LifecycleConfig:
    """Configure managed identities, retention, and optional authority capacity limits.

    Limits concern authority-managed state, not a whole-process memory quota.
    ``bounded()`` returns the native implementation's bounded configuration.
    """
    managed_identities: bool = False
    retention: RetentionPolicy | None = None
    max_resources: int | None = None
    max_computations: int | None = None
    max_outputs: int | None = None
    max_attempts: int | None = None
    max_records: int | None = None
    max_provider_runs: int | None = None
    max_providers: int | None = None
    max_legacy_identities: int | None = None
    max_outstanding_identities: int | None = None
    max_identifier_bytes: int | None = None
    max_value_bytes: int | None = None
    max_dependencies: int | None = None
    max_outputs_per_registration: int | None = None
    max_provider_accesses: int | None = None
    max_profiles: int | None = None
    max_workload_bytes: int | None = None

    @classmethod
    def bounded(cls) -> LifecycleConfig:
        """Return the native authority's bounded lifecycle defaults."""
        from . import _native
        values = _native.bounded_lifecycle_config()
        values["retention"] = RetentionPolicy(*values["retention"])
        return cls(**values)

@dataclass(frozen=True, slots=True)
class EngineStatistics:
    """Measured internal engine counts; measured fields do not represent whole-process RSS."""
    resource_inputs: int
    node_inputs: int
    edges: int
    measured_struct_slots: int
    measured_memos: int
    measured_fields_and_metadata_bytes: int
    measured_pages: int

@dataclass(frozen=True, slots=True)
class CapacityUsage:
    """Current retained usage and optional configured limit for a capacity category."""
    retained: int
    limit: int | None

@dataclass(frozen=True, slots=True)
class LifecycleStatistics:
    """Authority lifecycle counts, logical payload accounting, engine measurements, and capacities."""
    active_attempts: int
    completed_attempts: int
    failed_attempts: int
    abandoned_attempts: int
    current_artifacts: int
    historical_artifacts: int
    retained_snapshots: int
    retained_evidence: int
    provider_runs: int
    active_provider_runs: int
    terminal_provider_runs: int
    active_providers: int
    revoked_providers: int
    workload_bindings: int
    legacy_replay_identities: int
    outstanding_identities: int
    issued_identities: int
    effective_edges: int
    logical_payload_bytes: int
    reclaimed_artifacts: int
    reclaimed_attempts: int
    reclaimed_runs: int
    collections: int
    engine_rebuilds: int
    capacity_rejections: int
    engine: EngineStatistics
    capacities: Mapping[str, CapacityUsage]


class AuthorityReadiness(str, Enum):
    """Lifecycle state of an authority, including recovery-required and closed states."""
    READY = "ready"
    RECOVERY_REQUIRED = "recovery_required"
    FAULTED = "faulted"
    CLOSED = "closed"


@dataclass(frozen=True, slots=True)
class AuthorityStatus:
    """Readiness, durability, namespace/boot, and sources or providers pending reconciliation."""
    readiness: AuthorityReadiness
    durable: bool
    namespace: str | None
    boot: int | None
    pending_sources: tuple[str, ...]
    pending_providers: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class HistoricalArtifact:
    """Absence is no retained record, never proof of nonpublication."""
    record: ComputationRecord | None
    identity_fenced: bool


class HistoricalAttemptState(str, Enum):
    """Retained attempt state; unknown or collected is not proof that work never ran."""
    PENDING = "pending"
    COMPLETED = "completed"
    FAILED = "failed"
    ABANDONED = "abandoned"
    UNKNOWN_OR_COLLECTED = "unknown_or_collected"


@dataclass(frozen=True, slots=True)
class HistoricalAttempt:
    """Retained attempt status and artifact identities, subject to history retention."""
    state: HistoricalAttemptState
    retained_artifacts: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class StorageStatistics:
    """Durable store size, page, free-space, and compaction-headroom observations."""
    sqlite_version: str
    logical_image_bytes: int
    database_bytes: int
    journal_bytes: int
    owner_file_bytes: int
    observed_store_bytes: int
    page_size: int
    pages: int
    free_pages: int
    available_bytes: int
    compaction_headroom_bytes: int

class DependencySemantics(str, Enum):
    """Independent of tracking strategy; exact bytes require a trusted contract."""
    ARTIFACT_VERSION = "artifact_version"
    EXACT_BYTES = "exact_bytes"


@dataclass(frozen=True, slots=True)
class TrustedOutputContract:
    """Host assertion that the deterministic output consumes only input bytes.

    Mandatory controls must version the consumer implementation, decoder and config.
    Rust freezes and validates this contract at invocation capture. This is not
    runtime isolation or provider execution evidence.
    """
    output: str = "default"
    artifact_inputs: tuple[tuple[str, DependencySemantics], ...] = ()
    mandatory_controls: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        if not isinstance(self.output, str):
            raise TypeError("contract output must be str")
        if isinstance(self.artifact_inputs, (str, bytes)) or isinstance(self.mandatory_controls, (str, bytes)):
            raise TypeError("contract inputs and controls must be sequences")
        inputs = tuple(tuple(pair) for pair in self.artifact_inputs)
        if any(len(pair) != 2 or not isinstance(pair[0], str) or not isinstance(pair[1], DependencySemantics) for pair in inputs):
            raise TypeError("artifact_inputs must contain (str, DependencySemantics) pairs")
        controls = tuple(self.mandatory_controls)
        if any(not isinstance(c, str) for c in controls):
            raise TypeError("mandatory_controls must contain str identifiers")
        object.__setattr__(self, "artifact_inputs", inputs)
        object.__setattr__(self, "mandatory_controls", controls)


@dataclass(frozen=True, slots=True)
class EquivalenceLimits:
    """Native witness and per-record guard caps; zero is rejected by Rust."""
    max_witnesses: int = 1024
    max_guard_entries: int = 4096


@dataclass(frozen=True, slots=True)
class OutputCoordinates:
    """G / V / C / M; integer snapshots cannot be submitted as validity proofs."""
    artifact_generation: int
    value_revision: int
    continuity_epoch: int
    mandatory_guard_revision: int


@dataclass(frozen=True, slots=True)
class ArtifactBinding:
    artifact: str
    coordinates: OutputCoordinates


@dataclass(frozen=True, slots=True)
class ContinuityWitness:
    """Immutable reuse support, distinct from runtime execution evidence."""
    artifact: str
    previous_epoch: int
    epoch: int
    effective_dependencies: tuple[Dependency, ...]
    artifact_bindings: tuple[ArtifactBinding, ...]


class ValidityBasisKind(str, Enum):
    ORIGINAL_PUBLICATION = "original_publication"
    VALUE_CONTINUITY = "value_continuity"


@dataclass(frozen=True, slots=True)
class ValidityBasis:
    kind: ValidityBasisKind
    epoch: int | None = None


@dataclass(frozen=True, slots=True)
class CurrentValidity:
    """Current support and status alongside immutable original captured bindings."""
    captured_artifact_bindings: tuple[ArtifactBinding, ...]
    contract: TrustedOutputContract | None
    status: ArtifactStatus
    coordinates: OutputCoordinates
    basis: ValidityBasis
    original_snapshot_current: bool
    effective_dependencies: tuple[Dependency, ...]


class ReuseRejection(str, Enum):
    SUPERSEDED = "superseded"
    EXECUTION_NOT_ELIGIBLE = "execution_not_eligible"
    PREREQUISITE_NOT_READY = "prerequisite_not_ready"
    STRICT_DEPENDENCY_CHANGED = "strict_dependency_changed"
    UPSTREAM_UNRESOLVED = "upstream_unresolved"
    VALUE_CHANGED = "value_changed"
    MANDATORY_CONTROL_CHANGED = "mandatory_control_changed"
    MISSING_CONTRACT = "missing_contract"


class ReuseEligibilityKind(str, Enum):
    ALREADY_REUSABLE = "already_reusable"
    RECONCILIATION_ELIGIBLE = "reconciliation_eligible"
    INELIGIBLE = "ineligible"


@dataclass(frozen=True, slots=True)
class ReuseEligibility:
    kind: ReuseEligibilityKind
    reason: ReuseRejection | None = None


@dataclass(frozen=True, slots=True)
class ReuseAssessment:
    artifact: str
    context_validity: ContextValidity
    action: PlanAction
    eligibility: ReuseEligibility


class ReconciliationKind(str, Enum):
    UNCHANGED = "unchanged"
    RECONCILED = "reconciled"


@dataclass(frozen=True, slots=True)
class ReconciliationOutcome:
    kind: ReconciliationKind
    witness: ContinuityWitness | None = None


@dataclass(frozen=True, slots=True)
class EquivalenceStatistics:
    """Retained logical metadata; excludes allocator and Salsa memory overhead."""
    retained_witnesses: int
    retained_records: int
    captured_bindings: int
    guard_entries: int
    logical_metadata_bytes: int
    reclaimed_witnesses: int
