"""Immutable public values exchanged with the Rust authority."""
from __future__ import annotations
from collections.abc import Mapping

from dataclasses import dataclass
from enum import Enum
from typing import TypeAlias


class DependencyStrategy(str, Enum):
    INVOCATION_LEVEL = "invocation_level"
    EXPLICIT_STRUCTURED = "explicit_structured"
    RUNTIME_ENFORCED = "runtime_enforced"


class ExecutionKind(str, Enum):
    UNKNOWN = "unknown"
    DETERMINISTIC = "deterministic"
    READ_ONLY_OBSERVATION = "read_only_observation"
    PROBABILISTIC_REASONING = "probabilistic_reasoning"
    SIDE_EFFECTING_OPERATION = "side_effecting_operation"
    IRREVERSIBLE_OPERATION = "irreversible_operation"
    HUMAN_DECISION = "human_decision"


class DeclarationSource(str, Enum):
    DEVELOPER = "developer"
    LLM = "llm"


class DependencyAssurance(str, Enum):
    INVOCATION_LEVEL = "invocation_level"
    DEVELOPER_DECLARED = "developer_declared"
    LLM_FALLBACK = "llm_fallback"
    MISSING_DECLARATION_FALLBACK = "missing_declaration_fallback"
    OBSERVED_OMISSION_FALLBACK = "observed_omission_fallback"
    RUNTIME_OBSERVED_FALLBACK = "runtime_observed_fallback"
    SCOPED_RUNTIME_ENFORCED = "scoped_runtime_enforced"


class VersionChange(str, Enum):
    REGISTERED = "registered"
    UNCHANGED = "unchanged"
    CHANGED = "changed"


class ContextValidity(str, Enum):
    VALID = "valid"
    STALE = "stale"


class PlanAction(str, Enum):
    REUSE = "reuse"
    REFRESH = "refresh"
    RECOMPUTE = "recompute"
    REVALIDATE = "revalidate"
    BLOCK = "block"
    ESCALATE = "escalate"


class PlanReasonKind(str, Enum):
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
    id: str


@dataclass(frozen=True, slots=True)
class ArtifactRef:
    id: str


DependencyRef: TypeAlias = ResourceRef | ArtifactRef


@dataclass(frozen=True, slots=True)
class Observation:
    resource: str
    version: str
    generation: int


@dataclass(frozen=True, slots=True)
class ResourceDependency:
    observation: Observation


@dataclass(frozen=True, slots=True)
class ArtifactDependency:
    id: str


Dependency: TypeAlias = ResourceDependency | ArtifactDependency


@dataclass(frozen=True, slots=True)
class Declaration:
    """Developer source asserts completeness; LLM source always falls back."""
    source: DeclarationSource
    dependencies: tuple[DependencyRef, ...]


@dataclass(frozen=True, slots=True)
class OutputSubmission:
    output: str
    artifact: str
    value: bytes
    declaration: Declaration | None = None


@dataclass(frozen=True, slots=True)
class Invocation:
    execution: ExecutionKind
    strategy: DependencyStrategy
    attempt: str
    computation: str
    dependencies: tuple[Dependency, ...]


@dataclass(frozen=True, slots=True)
class Artifact:
    output: str
    id: str
    computation: str
    attempt: str
    value: bytes


@dataclass(frozen=True, slots=True)
class BrokerAccess:
    phase: str
    dependency: DependencyRef


@dataclass(frozen=True, slots=True)
class ExecutionEvidenceProvenance:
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
    strategy: DependencyStrategy
    assurance: DependencyAssurance
    declaration: Declaration | None
    observed: tuple[DependencyRef, ...]
    effective: tuple[Dependency, ...]
    evidence: ExecutionEvidenceProvenance | None = None


@dataclass(frozen=True, slots=True)
class ComputationRecord:
    invocation: Invocation
    artifact: Artifact
    provenance: DependencyProvenance


@dataclass(frozen=True, slots=True)
class CurrentArtifactStatus:
    validity: ContextValidity


@dataclass(frozen=True, slots=True)
class SupersededArtifactStatus:
    current: str


ArtifactStatus: TypeAlias = CurrentArtifactStatus | SupersededArtifactStatus


@dataclass(frozen=True, slots=True)
class PlanPolicy:
    allow_probabilistic_recomputation: bool = False


@dataclass(frozen=True, slots=True)
class Prerequisite:
    computation: str
    output: str
    artifact: str
    action: PlanAction


@dataclass(frozen=True, slots=True)
class PlanReason:
    kind: PlanReasonKind
    prerequisite: Prerequisite | None = None


@dataclass(frozen=True, slots=True)
class ResourceChanged:
    observed: Observation
    current: Observation


@dataclass(frozen=True, slots=True)
class ArtifactSuperseded:
    artifact: str
    current: str


InvalidationReason: TypeAlias = ResourceChanged | ArtifactSuperseded


@dataclass(frozen=True, slots=True)
class InvalidationCause:
    path: tuple[str, ...]
    artifact_path: tuple[str, ...]
    reason: InvalidationReason


@dataclass(frozen=True, slots=True)
class PlanStep:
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
    steps: tuple[ActionPlanStep, ...]

@dataclass(frozen=True, slots=True)
class Plan:
    steps: tuple[PlanStep, ...]


class IdentityKind(str, Enum):
    ATTEMPT = "attempt"
    ARTIFACT = "artifact"
    EXECUTION = "execution"

@dataclass(frozen=True, slots=True)
class ReservedIdentity:
    kind: IdentityKind
    value: str

@dataclass(frozen=True, slots=True)
class RetentionPolicy:
    historical_artifacts: int = 0
    terminal_attempts: int = 0

@dataclass(frozen=True, slots=True)
class LifecycleConfig:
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
        from . import _native
        values = _native.bounded_lifecycle_config()
        values["retention"] = RetentionPolicy(*values["retention"])
        return cls(**values)

@dataclass(frozen=True, slots=True)
class EngineStatistics:
    resource_inputs: int
    node_inputs: int
    edges: int
    measured_struct_slots: int
    measured_memos: int
    measured_fields_and_metadata_bytes: int
    measured_pages: int

@dataclass(frozen=True, slots=True)
class CapacityUsage:
    retained: int
    limit: int | None

@dataclass(frozen=True, slots=True)
class LifecycleStatistics:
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
    READY = "ready"
    RECOVERY_REQUIRED = "recovery_required"
    FAULTED = "faulted"
    CLOSED = "closed"


@dataclass(frozen=True, slots=True)
class AuthorityStatus:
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
    PENDING = "pending"
    COMPLETED = "completed"
    FAILED = "failed"
    ABANDONED = "abandoned"
    UNKNOWN_OR_COLLECTED = "unknown_or_collected"


@dataclass(frozen=True, slots=True)
class HistoricalAttempt:
    state: HistoricalAttemptState
    retained_artifacts: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class StorageStatistics:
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
