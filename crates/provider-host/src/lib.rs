//! Owner-controlled host side of SPI 1.0. Not part of the dependency engine.
//! No scheduler, callbacks from ordinary consumers, manifests or signature verifier.
use co2_core::{
    self as core,
    __provider_admission::{Enrollment, ExecutionRequest, InputSnapshot, PreparedExecution},
};
use co2_provider_spi::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, RwLock};

#[derive(Debug)]
pub enum HostError {
    Domain(core::Error),
    Provider(ProviderError),
}
impl From<core::Error> for HostError {
    fn from(e: core::Error) -> Self {
        Self::Domain(e)
    }
}
impl From<ProviderError> for HostError {
    fn from(e: ProviderError) -> Self {
        Self::Provider(e)
    }
}
fn invalid(f: core::AdmissionFailure) -> HostError {
    core::Error::Admission(f).into()
}

/// Authority-owner review of an exact profile specification. There is no assurance
/// field: admission classification remains fixed in Co2. Construct only in trusted
/// native installation code after independently validating the actual boundary.
#[derive(Clone)]
pub struct ProfileReviewV1 {
    pub profile: ExecutionProfileV1,
    pub validation_reference: String,
}
#[derive(Clone)]
pub struct ReviewedInstallationV1 {
    implementation: Arc<dyn RuntimeEnforcementProviderV1>,
    identity: ProviderIdentityV1,
    reviews: BTreeMap<String, ProfileReviewV1>,
}
impl ReviewedInstallationV1 {
    /// PRIVILEGED owner/installer operation, not an ordinary untrusted input API.
    /// Review records describe trust; neither their strings nor this constructor
    /// establish mediation by themselves. Dishonest installers/providers are outside scope.
    pub fn install(
        implementation: Arc<dyn RuntimeEnforcementProviderV1>,
        reviews: Vec<ProfileReviewV1>,
    ) -> Result<Self, HostError> {
        let identity = implementation.identity();
        if identity.implementation.is_empty() || identity.version.is_empty() {
            return Err(invalid(core::AdmissionFailure::InvalidEvidence));
        }
        if identity.spi != SPI_VERSION {
            return Err(invalid(core::AdmissionFailure::UnsupportedSpiVersion));
        }
        let offered = implementation.profiles()?;
        let mut approved = BTreeMap::new();
        for review in reviews {
            if review.profile.id.is_empty()
                || review.profile.version.is_empty()
                || review.profile.boundary.is_empty()
                || review.validation_reference.is_empty()
                || !offered.contains(&review.profile)
                || approved.insert(review.profile.id.clone(), review).is_some()
            {
                return Err(invalid(core::AdmissionFailure::UnsupportedProfile));
            }
        }
        if approved.is_empty() {
            return Err(invalid(core::AdmissionFailure::UnsupportedProfile));
        }
        Ok(Self {
            implementation,
            identity,
            reviews: approved,
        })
    }
    pub fn identity(&self) -> &ProviderIdentityV1 {
        &self.identity
    }
    pub fn profiles(&self) -> Vec<String> {
        self.reviews.keys().cloned().collect()
    }
}
#[derive(Clone)]
pub struct ProviderAuthorityV1 {
    core: Arc<core::Coherence>,
    registry: Arc<RwLock<BTreeMap<String, EnrolledProviderV1>>>,
}
impl ProviderAuthorityV1 {
    pub fn new(core: Arc<core::Coherence>) -> Self {
        Self {
            core,
            registry: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }
    pub fn enroll(
        &self,
        installation: ReviewedInstallationV1,
        name: String,
        configuration: String,
        profiles: Vec<String>,
    ) -> Result<EnrolledProviderV1, HostError> {
        self.core.check_runtime_admin_access()?;
        let offered = installation.implementation.profiles()?;
        if installation.implementation.identity() != installation.identity {
            return Err(invalid(core::AdmissionFailure::InvalidEvidence));
        }
        let mut versions = BTreeMap::new();
        let mut approved = BTreeMap::new();
        for id in profiles {
            let review = installation
                .reviews
                .get(&id)
                .ok_or_else(|| invalid(core::AdmissionFailure::UnsupportedProfile))?;
            if !offered.contains(&review.profile) {
                return Err(invalid(core::AdmissionFailure::UnsupportedProfile));
            }
            // Bind implementation/SPI/review and exact profile metadata to its authority control.
            let version = format!(
                "spi1.0:{:?}:{:?}:{}",
                installation.identity, review.profile, review.validation_reference
            );
            if versions.insert(id.clone(), version).is_some() {
                return Err(core::Error::DuplicateDependency.into());
            }
            approved.insert(id, review.profile.clone());
        }
        let mut registry = self
            .registry
            .write()
            .map_err(|_| core::Error::LockPoisoned)?;
        let enrollment = self
            .core
            .enroll_local(name.clone(), configuration, versions)?;
        let provider = EnrolledProviderV1 {
            core: self.core.clone(),
            enrollment,
            installation,
            profiles: approved,
        };
        registry.insert(name, provider.clone());
        Ok(provider)
    }
    pub fn provider(&self, name: &str) -> Result<EnrolledProviderV1, HostError> {
        let current = self.core.local_enrollment(name)?;
        let registry = self
            .registry
            .read()
            .map_err(|_| core::Error::LockPoisoned)?;
        let p = registry
            .get(name)
            .ok_or_else(|| invalid(core::AdmissionFailure::UnknownProvider))?;
        if p.enrollment != current {
            return Err(invalid(core::AdmissionFailure::EnrollmentChanged));
        }
        Ok(p.clone())
    }
    pub fn revoke(&self, name: &str) -> Result<(), HostError> {
        self.core.revoke_local(name)?;
        Ok(())
    }
    pub fn admit(
        &self,
        run: &PreparedRunV1,
        evidence: &VerifiedExecutionV1,
    ) -> Result<core::ComputationRecord, HostError> {
        self.core.check_runtime_access()?;
        if run.key != evidence.key {
            return Err(invalid(core::AdmissionFailure::InvalidEvidence));
        }
        Ok(self.core.admit_local(&evidence.key)?)
    }
}
#[derive(Clone)]
pub struct EnrolledProviderV1 {
    core: Arc<core::Coherence>,
    enrollment: Enrollment,
    installation: ReviewedInstallationV1,
    profiles: BTreeMap<String, ExecutionProfileV1>,
}
#[derive(Clone)]
pub struct PreparedRunV1 {
    owner: Arc<core::Coherence>,
    key: PreparedExecution,
    enrollment: Enrollment,
    intent: ExecutionIntentV1,
}
impl PreparedRunV1 {
    pub fn attempt(&self) -> &str {
        self.key.attempt().as_str()
    }
    pub fn execution(&self) -> &str {
        self.key.execution()
    }
    pub fn artifact(&self) -> &str {
        &self.intent.artifact
    }
}
#[derive(Clone)]
pub struct VerifiedExecutionV1 {
    key: PreparedExecution,
    output: Vec<u8>,
}
impl VerifiedExecutionV1 {
    pub fn output(&self) -> &[u8] {
        &self.output
    }
}
pub struct PrepareRequestV1 {
    pub computation: String,
    pub attempt: String,
    pub execution: String,
    pub artifact: String,
    pub profile: String,
    pub workload: Vec<u8>,
    pub resources: Vec<ResourceSnapshotV1>,
    pub artifacts: Vec<String>,
}
fn binding(
    enrollment: &str,
    identity: &ProviderIdentityV1,
    profile: &ExecutionProfileV1,
    workload: &[u8],
    grants: &[InputIdentityV1],
) -> Vec<u8> {
    let mut result = Vec::new();
    fn frame(out: &mut Vec<u8>, bytes: &[u8]) {
        out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    for text in [
        "spi1.0",
        enrollment,
        identity.implementation.as_str(),
        identity.version.as_str(),
        profile.id.as_str(),
        profile.version.as_str(),
        profile.boundary.as_str(),
    ] {
        frame(&mut result, text.as_bytes());
    }
    for limit in [
        profile.max_workload_bytes,
        profile.max_input_bytes,
        profile.max_output_bytes,
    ] {
        result.extend_from_slice(&(limit as u64).to_le_bytes());
    }
    frame(&mut result, workload);
    result.extend_from_slice(&(grants.len() as u64).to_le_bytes());
    for grant in grants {
        match grant {
            InputIdentityV1::Resource(id) => {
                result.push(0);
                frame(&mut result, id.as_bytes());
            }
            InputIdentityV1::Artifact(id) => {
                result.push(1);
                frame(&mut result, id.as_bytes());
            }
        }
    }
    result
}
impl EnrolledProviderV1 {
    pub fn new_identity(&self, kind: core::IdentityKind) -> Result<String, HostError> {
        Ok(self.core.new_identity(kind)?)
    }
    pub fn new_identities(
        &self,
        kinds: &[core::IdentityKind],
    ) -> Result<Vec<core::ReservedIdentity>, HostError> {
        Ok(self.core.new_identities(kinds)?)
    }
    pub fn discard_identity(&self, kind: core::IdentityKind, id: &str) -> Result<(), HostError> {
        Ok(self.core.discard_identity(kind, id)?)
    }

    pub fn implementation(&self) -> &str {
        &self.installation.identity.implementation
    }
    fn profile(&self, id: &str) -> Result<ExecutionProfileV1, HostError> {
        let p = self
            .profiles
            .get(id)
            .ok_or_else(|| invalid(core::AdmissionFailure::UnsupportedProfile))?;
        if self.installation.implementation.identity() != self.installation.identity
            || !self.installation.implementation.profiles()?.contains(p)
        {
            return Err(invalid(core::AdmissionFailure::UnsupportedProfile));
        }
        Ok(p.clone())
    }
    pub fn configure(
        &self,
        computation: &str,
        profile: &str,
        workload: &[u8],
        grants: Vec<InputIdentityV1>,
    ) -> Result<(), HostError> {
        self.core.check_runtime_access()?;
        let p = self.profile(profile)?;
        self.installation.implementation.validate(&p, workload)?;
        self.core.configure_workload_binding(
            &self.enrollment,
            &computation.into(),
            binding(
                self.enrollment.provider(),
                &self.installation.identity,
                &p,
                workload,
                &grants,
            ),
        )?;
        Ok(())
    }
    pub fn prepare(&self, request: PrepareRequestV1) -> Result<PreparedRunV1, HostError> {
        self.core.check_runtime_access()?;
        let profile = self.profile(&request.profile)?;
        self.installation
            .implementation
            .validate(&profile, &request.workload)?;
        if request.workload.len() > profile.max_workload_bytes
            || request
                .resources
                .iter()
                .any(|g| g.value.len() > profile.max_input_bytes)
        {
            return Err(ProviderError("profile input/workload limit".into()).into());
        }
        for id in &request.artifacts {
            if self.core.record(&id.as_str().into())?.artifact.value.len() > profile.max_input_bytes
            {
                return Err(ProviderError("artifact input limit".into()).into());
            }
        }
        let grants = request
            .resources
            .iter()
            .map(|g| InputIdentityV1::Resource(g.resource.as_str().into()))
            .chain(
                request
                    .artifacts
                    .iter()
                    .map(|a| InputIdentityV1::Artifact(a.as_str().into())),
            )
            .collect::<Vec<_>>();
        let identity = binding(
            self.enrollment.provider(),
            &self.installation.identity,
            &profile,
            &request.workload,
            &grants,
        );
        let key = self.core.prepare_local(
            &self.enrollment,
            ExecutionRequest {
                attempt: request.attempt.clone().into(),
                computation: request.computation.clone().into(),
                execution: request.execution.clone(),
                artifact: request.artifact.clone().into(),
                profile: request.profile,
                workload_binding: identity,
                resources: request
                    .resources
                    .into_iter()
                    .map(|s| InputSnapshot {
                        resource: s.resource.into(),
                        version: s.version.into(),
                        value: s.value,
                    })
                    .collect(),
                artifacts: request.artifacts.into_iter().map(Into::into).collect(),
            },
        )?;
        let intent = ExecutionIntentV1 {
            spi: SPI_VERSION,
            provider: self.installation.identity.clone(),
            enrollment: self.enrollment.provider().to_owned(),
            profile,
            computation: request.computation,
            attempt: request.attempt,
            execution: request.execution,
            artifact: request.artifact,
            workload: request.workload,
            grants,
        };
        Ok(PreparedRunV1 {
            owner: self.core.clone(),
            key,
            enrollment: self.enrollment.clone(),
            intent,
        })
    }
    pub fn execute(&self, run: &PreparedRunV1) -> Result<VerifiedExecutionV1, HostError> {
        self.core.check_runtime_access()?;
        if self.enrollment != run.enrollment {
            return Err(invalid(core::AdmissionFailure::InvalidEvidence));
        }
        if self.profile(&run.intent.profile.id)? != run.intent.profile {
            return Err(invalid(core::AdmissionFailure::UnsupportedProfile));
        }
        self.core.start_local(&run.key)?;
        let broker = Arc::new(AuthorityBroker {
            core: run.owner.clone(),
            key: run.key.clone(),
            gate: Mutex::new(BrokerGate {
                closed: false,
                failure: None,
            }),
        });
        let result = (|| {
            let output = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.installation
                    .implementation
                    .execute(&run.intent, broker.clone())
            }))
            .unwrap_or_else(|_| Err(ProviderError("provider execution panicked".into())));
            // A provider may not catch and hide a denied/stale broker read.
            if let Some(error) = broker.close()? {
                return Err(error.into());
            }
            let output = output?;
            if output.value.len() > run.intent.profile.max_output_bytes {
                return Err(ProviderError("profile output limit".into()).into());
            }
            self.core.seal_local(&run.key, output.value.clone())?;
            Ok(VerifiedExecutionV1 {
                key: run.key.clone(),
                output: output.value,
            })
        })();
        if result.is_err()
            && let Err(error) = self.core.fail_local(&run.key)
        {
            // A concurrent terminal transition/collection can already have
            // fenced this run. Other failures (including storage/poisoning)
            // must be visible: the failure transition was not acknowledged.
            match error {
                core::Error::Admission(
                    core::AdmissionFailure::Replay
                    | core::AdmissionFailure::InvalidEvidence
                    | core::AdmissionFailure::AttemptFailed,
                ) => (),
                other => return Err(other.into()),
            }
        }
        result
    }
}
struct BrokerGate {
    closed: bool,
    failure: Option<core::Error>,
}
struct AuthorityBroker {
    core: Arc<core::Coherence>,
    key: PreparedExecution,
    gate: Mutex<BrokerGate>,
}
impl AuthorityBroker {
    fn close(&self) -> Result<Option<core::Error>, HostError> {
        let mut gate = self.gate.lock().map_err(|_| core::Error::LockPoisoned)?;
        gate.closed = true;
        Ok(gate.failure.clone())
    }
}
impl DependencyBrokerV1 for AuthorityBroker {
    fn read(&self, handle: usize, phase: &str) -> Result<Vec<u8>, ProviderError> {
        let mut gate = self
            .gate
            .lock()
            .map_err(|_| ProviderError("broker lock poisoned".into()))?;
        if gate.closed {
            return Err(ProviderError("execution broker closed".into()));
        }
        match self.core.read_local(&self.key, handle, phase) {
            Ok(value) => Ok(value),
            Err(e) => {
                gate.failure = Some(e.clone());
                Err(ProviderError(format!("{e}")))
            }
        }
    }
}
