"""Framework-independent context coherence backed by the authoritative Rust core."""
from ._api import Coherence, ScopedContext
from ._models import (
    ContextContinuityChanged,
    DependencySemantics, TrustedOutputContract, EquivalenceLimits, OutputCoordinates, ArtifactBinding, ContinuityWitness, ValidityBasisKind, ValidityBasis, CurrentValidity, ReuseRejection, ReuseEligibilityKind, ReuseEligibility, ReuseAssessment, ReconciliationKind, ReconciliationOutcome, EquivalenceStatistics,
    AuthorityReadiness, AuthorityStatus, HistoricalArtifact, HistoricalAttempt, HistoricalAttemptState, StorageStatistics,
    IdentityKind, ReservedIdentity, RetentionPolicy, LifecycleConfig, EngineStatistics, LifecycleStatistics, CapacityUsage,
    BrokerAccess, ExecutionEvidenceProvenance, Artifact, ArtifactDependency, ArtifactRef, ArtifactStatus, ArtifactSuperseded,
    ComputationRecord, ContextValidity, CurrentArtifactStatus, Declaration, DeclarationSource,
    Dependency, DependencyAssurance, DependencyProvenance, DependencyRef, DependencyStrategy,
    ExecutionKind, InvalidationCause, InvalidationReason, Invocation, Observation,
    OutputSubmission, Plan, ExplanationBudget, ActionPlan, ActionPlanStep, PlanAction, PlanPolicy, PlanReason, PlanReasonKind, PlanStep,
    Prerequisite, ResourceChanged, ResourceDependency, ResourceRef, SupersededArtifactStatus,
    VersionChange,
)
from ._native import (
    EquivalenceError, EquivalenceDisabledError, InvalidContractError, UnsupportedEquivalenceLifecycleError, ReuseIneligibleError,
    persistence_available,
    AuthorityClosedError, ForkedAuthorityError, StorageError, StoreInUseError, UnsupportedStorageError, RecoveryRequiredError, InvalidReconciliationError, StorageCapacityError, StorageRolledBackError, AuthorityFaultedError, PersistenceUnavailableError,
    AbandonedAttemptError, InvalidIdentityError, CapacityExceededError,
    EvidenceAdmissionError, ExplanationBudgetExceededError, Co2Error, CycleError, DependencyNotAccessibleError, DuplicateArtifactError,
    DuplicateAttemptError, DuplicateDependencyError, DuplicateOutputError, EmptyIdentifierError,
    EngineInvariantError, ExecutionClassificationMismatchError, GenerationExhaustedError,
    LockPoisonedError, NoOutputsError, StaleDependencyError, SupersededAttemptError,
    UnexpectedDeclarationError, UnknownArtifactError, UnknownAttemptError, UnknownResourceError,
)

__all__ = [
    "ContextContinuityChanged",
    "DependencySemantics", "TrustedOutputContract", "EquivalenceLimits", "OutputCoordinates", "ArtifactBinding", "ContinuityWitness", "ValidityBasisKind", "ValidityBasis", "CurrentValidity", "ReuseRejection", "ReuseEligibilityKind", "ReuseEligibility", "ReuseAssessment", "ReconciliationKind", "ReconciliationOutcome", "EquivalenceStatistics", "EquivalenceError", "EquivalenceDisabledError", "InvalidContractError", "UnsupportedEquivalenceLifecycleError", "ReuseIneligibleError",
    "persistence_available",
    'AuthorityClosedError', 'ForkedAuthorityError', 'StorageError', 'StoreInUseError', 'UnsupportedStorageError', 'RecoveryRequiredError', 'InvalidReconciliationError', 'StorageCapacityError', 'StorageRolledBackError', 'AuthorityFaultedError', 'PersistenceUnavailableError', 'AuthorityReadiness', 'AuthorityStatus', 'HistoricalArtifact', 'HistoricalAttempt', 'HistoricalAttemptState', 'StorageStatistics',
    "IdentityKind", "ReservedIdentity", "RetentionPolicy", "LifecycleConfig", "EngineStatistics", "LifecycleStatistics", "CapacityUsage",
    "AbandonedAttemptError", "InvalidIdentityError", "CapacityExceededError",
    "BrokerAccess", "ExecutionEvidenceProvenance", "EvidenceAdmissionError", "Coherence", "ScopedContext", "Artifact", "ArtifactDependency", "ArtifactRef", "ArtifactStatus",
    "ArtifactSuperseded", "ComputationRecord", "ContextValidity", "CurrentArtifactStatus", "Declaration",
    "DeclarationSource", "Dependency", "DependencyAssurance", "DependencyProvenance", "DependencyRef",
    "DependencyStrategy", "ExecutionKind", "InvalidationCause", "InvalidationReason", "Invocation",
    "Observation", "OutputSubmission", "Plan", "ExplanationBudget", "ExplanationBudgetExceededError", "ActionPlan", "ActionPlanStep", "PlanAction", "PlanPolicy", "PlanReason", "PlanReasonKind",
    "PlanStep", "Prerequisite", "ResourceChanged", "ResourceDependency", "ResourceRef",
    "SupersededArtifactStatus", "VersionChange", "Co2Error", "CycleError", "DependencyNotAccessibleError",
    "DuplicateArtifactError", "DuplicateAttemptError", "DuplicateDependencyError", "DuplicateOutputError",
    "EmptyIdentifierError", "EngineInvariantError", "ExecutionClassificationMismatchError",
    "GenerationExhaustedError", "LockPoisonedError", "NoOutputsError", "StaleDependencyError",
    "SupersededAttemptError", "UnexpectedDeclarationError", "UnknownArtifactError", "UnknownAttemptError",
    "UnknownResourceError",
]
