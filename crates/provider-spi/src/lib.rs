//! SPI 1.0: privileged trusted provider implementation contracts.
//!
//! Implementing this trait is part of the trusted computing base. It is NOT an
//! ordinary consumer callback API or a proof against a malicious implementation.
//! A provider advertises profiles; a separately reviewed owner installation must
//! approve them. Providers never choose a Co2 assurance or submit read manifests.
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiVersion {
    pub major: u16,
    pub minor: u16,
}
pub const SPI_VERSION: SpiVersion = SpiVersion { major: 1, minor: 0 };
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderIdentityV1 {
    pub implementation: String,
    pub version: String,
    pub spi: SpiVersion,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionProfileV1 {
    pub id: String,
    pub version: String,
    pub boundary: String,
    pub max_workload_bytes: usize,
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputIdentityV1 {
    Resource(String),
    Artifact(String),
}
/// Host-supplied source binding, copied into authority storage at capture.
/// This type is never exposed to untrusted workloads through ExecutionIntentV1.
#[derive(Clone, Debug)]
pub struct ResourceSnapshotV1 {
    pub resource: String,
    pub version: String,
    pub value: Vec<u8>,
}
/// Immutable intent. Input bytes are deliberately absent: only the broker can deliver them.
#[derive(Clone, Debug)]
pub struct ExecutionIntentV1 {
    pub spi: SpiVersion,
    pub provider: ProviderIdentityV1,
    pub enrollment: String,
    pub profile: ExecutionProfileV1,
    pub computation: String,
    pub attempt: String,
    pub execution: String,
    pub artifact: String,
    pub workload: Vec<u8>,
    pub grants: Vec<InputIdentityV1>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderError(pub String);
impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for ProviderError {}

/// Trusted mediator. Implementations must obtain every semantic input through
/// this interface, including init/teardown reads. No direct input-value accessor.
pub trait DependencyBrokerV1: Send + Sync {
    fn read(&self, handle: usize, phase: &str) -> Result<Vec<u8>, ProviderError>;
}
/// Successful output only: dependency/evidence/assurance flags are not accepted.
pub struct ExecutionOutputV1 {
    pub value: Vec<u8>,
}
/// Native trusted implementation, separately approved by the authority owner.
/// Must restrict untrusted workload access, validate profile/limits, prohibit
/// ambient semantic inputs and return only a successfully completed output.
/// Intent metadata must not become untracked guest inputs. This is a TCB contract,
/// not something Rust trait conformance can independently establish.
pub trait RuntimeEnforcementProviderV1: Send + Sync {
    fn identity(&self) -> ProviderIdentityV1;
    fn profiles(&self) -> Result<Vec<ExecutionProfileV1>, ProviderError>;
    fn validate(&self, profile: &ExecutionProfileV1, workload: &[u8]) -> Result<(), ProviderError>;
    fn execute(
        &self,
        intent: &ExecutionIntentV1,
        broker: std::sync::Arc<dyn DependencyBrokerV1>,
    ) -> Result<ExecutionOutputV1, ProviderError>;
}
