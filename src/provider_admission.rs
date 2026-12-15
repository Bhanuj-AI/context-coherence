//! Authority-side provider-neutral admission port; execution is owned by provider-host.
//! These entry points are trusted native integration code, never Python manifest APIs.
use crate::domain::*;
use crate::engine::DependencyEngine;
use crate::lifecycle::{IdentityKind, ref_bytes};
use crate::store::{Attempt, State};
#[cfg(feature = "provider-admission")]
use crate::store::{Coherence, dep_ref};
use std::collections::BTreeMap;
#[cfg(feature = "provider-admission")]
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_AUTHORITY: AtomicU64 = AtomicU64::new(1);
fn reject(reason: AdmissionFailure) -> Error {
    Error::Admission(reason)
}
fn control(kind: &str, id: &str) -> ResourceId {
    format!("\0co2-control:{kind}:{}:{id}", id.len()).into()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enrollment {
    #[cfg(feature = "persistence-sqlite")]
    incarnation: Option<([u8; 16], u64)>,
    authority: u64,
    provider: String,
    generation: u64,
}
impl Enrollment {
    pub fn provider(&self) -> &str {
        &self.provider
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedExecution {
    #[cfg(feature = "persistence-sqlite")]
    incarnation: Option<([u8; 16], u64)>,
    authority: u64,
    attempt: AttemptId,
    execution: String,
}
impl PreparedExecution {
    pub fn attempt(&self) -> &AttemptId {
        &self.attempt
    }
    pub fn execution(&self) -> &str {
        &self.execution
    }
}

#[derive(Clone, Debug)]
pub struct InputSnapshot {
    pub resource: ResourceId,
    pub version: ResourceVersion,
    pub value: Vec<u8>,
}

/// Internal trusted-embedding input. Not accepted as verified evidence.
pub struct ExecutionRequest {
    pub attempt: AttemptId,
    pub computation: ComputationId,
    pub execution: String,
    pub artifact: ArtifactId,
    pub profile: String,
    pub workload_binding: Vec<u8>,
    pub resources: Vec<InputSnapshot>,
    pub artifacts: Vec<ArtifactId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RequiredAdmission {
    enrollment: Enrollment,
    profile: String,
    profile_version: String,
    key: PreparedExecution,
    mandatory: Vec<DependencyRef>,
}
impl RequiredAdmission {
    pub(crate) fn logical_bytes(&self) -> usize {
        self.enrollment.provider.len()
            + self.profile.len()
            + self.profile_version.len()
            + self.key.attempt.as_str().len()
            + self.key.execution.len()
            + self.mandatory.iter().map(ref_bytes).sum::<usize>()
    }
}

#[derive(Clone)]
pub(crate) struct Provider {
    pub(crate) generation: u64,
    pub(crate) active: bool,
    pub(crate) profiles: BTreeMap<String, String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunStatus {
    Prepared,
    Running,
    Verified,
    Admitted,
    Failed,
}
#[derive(Clone)]
struct Run {
    required: RequiredAdmission,
    grants: Vec<(DependencyRef, Vec<u8>)>,
    artifact: ArtifactId,
    status: RunStatus,
    accesses: Vec<BrokerAccess>,
    output: Option<Vec<u8>>,
}
#[derive(Clone)]
pub(crate) struct AdmissionState {
    #[cfg(feature = "persistence-sqlite")]
    pub(crate) incarnation: Option<([u8; 16], u64)>,
    pub(crate) authority: u64,
    pub(crate) providers: BTreeMap<String, Provider>,
    runs: BTreeMap<String, Run>,
    #[cfg(feature = "persistence-sqlite")]
    pub(crate) history_journal: BTreeMap<String, crate::persistence::model::ExecutionImage>,
    pub(crate) workloads: BTreeMap<ComputationId, (Vec<u8>, u64)>,
    pub(crate) next_workload: u64,
}
impl Default for AdmissionState {
    fn default() -> Self {
        #[allow(deprecated)] // fetch_update is available at the declared Rust 1.95 MSRV.
        let authority = NEXT_AUTHORITY
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .expect("authority identities exhausted");
        assert!(authority != 0, "authority identities exhausted");
        Self {
            #[cfg(feature = "persistence-sqlite")]
            incarnation: None,
            authority,
            providers: BTreeMap::new(),
            runs: BTreeMap::new(),
            #[cfg(feature = "persistence-sqlite")]
            history_journal: BTreeMap::new(),
            workloads: BTreeMap::new(),
            next_workload: 0,
        }
    }
}

impl AdmissionState {
    fn run_count(&self) -> usize {
        let count = self.runs.len();
        #[cfg(feature = "persistence-sqlite")]
        {
            count + self.history_journal.len()
        }
        #[cfg(not(feature = "persistence-sqlite"))]
        {
            count
        }
    }
    #[cfg(feature = "persistence-sqlite")]
    pub(crate) fn journal(&self) -> BTreeMap<String, crate::persistence::model::ExecutionImage> {
        use crate::persistence::model::{ExecutionImage, ExecutionPhase};
        self.history_journal
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .chain(self.runs.iter().map(|(id, run)| {
                (
                    id.clone(),
                    ExecutionImage {
                        attempt: run.required.key.attempt.clone(),
                        artifact: run.artifact.clone(),
                        provider: run.required.enrollment.provider.clone(),
                        enrollment_generation: run.required.enrollment.generation,
                        profile: run.required.profile.clone(),
                        profile_version: run.required.profile_version.clone(),
                        phase: match run.status {
                            RunStatus::Prepared => ExecutionPhase::Prepared,
                            RunStatus::Running => ExecutionPhase::Running,
                            RunStatus::Verified => ExecutionPhase::Verified,
                            RunStatus::Admitted => ExecutionPhase::Admitted,
                            RunStatus::Failed => ExecutionPhase::Failed,
                        },
                    },
                )
            }))
            .collect()
    }
    pub(crate) fn abandon_attempt(&mut self, attempt: &AttemptId) -> Vec<ArtifactId> {
        let mut artifacts = Vec::new();
        for run in self.runs.values_mut() {
            if &run.required.key.attempt == attempt
                && !matches!(run.status, RunStatus::Admitted | RunStatus::Failed)
            {
                run.status = RunStatus::Failed;
                artifacts.push(run.artifact.clone());
            }
        }
        artifacts
    }
    pub(crate) fn reclaim_runs(&mut self) -> usize {
        let old = self.runs.len();
        #[cfg(feature = "persistence-sqlite")]
        let old = old + self.history_journal.len();
        #[cfg(feature = "persistence-sqlite")]
        self.history_journal.clear();
        self.runs
            .retain(|_, r| !matches!(r.status, RunStatus::Admitted | RunStatus::Failed));
        old - self.runs.len()
    }
    pub(crate) fn statistics(&self) -> (usize, usize, usize, usize, usize, usize, usize) {
        let active = self
            .runs
            .values()
            .filter(|r| !matches!(r.status, RunStatus::Admitted | RunStatus::Failed))
            .count();
        let providers = self.providers.values().filter(|p| p.active).count();
        let bytes = self
            .providers
            .iter()
            .map(|(id, p)| {
                id.len()
                    + p.profiles
                        .iter()
                        .map(|(k, v)| k.len() + v.len())
                        .sum::<usize>()
            })
            .sum::<usize>()
            + self
                .workloads
                .iter()
                .map(|(c, (b, _))| c.as_str().len() + b.len())
                .sum::<usize>()
            + self
                .runs
                .iter()
                .map(|(id, r)| {
                    id.len()
                        + r.required.enrollment.provider.len()
                        + r.required.profile.len()
                        + r.required.profile_version.len()
                        + r.required.key.attempt.as_str().len()
                        + r.required.key.execution.len()
                        + r.artifact.as_str().len()
                        + r.grants
                            .iter()
                            .map(|(k, v)| ref_bytes(k) + v.len())
                            .sum::<usize>()
                        + r.accesses
                            .iter()
                            .map(|a| a.phase.len() + ref_bytes(&a.dependency))
                            .sum::<usize>()
                        + r.output.as_ref().map_or(0, |b| b.len())
                        + r.required.mandatory.iter().map(ref_bytes).sum::<usize>()
                })
                .sum::<usize>();
        #[cfg(feature = "persistence-sqlite")]
        let bytes = bytes
            + self
                .history_journal
                .iter()
                .map(|(id, e)| {
                    id.len()
                        + e.attempt.as_str().len()
                        + e.artifact.as_str().len()
                        + e.provider.len()
                        + e.profile.len()
                        + e.profile_version.len()
                })
                .sum::<usize>();
        (
            self.run_count(),
            active,
            providers,
            self.providers.len() - providers,
            self.workloads.len(),
            bytes,
            self.runs.values().filter(|r| r.output.is_some()).count(),
        )
    }
}

impl<E: DependencyEngine> State<E> {
    fn enrolled(&self, enrollment: &Enrollment, profile: Option<&str>) -> Result<&Provider, Error> {
        if enrollment.authority != self.admission.authority {
            return Err(reject(AdmissionFailure::InvalidEvidence));
        }
        #[cfg(feature = "persistence-sqlite")]
        if enrollment.incarnation != self.admission.incarnation {
            return Err(reject(AdmissionFailure::InvalidEvidence));
        }
        let p = self
            .admission
            .providers
            .get(&enrollment.provider)
            .ok_or(reject(AdmissionFailure::UnknownProvider))?;
        if !p.active {
            return Err(reject(AdmissionFailure::RevokedProvider));
        }
        if p.generation != enrollment.generation {
            return Err(reject(AdmissionFailure::EnrollmentChanged));
        }
        if profile.is_some_and(|id| !p.profiles.contains_key(id)) {
            return Err(reject(AdmissionFailure::UnsupportedProfile));
        }
        Ok(p)
    }
    fn local_run(&self, key: &PreparedExecution) -> Result<&Run, Error> {
        if key.authority != self.admission.authority {
            return Err(reject(AdmissionFailure::InvalidEvidence));
        }
        #[cfg(feature = "persistence-sqlite")]
        if key.incarnation != self.admission.incarnation {
            return Err(reject(AdmissionFailure::InvalidEvidence));
        }
        let run = self.admission.runs.get(&key.execution).ok_or_else(|| {
            reject(
                if self.lifecycle.was_consumed(
                    self.admission.authority,
                    IdentityKind::Execution,
                    &key.execution,
                ) {
                    AdmissionFailure::Replay
                } else {
                    AdmissionFailure::InvalidEvidence
                },
            )
        })?;
        if run.required.key != *key {
            return Err(reject(AdmissionFailure::InvalidEvidence));
        }
        Ok(run)
    }
    fn workload_version(
        &mut self,
        computation: &ComputationId,
        binding: Vec<u8>,
    ) -> Result<ResourceVersion, Error> {
        // Full-byte equality: no hash collision, runtime codec or provider-specific identity logic.
        self.lifecycle.text(computation.as_str())?;
        self.lifecycle.check(
            "workload_bytes",
            0,
            binding.len(),
            self.lifecycle.config.max_workload_bytes,
        )?;
        self.lifecycle.check(
            "workloads",
            self.admission.workloads.len(),
            usize::from(!self.admission.workloads.contains_key(computation)),
            self.lifecycle.config.max_computations,
        )?;
        let revision = match self.admission.workloads.get(computation) {
            Some((previous, revision)) if *previous == binding => *revision,
            _ => {
                let n = self
                    .admission
                    .next_workload
                    .checked_add(1)
                    .ok_or(Error::GenerationExhausted)?;
                self.admission.next_workload = n;
                self.admission
                    .workloads
                    .insert(computation.clone(), (binding, n));
                n
            }
        };
        Ok(format!("opaque-workload:{revision}").into())
    }
    fn fail_run(&mut self, key: &PreparedExecution) {
        if let Some(run) = self.admission.runs.get_mut(&key.execution) {
            run.status = RunStatus::Failed;
            self.lifecycle.burn_if_reserved(
                self.admission.authority,
                IdentityKind::Artifact,
                run.artifact.as_str(),
            );
            self.attempts.insert(key.attempt.clone(), Attempt::Failed);
        }
    }
}

#[cfg(feature = "provider-admission")]
impl Coherence {
    /// Administrative trust operation, called only by privileged trusted provider-host code.
    #[doc(hidden)]
    pub fn enroll_local(
        &self,
        provider: String,
        configuration: String,
        profiles: BTreeMap<String, String>,
    ) -> Result<Enrollment, Error> {
        self.mutate_admin(|s| {
            #[cfg(feature = "persistence-sqlite")]
            s.recovery.provider_decision(&provider)?;
            if provider.is_empty()
                || configuration.is_empty()
                || profiles.is_empty()
                || profiles.iter().any(|(k, v)| k.is_empty() || v.is_empty())
            {
                return Err(Error::EmptyIdentifier);
            }
            s.lifecycle.text(&provider)?;
            s.lifecycle.text(&configuration)?;
            s.lifecycle.check(
                "profiles",
                0,
                profiles.len(),
                s.lifecycle.config.max_profiles,
            )?;
            s.lifecycle.check(
                "providers",
                s.admission.providers.len(),
                usize::from(!s.admission.providers.contains_key(&provider)),
                s.lifecycle.config.max_providers,
            )?;
            let generation = s.admission.providers.get(&provider).map_or(Ok(1), |p| {
                p.generation
                    .checked_add(1)
                    .ok_or(Error::GenerationExhausted)
            })?;
            // Preflight every generation increment before changing controls or enrollment.
            let mut updates = vec![(
                control("provider", &provider),
                format!("{generation}:{configuration}"),
            )];
            for (id, version) in &profiles {
                updates.push((
                    control("profile", &format!("{}:{provider}:{id}", provider.len())),
                    format!("{generation}:{version}"),
                ));
            }
            let new_resources = updates
                .iter()
                .filter(|(id, _)| !s.resources.contains_key(id))
                .count();
            s.lifecycle.check(
                "resources",
                s.resources.len(),
                new_resources,
                s.lifecycle.config.max_resources,
            )?;
            for (id, version) in &updates {
                s.lifecycle.text(id.as_str())?;
                s.lifecycle.text(version)?;
            }
            for (id, _) in &updates {
                if s.resources
                    .get(id)
                    .is_some_and(|o| o.generation == u64::MAX)
                {
                    return Err(Error::GenerationExhausted);
                }
            }
            for (id, version) in updates {
                s.put_resource(id, version.into())?;
            }
            s.admission.providers.insert(
                provider.clone(),
                Provider {
                    generation,
                    active: true,
                    profiles,
                },
            );
            #[cfg(feature = "persistence-sqlite")]
            s.recovery.providers.remove(&provider);
            Ok(Enrollment {
                #[cfg(feature = "persistence-sqlite")]
                incarnation: s.admission.incarnation,
                authority: s.admission.authority,
                provider,
                generation,
            })
        })
    }
    #[doc(hidden)]
    pub fn local_enrollment(&self, provider: &str) -> Result<Enrollment, Error> {
        let s = self.lock()?;
        let p = s
            .admission
            .providers
            .get(provider)
            .ok_or(reject(AdmissionFailure::UnknownProvider))?;
        if !p.active {
            return Err(reject(AdmissionFailure::RevokedProvider));
        }
        Ok(Enrollment {
            #[cfg(feature = "persistence-sqlite")]
            incarnation: s.admission.incarnation,
            authority: s.admission.authority,
            provider: provider.to_owned(),
            generation: p.generation,
        })
    }
    #[doc(hidden)]
    pub fn revoke_local(&self, provider: &str) -> Result<(), Error> {
        self.mutate_admin(|s| {
            #[cfg(feature = "persistence-sqlite")]
            s.recovery.provider_decision(provider)?;
            let p = s
                .admission
                .providers
                .get(provider)
                .ok_or(reject(AdmissionFailure::UnknownProvider))?;
            let generation = p
                .generation
                .checked_add(1)
                .ok_or(Error::GenerationExhausted)?;
            s.put_resource(
                control("provider", provider),
                format!("revoked:{generation}").into(),
            )?;
            let p = s
                .admission
                .providers
                .get_mut(provider)
                .expect("validated provider");
            p.active = false;
            p.generation = generation;
            #[cfg(feature = "persistence-sqlite")]
            s.recovery.providers.remove(provider);
            Ok(())
        })
    }
    #[doc(hidden)]
    pub fn configure_local_workload(
        &self,
        enrollment: &Enrollment,
        computation: &ComputationId,
        version: String,
    ) -> Result<(), Error> {
        self.mutate(|s| {
            s.enrolled(enrollment, None)?;
            if computation.as_str().is_empty() || version.is_empty() {
                return Err(Error::EmptyIdentifier);
            }
            s.put_resource(control("workload", computation.as_str()), version.into())?;
            Ok(())
        })
    }
    #[doc(hidden)]
    pub fn configure_workload_binding(
        &self,
        enrollment: &Enrollment,
        computation: &ComputationId,
        binding: Vec<u8>,
    ) -> Result<(), Error> {
        self.mutate(|s| {
            s.enrolled(enrollment, None)?;
            if computation.as_str().is_empty() || binding.is_empty() {
                return Err(Error::EmptyIdentifier);
            }
            let version = s.workload_version(computation, binding)?;
            s.put_resource(control("workload", computation.as_str()), version)?;
            Ok(())
        })
    }
    #[doc(hidden)]
    pub fn prepare_local(
        &self,
        enrollment: &Enrollment,
        request: ExecutionRequest,
    ) -> Result<PreparedExecution, Error> {
        self.mutate(|s| {
            let p = s.enrolled(enrollment, Some(&request.profile))?;
            let profile_version = p.profiles[&request.profile].clone();
            if request.execution.is_empty()
                || request.artifact.as_str().is_empty()
                || request.workload_binding.is_empty()
            {
                return Err(Error::EmptyIdentifier);
            }
            s.lifecycle.check_mixed_ids(
                s.admission.authority,
                &[
                    (IdentityKind::Execution, &request.execution),
                    (IdentityKind::Attempt, request.attempt.as_str()),
                ],
            )?;
            s.lifecycle.check(
                "provider_runs",
                s.admission.run_count(),
                1,
                s.lifecycle.config.max_provider_runs,
            )?;
            s.lifecycle.text(request.artifact.as_str())?;
            for g in &request.resources {
                s.lifecycle.value(g.value.len())?;
            }
            if s.admission.runs.contains_key(&request.execution) {
                return Err(reject(AdmissionFailure::Replay));
            }
            if request
                .resources
                .iter()
                .any(|g| g.resource.as_str().starts_with("\0co2-control:"))
            {
                return Err(reject(AdmissionFailure::InvalidEvidence));
            }
            for grant in &request.resources {
                let obs = s
                    .resources
                    .get(&grant.resource)
                    .ok_or_else(|| Error::UnknownResource(grant.resource.clone()))?;
                if obs.version != grant.version {
                    return Err(Error::StaleDependency);
                }
            }
            let mandatory = vec![
                control("provider", &enrollment.provider),
                control(
                    "profile",
                    &format!(
                        "{}:{}:{}",
                        enrollment.provider.len(),
                        enrollment.provider,
                        request.profile
                    ),
                ),
                control("workload", request.computation.as_str()),
            ];
            // No attempt is created if configuration or source validation fails.
            // Workload is a real control update even if a later begin rejects the attempt.
            let workload_version =
                s.workload_version(&request.computation, request.workload_binding)?;
            s.put_resource(mandatory[2].clone(), workload_version)?;
            let mut resources: Vec<_> = request
                .resources
                .iter()
                .map(|g| g.resource.clone())
                .collect();
            resources.extend(mandatory.iter().cloned());
            let mut grants: Vec<_> = request
                .resources
                .iter()
                .map(|g| (DependencyRef::Resource(g.resource.clone()), g.value.clone()))
                .collect();
            for artifact in &request.artifacts {
                let value = s
                    .records
                    .get(artifact)
                    .ok_or_else(|| Error::UnknownArtifact(artifact.clone()))?
                    .artifact
                    .value
                    .clone();
                grants.push((DependencyRef::Artifact(artifact.clone()), value));
            }
            s.begin_invocation(
                request.attempt.clone(),
                request.computation,
                &resources,
                &request.artifacts,
                DependencyStrategy::RuntimeEnforced,
                ExecutionKind::Deterministic,
            )?;
            let key = PreparedExecution {
                #[cfg(feature = "persistence-sqlite")]
                incarnation: s.admission.incarnation,
                authority: s.admission.authority,
                attempt: request.attempt,
                execution: request.execution,
            };
            let required = RequiredAdmission {
                enrollment: enrollment.clone(),
                profile: request.profile,
                profile_version,
                key: key.clone(),
                mandatory: mandatory.into_iter().map(DependencyRef::Resource).collect(),
            };
            s.pending_mut(&key.attempt)?.required = Some(Box::new(required.clone()));
            s.lifecycle.consume(
                s.admission.authority,
                IdentityKind::Execution,
                &key.execution,
            );
            s.admission.runs.insert(
                key.execution.clone(),
                Run {
                    required,
                    grants,
                    artifact: request.artifact,
                    status: RunStatus::Prepared,
                    accesses: Vec::new(),
                    output: None,
                },
            );
            Ok(key)
        })
    }
    #[doc(hidden)]
    pub fn start_local(&self, key: &PreparedExecution) -> Result<(), Error> {
        self.mutate(|s| {
            let run = s.local_run(key)?;
            if run.status != RunStatus::Prepared {
                return Err(reject(AdmissionFailure::Replay));
            }
            s.enrolled(&run.required.enrollment, Some(&run.required.profile))?;
            s.admission
                .runs
                .get_mut(&key.execution)
                .expect("validated run")
                .status = RunStatus::Running;
            Ok(())
        })
    }
    /// Broker-owned input delivery and capture. Never accepts a guest dependency list.
    #[doc(hidden)]
    pub fn read_local(
        &self,
        key: &PreparedExecution,
        handle: usize,
        phase: &str,
    ) -> Result<Vec<u8>, Error> {
        self.mutate(|s| {
            let run = s.local_run(key)?;
            if run.status != RunStatus::Running || (phase.is_empty() || phase.len() > 64) {
                return Err(reject(AdmissionFailure::ExecutionNotReady));
            }
            let accesses = run.accesses.len();
            s.lifecycle.check(
                "provider_accesses",
                accesses,
                1,
                s.lifecycle.config.max_provider_accesses,
            )?;
            let run = s.local_run(key)?;
            let (reference, value) = run
                .grants
                .get(handle)
                .ok_or(reject(AdmissionFailure::InvalidEvidence))?
                .clone();
            let dep = s
                .pending(&key.attempt)?
                .invocation
                .dependencies
                .iter()
                .find(|d| dep_ref(d) == reference)
                .cloned()
                .ok_or(reject(AdmissionFailure::InvalidEvidence))?;
            #[cfg(feature = "dependency-equivalence")]
            s.validate_captured_equivalence(&key.attempt)?;
            s.validate_dependency(&dep)?;
            s.pending_mut(&key.attempt)?
                .observed
                .insert(reference.clone());
            s.admission
                .runs
                .get_mut(&key.execution)
                .expect("validated run")
                .accesses
                .push(BrokerAccess {
                    phase: phase.into(),
                    dependency: reference,
                });
            Ok(value)
        })
    }
    /// Trusted native embedding calls this only after approved execution succeeds.
    /// This operation is intentionally not exposed as a Python manifest/finish API.
    #[doc(hidden)]
    pub fn seal_local(&self, key: &PreparedExecution, output: Vec<u8>) -> Result<(), Error> {
        self.mutate(|s| {
            if s.local_run(key)?.status != RunStatus::Running {
                return Err(reject(AdmissionFailure::ExecutionNotReady));
            }
            s.lifecycle.value(output.len())?;
            let run = s
                .admission
                .runs
                .get_mut(&key.execution)
                .expect("validated run");
            run.output = Some(output);
            run.status = RunStatus::Verified;
            Ok(())
        })
    }
    #[doc(hidden)]
    pub fn fail_local(&self, key: &PreparedExecution) -> Result<(), Error> {
        self.mutate(|s| {
            let status = s.local_run(key)?.status;
            if matches!(status, RunStatus::Admitted | RunStatus::Failed) {
                return Err(reject(AdmissionFailure::Replay));
            }
            s.fail_run(key);
            Ok(())
        })
    }
    #[doc(hidden)]
    pub fn admit_local(&self, key: &PreparedExecution) -> Result<ComputationRecord, Error> {
        self.mutate(|s| {
            let run = s.local_run(key)?.clone();
            if matches!(run.status, RunStatus::Admitted | RunStatus::Failed) {
                return Err(reject(AdmissionFailure::Replay));
            }
            if run.status != RunStatus::Verified {
                return Err(reject(AdmissionFailure::ExecutionNotReady));
            }
            let result = (|| {
                let p = s.enrolled(&run.required.enrollment, Some(&run.required.profile))?;
                if p.profiles[&run.required.profile] != run.required.profile_version {
                    return Err(reject(AdmissionFailure::UnsupportedProfile));
                }
                let pending = s.pending(&key.attempt)?;
                if pending.required.as_deref() != Some(&run.required) {
                    return Err(reject(AdmissionFailure::InvalidEvidence));
                }
                let accessible: BTreeSet<_> = pending
                    .invocation
                    .dependencies
                    .iter()
                    .map(dep_ref)
                    .collect();
                if run
                    .accesses
                    .iter()
                    .any(|a| !accessible.contains(&a.dependency))
                {
                    return Err(reject(AdmissionFailure::InvalidEvidence));
                }
                let evidence = ExecutionEvidenceProvenance {
                    provider: run.required.enrollment.provider.clone(),
                    enrollment_generation: run.required.enrollment.generation,
                    profile: run.required.profile.clone(),
                    profile_version: run.required.profile_version.clone(),
                    execution: key.execution.clone(),
                    scope: "locally-trusted-broker-only-guest-v1".into(),
                    mandatory: run.required.mandatory.clone(),
                    accesses: run.accesses.clone(),
                };
                let outputs = vec![OutputSubmission {
                    output: OutputId::default(),
                    artifact: run.artifact.clone(),
                    value: run
                        .output
                        .clone()
                        .ok_or(reject(AdmissionFailure::InvalidEvidence))?,
                    declaration: None,
                }];
                // Shared publication path revalidates ALL grants, graph and generations.
                s.publish_outputs(&key.attempt, outputs, Some(evidence))
                    .map(|mut r| r.remove(0))
            })();
            match result {
                Ok(record) => {
                    s.admission
                        .runs
                        .get_mut(&key.execution)
                        .expect("validated run")
                        .status = RunStatus::Admitted;
                    Ok(record)
                }
                Err(err) => {
                    s.fail_run(key);
                    Err(err)
                }
            }
        })
    }
}

#[cfg(all(test, feature = "provider-admission"))]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::thread;
    fn setup() -> (Coherence, Enrollment) {
        let c = Coherence::new();
        for id in ["a", "b", "c"] {
            c.register_resource(id.into(), "v1".into()).unwrap();
        }
        let e = c
            .enroll_local(
                "provider".into(),
                "config1".into(),
                BTreeMap::from([("profile".into(), "p1".into())]),
            )
            .unwrap();
        (c, e)
    }
    fn prepare(c: &Coherence, e: &Enrollment, n: &str) -> PreparedExecution {
        c.prepare_local(
            e,
            ExecutionRequest {
                attempt: n.into(),
                computation: "sum".into(),
                execution: n.into(),
                artifact: n.into(),
                profile: "profile".into(),
                workload_binding: b"code1".to_vec(),
                resources: ["a", "b", "c"]
                    .into_iter()
                    .map(|r| InputSnapshot {
                        resource: r.into(),
                        version: "v1".into(),
                        value: 7i64.to_le_bytes().to_vec(),
                    })
                    .collect(),
                artifacts: vec![],
            },
        )
        .unwrap()
    }
    fn verified(c: &Coherence, e: &Enrollment, n: &str, reads: &[usize]) -> PreparedExecution {
        let k = prepare(c, e, n);
        c.start_local(&k).unwrap();
        for i in reads {
            c.read_local(&k, *i, "run").unwrap();
        }
        c.seal_local(&k, 15i64.to_le_bytes().to_vec()).unwrap();
        k
    }
    #[test]
    fn actual_subset_reuse_and_consumed_invalidation() {
        let (c, e) = setup();
        let k = verified(&c, &e, "one", &[0, 1]);
        let r = c.admit_local(&k).unwrap();
        assert_eq!(
            r.provenance.assurance,
            DependencyAssurance::ScopedRuntimeEnforced
        );
        assert_eq!(r.invocation.dependencies.len(), 6);
        assert_eq!(r.provenance.effective.len(), 5);
        assert_eq!(r.provenance.evidence.as_ref().unwrap().mandatory.len(), 3);
        c.register_resource("c".into(), "v2".into()).unwrap();
        assert_eq!(c.plan().unwrap().steps[0].action, PlanAction::Reuse);
        c.register_resource("a".into(), "v2".into()).unwrap();
        assert_eq!(c.plan().unwrap().steps[0].action, PlanAction::Recompute);
    }
    #[test]
    fn ordinary_registration_cannot_downgrade_required_attempt() {
        let (c, e) = setup();
        let k = prepare(&c, &e, "one");
        assert_eq!(
            c.complete(k.attempt(), "forged".into(), vec![]),
            Err(reject(AdmissionFailure::EvidenceRequired))
        );
        assert_eq!(
            c.admit_local(&k),
            Err(reject(AdmissionFailure::ExecutionNotReady))
        );
        assert!(c.record(&"forged".into()).is_err());
    }
    #[test]
    fn every_captured_input_is_revalidated_including_unread_and_aba() {
        for (id, aba) in [("a", false), ("c", false), ("a", true), ("c", true)] {
            let (c, e) = setup();
            let k = verified(&c, &e, "one", &[0, 1]);
            c.register_resource(id.into(), "v2".into()).unwrap();
            if aba {
                c.register_resource(id.into(), "v1".into()).unwrap();
            }
            assert_eq!(c.admit_local(&k), Err(Error::StaleDependency));
            assert!(c.record(&"one".into()).is_err());
            assert!(c.plan().unwrap().steps.is_empty());
            assert_eq!(c.admit_local(&k), Err(reject(AdmissionFailure::Replay)));
            assert_eq!(
                c.complete(k.attempt(), "fallback".into(), vec![]),
                Err(reject(AdmissionFailure::AttemptFailed))
            );
        }
    }
    #[test]
    fn revoked_changed_and_unknown_enrollment_fail_closed() {
        let (c, e) = setup();
        assert_eq!(
            c.local_enrollment("unknown"),
            Err(reject(AdmissionFailure::UnknownProvider))
        );
        let k = verified(&c, &e, "one", &[0]);
        c.revoke_local("provider").unwrap();
        assert_eq!(
            c.admit_local(&k),
            Err(reject(AdmissionFailure::RevokedProvider))
        );
        let e2 = c
            .enroll_local(
                "provider".into(),
                "config2".into(),
                BTreeMap::from([("profile".into(), "p2".into())]),
            )
            .unwrap();
        assert_eq!(c.start_local(&prepare(&c, &e2, "two")), Ok(()));
        assert_eq!(
            c.configure_local_workload(&e, &"sum".into(), "other".into()),
            Err(reject(AdmissionFailure::EnrollmentChanged))
        );
    }
    #[test]
    fn enrollment_change_before_admission_rejects_old_evidence() {
        let (c, e) = setup();
        let k = verified(&c, &e, "one", &[0]);
        c.enroll_local(
            "provider".into(),
            "config2".into(),
            BTreeMap::from([("other".into(), "p1".into())]),
        )
        .unwrap();
        assert_eq!(
            c.admit_local(&k),
            Err(reject(AdmissionFailure::EnrollmentChanged))
        );
        assert!(c.record(&"one".into()).is_err());
    }
    #[test]
    fn cross_authority_and_cross_attempt_keys_rejected() {
        let (a, e) = setup();
        let (b, _) = setup();
        let k = verified(&a, &e, "one", &[0]);
        assert_eq!(
            b.admit_local(&k),
            Err(reject(AdmissionFailure::InvalidEvidence))
        );
        let mut forged = k.clone();
        forged.attempt = "other".into();
        assert_eq!(
            a.admit_local(&forged),
            Err(reject(AdmissionFailure::InvalidEvidence))
        );
        assert!(a.admit_local(&k).is_ok());
    }
    #[test]
    fn malformed_grant_trace_and_output_cannot_publish() {
        let (c, e) = setup();
        let k = verified(&c, &e, "one", &[0]);
        c.lock()
            .unwrap()
            .admission
            .runs
            .get_mut(k.execution())
            .unwrap()
            .accesses
            .push(BrokerAccess {
                phase: "run".into(),
                dependency: DependencyRef::Resource("outside".into()),
            });
        assert_eq!(
            c.admit_local(&k),
            Err(reject(AdmissionFailure::InvalidEvidence))
        );
        assert!(c.record(&"one".into()).is_err());
    }
    #[test]
    fn duplicate_admission_has_one_winner() {
        let (c, e) = setup();
        let k = verified(&c, &e, "one", &[0]);
        let c = Arc::new(c);
        let barrier = Arc::new(Barrier::new(3));
        let workers = (0..2)
            .map(|_| {
                let (c, k, b) = (c.clone(), k.clone(), barrier.clone());
                thread::spawn(move || {
                    b.wait();
                    c.admit_local(&k)
                })
            })
            .collect::<Vec<_>>();
        barrier.wait();
        let results = workers
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|r| **r == Err(reject(AdmissionFailure::Replay)))
                .count(),
            1
        );
        assert_eq!(c.plan().unwrap().steps.len(), 1);
    }
    #[test]
    fn enrollment_racing_admission_never_leaves_old_assurance_reusable() {
        for _ in 0..32 {
            let (c, e) = setup();
            let k = verified(&c, &e, "one", &[0]);
            let c = Arc::new(c);
            let b = Arc::new(Barrier::new(2));
            let (c2, b2) = (c.clone(), b.clone());
            let worker = thread::spawn(move || {
                b2.wait();
                c2.admit_local(&k)
            });
            b.wait();
            c.revoke_local("provider").unwrap();
            let result = worker.join().unwrap();
            if result.is_ok() {
                assert_eq!(c.plan().unwrap().steps[0].action, PlanAction::Recompute);
            } else {
                assert!(c.plan().unwrap().steps.is_empty());
            }
        }
    }
    #[test]
    fn atomic_prepublication_failure_leaves_no_record_edges_or_admitted_fence() {
        let (c, e) = setup();
        let k = verified(&c, &e, "one", &[0]);
        c.lock().unwrap().fail_before_publish = true;
        assert_eq!(
            c.admit_local(&k),
            Err(reject(AdmissionFailure::PublicationRejected))
        );
        let s = c.lock().unwrap();
        assert!(s.records.is_empty());
        assert!(s.latest.is_empty());
        assert!(s.slot_generations.is_empty());
        assert_eq!(s.admission.runs[k.execution()].status, RunStatus::Failed);
        assert!(s.admission.runs[k.execution()].output.is_some()); // private pre-admission execution, not published provenance
    }
    #[test]
    fn equal_outputs_replace_dynamic_provenance_and_initialization_reads_remain() {
        let (c, e) = setup();
        let first = verified(&c, &e, "one", &[0]);
        c.admit_local(&first).unwrap();
        let second = prepare(&c, &e, "two");
        c.start_local(&second).unwrap();
        c.read_local(&second, 1, "initialization").unwrap();
        c.seal_local(&second, 15i64.to_le_bytes().to_vec()).unwrap();
        let r = c.admit_local(&second).unwrap();
        assert_eq!(
            r.provenance.evidence.unwrap().accesses[0].phase,
            "initialization"
        );
        c.register_resource("a".into(), "v2".into()).unwrap();
        assert_eq!(c.plan().unwrap().steps[0].action, PlanAction::Reuse);
        c.register_resource("b".into(), "v2".into()).unwrap();
        assert_eq!(c.plan().unwrap().steps[0].action, PlanAction::Recompute);
    }
    #[test]
    fn controls_cannot_be_overwritten_through_ordinary_resource_api() {
        let (c, e) = setup();
        let k = verified(&c, &e, "one", &[0]);
        let r = c.admit_local(&k).unwrap();
        for reference in &r.provenance.evidence.unwrap().mandatory {
            if let DependencyRef::Resource(id) = reference {
                assert_eq!(
                    c.register_resource(id.clone(), "forged".into()),
                    Err(reject(AdmissionFailure::ReservedControl))
                );
            }
        }
    }
    #[test]
    fn changed_workload_profile_and_provider_config_invalidate_published_assurance() {
        for changed in ["workload", "profile", "configuration"] {
            let (c, e) = setup();
            let k = verified(&c, &e, "one", &[0]);
            c.admit_local(&k).unwrap();
            if changed == "workload" {
                c.configure_local_workload(&e, &"sum".into(), "code2".into())
                    .unwrap();
            } else {
                c.enroll_local(
                    "provider".into(),
                    "config2".into(),
                    BTreeMap::from([("profile".into(), "p2".into())]),
                )
                .unwrap();
            }
            assert_eq!(c.plan().unwrap().steps[0].action, PlanAction::Recompute);
        }
    }
    #[test]
    fn execution_failure_closes_attempt_and_requires_fresh_identity() {
        let (c, e) = setup();
        let k = prepare(&c, &e, "one");
        c.start_local(&k).unwrap();
        c.fail_local(&k).unwrap();
        assert_eq!(
            c.seal_local(&k, 15i64.to_le_bytes().to_vec()),
            Err(reject(AdmissionFailure::ExecutionNotReady))
        );
        assert_eq!(c.admit_local(&k), Err(reject(AdmissionFailure::Replay)));
        assert!(c.record(&"one".into()).is_err());
        assert!(c.admit_local(&verified(&c, &e, "two", &[0])).is_ok());
    }
}

#[cfg(all(test, feature = "persistence-sqlite", feature = "provider-admission"))]
#[test]
fn durable_native_handles_are_bound_to_namespace_and_boot() {
    let path = std::env::temp_dir().join(format!(
        "co2-boot-test-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let c = crate::persistence::driver::fresh(&path, crate::LifecycleConfig::default()).unwrap();
    let enrollment = c
        .enroll_local(
            "p".into(),
            "1".into(),
            BTreeMap::from([("profile".into(), "1".into())]),
        )
        .unwrap();
    let mut substituted = enrollment.clone();
    substituted.incarnation.as_mut().unwrap().1 += 1;
    assert_eq!(
        c.configure_local_workload(&substituted, &"c".into(), "1".into()),
        Err(reject(AdmissionFailure::InvalidEvidence))
    );
    let key = c
        .prepare_local(
            &enrollment,
            ExecutionRequest {
                attempt: "a".into(),
                computation: "c".into(),
                execution: "x".into(),
                artifact: "out".into(),
                profile: "profile".into(),
                workload_binding: vec![1],
                resources: vec![],
                artifacts: vec![],
            },
        )
        .unwrap();
    let mut wrong = key.clone();
    wrong.incarnation.as_mut().unwrap().0 = [0; 16];
    assert_eq!(
        c.start_local(&wrong),
        Err(reject(AdmissionFailure::InvalidEvidence))
    );
    let mut wrong = key;
    wrong.incarnation.as_mut().unwrap().1 += 1;
    assert_eq!(
        c.start_local(&wrong),
        Err(reject(AdmissionFailure::InvalidEvidence))
    );
    drop(c);
    std::fs::remove_file(path).unwrap();
}
