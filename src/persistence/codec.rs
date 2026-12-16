//! Private bounded, length-framed binary codec. Stable explicit tags, never Rust layouts.
use super::model::*;
use super::{FoundationError, Result, require};
use crate::domain::*;
use crate::lifecycle::{IdentityKind, LifecycleConfig, RetentionPolicy};
use std::collections::{BTreeMap, BTreeSet};
const LIMIT: usize = 256 * 1024 * 1024;
pub(super) struct Writer(pub Vec<u8>);
pub(super) struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}
pub(super) trait Wire: Sized {
    fn put(&self, w: &mut Writer);
    fn get(r: &mut Reader<'_>) -> Result<Self>;
}
pub(super) fn encode<T: Wire>(value: &T) -> Result<Vec<u8>> {
    let mut w = Writer(Vec::new());
    value.put(&mut w);
    require(w.0.len() <= LIMIT, "image size limit")?;
    Ok(w.0)
}
pub(super) fn decode<T: Wire>(data: &[u8]) -> Result<T> {
    require(data.len() <= LIMIT, "image size limit")?;
    let mut r = Reader { data, position: 0 };
    let value = T::get(&mut r)?;
    require(r.position == data.len(), "trailing codec data")?;
    Ok(value)
}
impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8]> {
        let end = self
            .position
            .checked_add(n)
            .ok_or(FoundationError::Invalid("length overflow"))?;
        require(end <= self.data.len(), "truncated codec")?;
        let start = self.position;
        self.position = end;
        Ok(&self.data[start..end])
    }
    fn count(&mut self) -> Result<usize> {
        let n = usize::get(self)?;
        require(
            n <= LIMIT && n <= self.data.len() - self.position,
            "invalid frame length",
        )?;
        Ok(n)
    }
}
impl Wire for u8 {
    fn put(&self, w: &mut Writer) {
        w.0.push(*self)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok(r.bytes(1)?[0])
    }
}
impl Wire for u64 {
    fn put(&self, w: &mut Writer) {
        w.0.extend(self.to_be_bytes())
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok(u64::from_be_bytes(
            r.bytes(8)?
                .try_into()
                .map_err(|_| FoundationError::Invalid("u64"))?,
        ))
    }
}
impl Wire for usize {
    fn put(&self, w: &mut Writer) {
        (*self as u64).put(w)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        usize::try_from(u64::get(r)?)
            .map_err(|_| FoundationError::Invalid("platform usize overflow"))
    }
}
impl Wire for bool {
    fn put(&self, w: &mut Writer) {
        u8::from(*self).put(w)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(FoundationError::Invalid("boolean tag")),
        }
    }
}
impl Wire for String {
    fn put(&self, w: &mut Writer) {
        self.len().put(w);
        w.0.extend(self.as_bytes())
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let n = r.count()?;
        String::from_utf8(r.bytes(n)?.to_vec()).map_err(|_| FoundationError::Invalid("UTF-8"))
    }
}
impl<T: Wire> Wire for Vec<T> {
    fn put(&self, w: &mut Writer) {
        self.len().put(w);
        for v in self {
            v.put(w)
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let n = r.count()?;
        let mut v = Vec::new();
        for _ in 0..n {
            v.push(T::get(r)?)
        }
        Ok(v)
    }
}
impl<T: Wire> Wire for Option<T> {
    fn put(&self, w: &mut Writer) {
        self.is_some().put(w);
        if let Some(v) = self {
            v.put(w)
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        if bool::get(r)? {
            Ok(Some(T::get(r)?))
        } else {
            Ok(None)
        }
    }
}
impl<A: Wire, B: Wire> Wire for (A, B) {
    fn put(&self, w: &mut Writer) {
        self.0.put(w);
        self.1.put(w)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok((A::get(r)?, B::get(r)?))
    }
}
// Immutable record ownership changes no bytes in the private domain codec.
impl<T: Wire> Wire for std::sync::Arc<T> {
    fn put(&self, w: &mut Writer) {
        self.as_ref().put(w)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok(std::sync::Arc::new(T::get(r)?))
    }
}
impl<K: Wire + Ord, V: Wire> Wire for BTreeMap<K, V> {
    fn put(&self, w: &mut Writer) {
        self.len().put(w);
        for (k, v) in self {
            k.put(w);
            v.put(w)
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let n = r.count()?;
        let mut map = Self::new();
        for _ in 0..n {
            require(
                map.insert(K::get(r)?, V::get(r)?).is_none(),
                "duplicate map key",
            )?;
        }
        Ok(map)
    }
}
impl<T: Wire + Ord> Wire for BTreeSet<T> {
    fn put(&self, w: &mut Writer) {
        self.len().put(w);
        for v in self {
            v.put(w)
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let n = r.count()?;
        let mut set = Self::new();
        for _ in 0..n {
            require(set.insert(T::get(r)?), "duplicate set key")?;
        }
        Ok(set)
    }
}
impl Wire for [u8; 16] {
    fn put(&self, w: &mut Writer) {
        w.0.extend(self)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        r.bytes(16)?
            .try_into()
            .map_err(|_| FoundationError::Invalid("namespace"))
    }
}
impl Wire for [u64; 3] {
    fn put(&self, w: &mut Writer) {
        for n in self {
            n.put(w)
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok([u64::get(r)?, u64::get(r)?, u64::get(r)?])
    }
}
macro_rules! id_wire {($($t:ty),*)=>{$(impl Wire for $t {fn put(&self,w:&mut Writer){self.as_str().to_owned().put(w)}fn get(r:&mut Reader<'_>)->Result<Self>{Ok(String::get(r)?.into())}})*}}
id_wire!(
    ResourceId,
    ResourceVersion,
    ComputationId,
    AttemptId,
    ArtifactId,
    OutputId
);
macro_rules! units {($t:ty,$($n:literal=>$v:path),+)=>{impl Wire for $t {fn put(&self,w:&mut Writer){let n:u8=match self{$($v=>$n),+};n.put(w)}fn get(r:&mut Reader<'_>)->Result<Self>{match u8::get(r)?{$($n=>Ok($v)),+,_=>Err(FoundationError::Invalid("enum tag"))}}}}}
units!(IdentityKind,0=>IdentityKind::Attempt,1=>IdentityKind::Artifact,2=>IdentityKind::Execution);
units!(DependencyStrategy,0=>DependencyStrategy::InvocationLevel,1=>DependencyStrategy::ExplicitStructured,2=>DependencyStrategy::RuntimeEnforced);
units!(ExecutionKind,0=>ExecutionKind::Unknown,1=>ExecutionKind::Deterministic,2=>ExecutionKind::ReadOnlyObservation,3=>ExecutionKind::ProbabilisticReasoning,4=>ExecutionKind::SideEffectingOperation,5=>ExecutionKind::IrreversibleOperation,6=>ExecutionKind::HumanDecision);
units!(DeclarationSource,0=>DeclarationSource::Developer,1=>DeclarationSource::Llm);
units!(DependencyAssurance,0=>DependencyAssurance::InvocationLevel,1=>DependencyAssurance::DeveloperDeclared,2=>DependencyAssurance::LlmFallback,3=>DependencyAssurance::MissingDeclarationFallback,4=>DependencyAssurance::ObservedOmissionFallback,5=>DependencyAssurance::RuntimeObservedFallback,6=>DependencyAssurance::ScopedRuntimeEnforced);
units!(ExecutionPhase,0=>ExecutionPhase::Prepared,1=>ExecutionPhase::Running,2=>ExecutionPhase::Verified,3=>ExecutionPhase::Admitted,4=>ExecutionPhase::Failed,5=>ExecutionPhase::Interrupted);
macro_rules! fields {($t:ty,$($f:ident),+)=>{impl Wire for $t {fn put(&self,w:&mut Writer){$(self.$f.put(w);)+}fn get(r:&mut Reader<'_>)->Result<Self>{Ok(Self{$($f:Wire::get(r)?),+})}}}}
fields!(Observation, resource, version, generation);
impl Wire for DependencyRef {
    fn put(&self, w: &mut Writer) {
        match self {
            Self::Resource(v) => {
                0u8.put(w);
                v.put(w)
            }
            Self::Artifact(v) => {
                1u8.put(w);
                v.put(w)
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Resource(Wire::get(r)?)),
            1 => Ok(Self::Artifact(Wire::get(r)?)),
            _ => Err(FoundationError::Invalid("dependency ref tag")),
        }
    }
}
impl Wire for Dependency {
    fn put(&self, w: &mut Writer) {
        match self {
            Self::Resource(v) => {
                0u8.put(w);
                v.put(w)
            }
            Self::Artifact(v) => {
                1u8.put(w);
                v.put(w)
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Resource(Wire::get(r)?)),
            1 => Ok(Self::Artifact(Wire::get(r)?)),
            _ => Err(FoundationError::Invalid("dependency tag")),
        }
    }
}
fields!(Declaration, source, dependencies);
fields!(BrokerAccess, phase, dependency);
fields!(
    ExecutionEvidenceProvenance,
    provider,
    enrollment_generation,
    profile,
    profile_version,
    execution,
    scope,
    mandatory,
    accesses
);
fields!(
    DependencyProvenance,
    strategy,
    assurance,
    declaration,
    observed,
    effective,
    evidence
);
fields!(
    Invocation,
    execution,
    strategy,
    attempt,
    computation,
    dependencies
);
fields!(Artifact, output, id, computation, attempt, value);
fields!(ComputationRecord, provenance, invocation, artifact);
fields!(RetentionPolicy, historical_artifacts, terminal_attempts);
fields!(
    LifecycleConfig,
    managed_identities,
    retention,
    max_resources,
    max_computations,
    max_outputs,
    max_attempts,
    max_records,
    max_provider_runs,
    max_providers,
    max_legacy_identities,
    max_outstanding_identities,
    max_identifier_bytes,
    max_value_bytes,
    max_dependencies,
    max_outputs_per_registration,
    max_provider_accesses,
    max_profiles,
    max_workload_bytes
);
fields!(
    IdentityContext,
    namespace,
    boot,
    revision,
    captured_memory_scope
);
fields!(ComputationImage, generation, execution);
fields!(SlotImage, generation, artifact);
fields!(
    PendingImage,
    invocation,
    computation_generation,
    observed,
    evidence_required
);
fields!(ProviderImage, generation, active, profiles);
fields!(
    ExecutionImage,
    attempt,
    artifact,
    provider,
    enrollment_generation,
    profile,
    profile_version,
    phase
);
fields!(
    LifecycleImage,
    config,
    issued,
    outstanding,
    legacy,
    record_generations,
    record_order,
    attempt_order,
    clock,
    reclaimed_artifacts,
    reclaimed_attempts,
    reclaimed_runs,
    collections,
    engine_rebuilds,
    capacity_rejections
);
impl Wire for DomainImage {
    fn put(&self, w: &mut Writer) {
        self.identity.put(w);
        self.resources.put(w);
        self.computations.put(w);
        self.slots.put(w);
        self.records.put(w);
        self.attempts.put(w);
        self.lifecycle.put(w);
        self.providers.put(w);
        self.workloads.put(w);
        self.next_workload.put(w);
        self.executions.put(w);
        #[cfg(feature = "dependency-equivalence")]
        if let Some(eq) = &self.equivalence {
            1u64.put(w);
            eq.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let identity = Wire::get(r)?;
        let resources = Wire::get(r)?;
        let computations = Wire::get(r)?;
        let slots = Wire::get(r)?;
        let records = Wire::get(r)?;
        let attempts = Wire::get(r)?;
        let lifecycle = Wire::get(r)?;
        let providers = Wire::get(r)?;
        let workloads = Wire::get(r)?;
        let next_workload = Wire::get(r)?;
        let executions = Wire::get(r)?;
        #[cfg(feature = "dependency-equivalence")]
        let equivalence = if r.position == r.data.len() {
            None
        } else {
            require(
                cfg!(feature = "experimental-durable-equivalence"),
                "unsupported equivalence format",
            )?;
            require(u64::get(r)? == 1, "equivalence codec version")?;
            Some(Wire::get(r)?)
        };
        Ok(Self {
            identity,
            resources,
            computations,
            slots,
            records,
            attempts,
            lifecycle,
            providers,
            workloads,
            next_workload,
            executions,
            #[cfg(feature = "dependency-equivalence")]
            equivalence,
        })
    }
}
impl Wire for AttemptImage {
    fn put(&self, w: &mut Writer) {
        match self {
            Self::Pending(p) => {
                0u8.put(w);
                p.put(w)
            }
            Self::Completed => 1u8.put(w),
            Self::Failed => 2u8.put(w),
            Self::Abandoned => 3u8.put(w),
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Pending(Wire::get(r)?)),
            1 => Ok(Self::Completed),
            2 => Ok(Self::Failed),
            3 => Ok(Self::Abandoned),
            _ => Err(FoundationError::Invalid("attempt tag")),
        }
    }
}

#[cfg(feature = "dependency-equivalence")]
mod equivalence_codec {
    use super::*;
    use crate::equivalence::*;
    units!(DependencySemantics,0=>DependencySemantics::ArtifactVersion,1=>DependencySemantics::ExactBytes);
    fields!(
        TrustedOutputContract,
        output,
        artifact_inputs,
        mandatory_controls
    );
    fields!(
        OutputCoordinates,
        artifact_generation,
        value_revision,
        continuity_epoch,
        mandatory_guard_revision
    );
    fields!(ArtifactBinding, artifact, coordinates);
    fields!(
        ContinuityWitness,
        artifact,
        previous_epoch,
        epoch,
        effective_dependencies,
        artifact_bindings
    );
    fields!(EquivalenceLimits, max_witnesses, max_guard_entries);
    fields!(Binding, dependencies, artifacts);
    fields!(Published, coordinates, original, full, guards, contract);
    fields!(Captured, full, contracts);
    impl Wire for Guard {
        fn put(&self, w: &mut Writer) {
            match self {
                Self::Resource(r, g) => {
                    0u8.put(w);
                    r.put(w);
                    g.put(w)
                }
                Self::Prerequisite(s, g) => {
                    1u8.put(w);
                    s.put(w);
                    g.put(w)
                }
            }
        }
        fn get(r: &mut Reader<'_>) -> Result<Self> {
            match u8::get(r)? {
                0 => Ok(Self::Resource(Wire::get(r)?, Wire::get(r)?)),
                1 => Ok(Self::Prerequisite(Wire::get(r)?, Wire::get(r)?)),
                _ => Err(FoundationError::Invalid("guard enum tag")),
            }
        }
    }
    impl Wire for EquivalenceState {
        fn put(&self, w: &mut Writer) {
            self.limits.put(w);
            self.heads.put(w);
            self.records.put(w);
            self.pending.put(w);
            self.controls.put(w);
            self.witnesses.put(w);
            self.reclaimed_witnesses.put(w);
        }
        fn get(r: &mut Reader<'_>) -> Result<Self> {
            Ok(Self {
                limits: Wire::get(r)?,
                heads: Wire::get(r)?,
                records: Wire::get(r)?,
                pending: Wire::get(r)?,
                controls: Wire::get(r)?,
                witnesses: Wire::get(r)?,
                reclaimed_witnesses: Wire::get(r)?,
                #[cfg(test)]
                fail_reconcile: false,
            })
        }
    }
}
