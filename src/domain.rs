use std::fmt;

macro_rules! identity {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);
        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}
identity!(ResourceId);
identity!(ResourceVersion);
identity!(ComputationId);
identity!(AttemptId);
identity!(ArtifactId);
identity!(OutputId);

impl Default for OutputId {
    fn default() -> Self {
        Self("default".to_owned())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DependencyStrategy {
    #[default]
    InvocationLevel,
    ExplicitStructured,
    RuntimeEnforced,
}

/// Execution semantics are supplied by the host and fixed for a computation ID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExecutionKind {
    #[default]
    Unknown,
    Deterministic,
    ReadOnlyObservation,
    ProbabilisticReasoning,
    SideEffectingOperation,
    IrreversibleOperation,
    HumanDecision,
}

/// A narrow planner option. Enabling this does not execute or authorize work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlanPolicy {
    pub allow_probabilistic_recomputation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextValidity {
    Valid,
    Stale,
}

/// Historical artifacts remain addressable even after they are replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtifactStatus {
    Current(ContextValidity),
    Superseded { current: ArtifactId },
}

/// An input identity within the accessible snapshot of an invocation.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DependencyRef {
    Resource(ResourceId),
    Artifact(ArtifactId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclarationSource {
    Developer,
    Llm,
}

/// Developer declarations assert completeness and must come from trusted host code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub source: DeclarationSource,
    pub dependencies: Vec<DependencyRef>,
}

/// Why an output uses its effective dependency set. Fallbacks always retain the
/// entire host-supplied accessible invocation context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DependencyAssurance {
    InvocationLevel,
    DeveloperDeclared,
    LlmFallback,
    MissingDeclarationFallback,
    ObservedOmissionFallback,
    RuntimeObservedFallback,
    /// Complete mediation only within an enrolled locally trusted guest profile.
    ScopedRuntimeEnforced,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyProvenance {
    pub strategy: DependencyStrategy,
    pub assurance: DependencyAssurance,
    pub declaration: Option<Declaration>,
    pub observed: Vec<DependencyRef>,
    pub effective: Vec<Dependency>,
    pub evidence: Option<ExecutionEvidenceProvenance>,
}

/// Immutable verification scope; no provider/runtime-specific engine types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionEvidenceProvenance {
    pub provider: String,
    pub enrollment_generation: u64,
    pub profile: String,
    pub profile_version: String,
    pub execution: String,
    pub scope: String,
    pub mandatory: Vec<DependencyRef>,
    pub accesses: Vec<BrokerAccess>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerAccess {
    pub phase: String,
    pub dependency: DependencyRef,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionFailure {
    UnknownProvider,
    RevokedProvider,
    EnrollmentChanged,
    UnsupportedProfile,
    UnsupportedSpiVersion,
    InvalidEvidence,
    Replay,
    EvidenceRequired,
    AttemptFailed,
    ReservedControl,
    ExecutionNotReady,
    PublicationRejected,
}

/// One host-produced output. `output` is stable within its computation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputSubmission {
    pub output: OutputId,
    pub artifact: ArtifactId,
    pub value: Vec<u8>,
    pub declaration: Option<Declaration>,
}

/// An observation captured by the local authority at invocation start.
/// Generation distinguishes a return to a previously seen version (ABA).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    pub resource: ResourceId,
    pub version: ResourceVersion,
    pub generation: u64,
}

/// The complete accessible inputs supplied by the host for an invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dependency {
    Resource(Observation),
    Artifact(ArtifactId),
}

/// Snapshot returned at the start of externally executed work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub execution: ExecutionKind,
    pub strategy: DependencyStrategy,
    pub attempt: AttemptId,
    pub computation: ComputationId,
    pub dependencies: Vec<Dependency>,
}

/// Immutable host-supplied output. Bytes have no implicit equivalence policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    pub output: OutputId,
    pub id: ArtifactId,
    pub computation: ComputationId,
    pub attempt: AttemptId,
    pub value: Vec<u8>,
}

/// Immutable record of one successfully registered computation attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComputationRecord {
    pub provenance: DependencyProvenance,
    pub invocation: Invocation,
    pub artifact: Artifact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionChange {
    Registered,
    Unchanged,
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvalidationReason {
    #[cfg(feature = "dependency-equivalence")]
    ContextContinuityChanged {
        artifact: ArtifactId,
        observed_epoch: u64,
        current_epoch: u64,
    },
    ResourceChanged {
        observed: Observation,
        current: Observation,
    },
    ArtifactSuperseded {
        artifact: ArtifactId,
        current: ArtifactId,
    },
}

/// Computation path starts at the planned computation and ends at the cause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidationCause {
    pub path: Vec<ComputationId>,
    /// Artifact IDs along the path, including the stale input when superseded.
    pub artifact_path: Vec<ArtifactId>,
    pub reason: InvalidationReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanAction {
    Reuse,
    Refresh,
    Recompute,
    Revalidate,
    Block,
    Escalate,
}

/// Reasons are ordered and stable; stale causes are separately available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanReason {
    ContextValid,
    ContextStale,
    UnknownExecutionSemantics,
    DeterministicRecomputation,
    ObservationRefresh,
    ProbabilisticRecomputationPermitted,
    ProbabilisticRecomputationNotPermitted,
    SideEffectReplayBlocked,
    IrreversibleEscalationRequired,
    HumanRevalidationRequired,
    PrerequisiteNotReady {
        computation: ComputationId,
        output: OutputId,
        artifact: ArtifactId,
        action: PlanAction,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanStep {
    pub execution: ExecutionKind,
    pub validity: ContextValidity,
    pub reasons: Vec<PlanReason>,
    pub output: OutputId,
    pub assurance: DependencyAssurance,
    pub computation: ComputationId,
    pub artifact: ArtifactId,
    pub action: PlanAction,
    pub causes: Vec<InvalidationCause>,
}

/// Maximum conservatively accounted bytes of complete causal output.
/// Excludes authority state, action headers, traversal scratch and allocator/Python overhead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExplanationBudget {
    pub max_bytes: u64,
}
impl Default for ExplanationBudget {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024 * 1024,
        }
    }
}

/// Action-only snapshot; complete causes require detailed inspection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionPlanStep {
    pub execution: ExecutionKind,
    pub validity: ContextValidity,
    pub reasons: Vec<PlanReason>,
    pub output: OutputId,
    pub assurance: DependencyAssurance,
    pub computation: ComputationId,
    pub artifact: ArtifactId,
    pub action: PlanAction,
}
impl ActionPlanStep {
    pub(crate) fn detailed(self, causes: Vec<InvalidationCause>) -> PlanStep {
        PlanStep {
            execution: self.execution,
            validity: self.validity,
            reasons: self.reasons,
            output: self.output,
            assurance: self.assurance,
            computation: self.computation,
            artifact: self.artifact,
            action: self.action,
            causes,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionPlan {
    pub steps: Vec<ActionPlanStep>,
}

/// A deterministic snapshot, not permission to execute or reuse later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<PlanStep>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    EmptyIdentifier,
    AbandonedAttempt,
    InvalidIdentity,
    CapacityExceeded(String),
    UnknownResource(ResourceId),
    UnknownArtifact(ArtifactId),
    UnknownAttempt(AttemptId),
    DuplicateAttempt(AttemptId),
    DuplicateArtifact(ArtifactId),
    DuplicateDependency,
    DuplicateOutput(OutputId),
    NoOutputs,
    UnexpectedDeclaration,
    DependencyNotAccessible(DependencyRef),
    StaleDependency,
    SupersededAttempt,
    ExecutionClassificationMismatch {
        expected: ExecutionKind,
        actual: ExecutionKind,
    },
    Cycle,
    GenerationExhausted,
    LockPoisoned,
    AuthorityClosed,
    ForkedAuthority,
    #[cfg(feature = "persistence-sqlite")]
    StorageRolledBack,
    #[cfg(feature = "persistence-sqlite")]
    StorageError(String),
    #[cfg(feature = "persistence-sqlite")]
    StoreInUse,
    #[cfg(feature = "persistence-sqlite")]
    UnsupportedStorage(String),
    #[cfg(feature = "persistence-sqlite")]
    RecoveryRequired,
    #[cfg(feature = "persistence-sqlite")]
    InvalidReconciliation,
    #[cfg(feature = "persistence-sqlite")]
    StorageCapacity,
    #[cfg(feature = "persistence-sqlite")]
    AuthorityFaulted,
    EngineInvariant,
    ExplanationBudgetExceeded {
        max_bytes: u64,
    },
    Admission(AdmissionFailure),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::ExplanationBudgetExceeded { max_bytes } = self {
            write!(
                f,
                "Complete explanation exceeds {max_bytes} accounted bytes; use plan_actions() or an explicit larger ExplanationBudget. No partial explanation was returned."
            )
        } else {
            write!(f, "{self:?}")
        }
    }
}
impl std::error::Error for Error {}
