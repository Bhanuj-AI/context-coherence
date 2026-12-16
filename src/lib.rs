//! Framework-independent coherence, with default memory and optional local durable authorities.
//!
//! The host supplies every accessible input, registers every resource update,
//! and owns execution. This crate does not discover external changes or execute
//! plans. See the repository architecture for the exact consistency boundary.

mod domain;
#[cfg(feature = "dependency-equivalence")]
pub mod equivalence;
mod graph;
mod lifecycle;
#[cfg(feature = "persistence-sqlite")]
mod persistence;
pub use lifecycle::{
    CapacityUsage, EngineStatistics, IdentityKind, LifecycleConfig, LifecycleStatistics,
    ReservedIdentity, RetentionPolicy,
};
mod engine;
#[path = "provider_admission.rs"]
#[cfg_attr(not(feature = "provider-admission"), allow(dead_code))]
mod local_admission;
mod store;
/// Feature-gated implementation glue for the fixed native bridge. Not a stable SPI.
#[cfg(feature = "provider-admission")]
#[doc(hidden)]
pub mod __provider_admission {
    pub use crate::local_admission::{
        Enrollment, ExecutionRequest, InputSnapshot, PreparedExecution,
    };
}

pub use domain::{
    ActionPlan, ActionPlanStep, AdmissionFailure, Artifact, ArtifactId, ArtifactStatus, AttemptId,
    BrokerAccess, ComputationId, ComputationRecord, ContextValidity, Declaration,
    DeclarationSource, Dependency, DependencyAssurance, DependencyProvenance, DependencyRef,
    DependencyStrategy, Error, ExecutionEvidenceProvenance, ExecutionKind, ExplanationBudget,
    InvalidationCause, InvalidationReason, Invocation, Observation, OutputId, OutputSubmission,
    Plan, PlanAction, PlanPolicy, PlanReason, PlanStep, ResourceId, ResourceVersion, VersionChange,
};
pub use store::{Coherence, ScopedContext};

/// Compatibility alias for the internal bridge, not an extension SPI.
#[cfg(feature = "native-local-admission")]
#[doc(hidden)]
pub use __provider_admission as __local_admission;

/// Privileged native validation helpers, never forwarded by the Python SDK.
#[cfg(feature = "durable-authority-tests")]
#[doc(hidden)]
pub mod __durable_tests {
    use super::*;
    pub fn fresh(path: &std::path::Path, config: LifecycleConfig) -> Result<Coherence, Error> {
        crate::persistence::driver::fresh(path, config)
    }
    /// Bounded telemetry for isolated native qualification, not authoritative state.
    pub type DurableSamples = (u64, u64, Vec<(u64, u64, u64, usize)>);
    pub fn durable_samples(core: &Coherence) -> Result<DurableSamples, Error> {
        let s = core.lock()?;
        let d = s.durable.as_ref().ok_or(Error::EngineInvariant)?;
        Ok((
            d.transactions,
            d.logical_bytes,
            d.samples
                .iter()
                .filter(|v| v.committed)
                .map(|v| {
                    (
                        v.transaction_ns,
                        v.commit_ns,
                        v.mutex_ns,
                        v.logical_write_bytes,
                    )
                })
                .collect(),
        ))
    }
    /// Transient TEMP-trigger injection for the private native validation crate.
    pub fn reject_writes_for_test(core: &Coherence) -> Result<(), Error> {
        let s = core.lock()?;
        s.durable.as_ref().ok_or(Error::EngineInvariant)?.sqlite.raw().execute_batch("CREATE TEMP TRIGGER test_write_failure BEFORE INSERT ON main.foundation_sections BEGIN SELECT RAISE(ABORT,'private native host failure'); END").map_err(|_|Error::EngineInvariant)
    }
    pub fn revision(core: &Coherence) -> Result<u64, Error> {
        Ok(core
            .lock()?
            .durable
            .as_ref()
            .ok_or(Error::EngineInvariant)?
            .image
            .identity
            .revision)
    }
}

#[cfg(feature = "persistence-sqlite")]
pub use persistence::recovery::{
    AuthorityReadiness, AuthorityStatus, HistoricalArtifact, HistoricalAttempt,
    HistoricalAttemptState, StorageStatistics,
};

#[cfg(test)]
mod native_bench;
