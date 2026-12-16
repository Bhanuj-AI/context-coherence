//! All semantic mutations reuse existing Core entrypoints on an isolated candidate.
//! The caller holds the original authority mutex until discard/materialisation.
//! Foundation staging helper. Live durable calls use the common driver in driver.rs.
use super::{
    Result,
    model::{DomainImage, IdentityContext},
};
use crate::engine::SalsaEngine;
use crate::store::State;
use crate::{Coherence, Error};
use std::sync::MutexGuard;
impl State<SalsaEngine> {
    pub(crate) fn fork_for_preparation(&self) -> Result<Self> {
        Ok(self.fork_measured()?.0)
    }
    pub(crate) fn fork_measured(&self) -> Result<(Self, u64)> {
        self.fork_with_engine(true)
    }
    pub(crate) fn fork_lifecycle_measured(&self) -> Result<(Self, u64)> {
        self.fork_with_engine(false)
    }
    fn fork_with_engine(&self, rebuild: bool) -> Result<(Self, u64)> {
        #[cfg(feature = "dependency-equivalence")]
        if self.equivalence.is_some()
            && !(cfg!(feature = "experimental-durable-equivalence") && self.durable.is_some())
        {
            return Err(super::FoundationError::Invalid(
                "in-memory equivalence cannot enter durable preparation",
            ));
        }
        let start = std::time::Instant::now();
        // A lifecycle-only operation cannot query or mutate this placeholder.
        // The live engine remains owned by the original until known commit.
        let engine = if rebuild {
            self.rebuild_engine()?
        } else {
            SalsaEngine::default()
        };
        let engine_ns = start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        Ok((
            Self {
                durable: None,
                #[cfg(feature = "dependency-equivalence")]
                equivalence: self.equivalence.clone(),
                recovery: self.recovery.clone(),
                engine,
                structure: self.structure.clone(),
                lifecycle: self.lifecycle.clone(),
                resources: self.resources.clone(),
                latest: self.latest.clone(),
                slot_generations: self.slot_generations.clone(),
                engine_keys: self.engine_keys.clone(),
                next_engine_id: self.next_engine_id,
                computation_generations: self.computation_generations.clone(),
                records: self.records.clone(),
                attempts: self.attempts.clone(),
                admission: self.admission.clone(),
                #[cfg(test)]
                fail_before_publish: self.fail_before_publish,
            },
            engine_ns,
        ))
    }
}
pub(super) struct PreparedMutation<'a, T> {
    original: MutexGuard<'a, State<SalsaEngine>>,
    candidate: State<SalsaEngine>,
    image: DomainImage,
    outcome: std::result::Result<T, Error>,
}
impl<'a, T> PreparedMutation<'a, T> {
    pub fn prepare(
        core: &'a Coherence,
        identity: IdentityContext,
        operation: impl FnOnce(&Coherence) -> std::result::Result<T, Error>,
    ) -> Result<Self> {
        let original = core.lock()?;
        if original.durable.is_some() {
            return Err(super::FoundationError::Invalid(
                "durable authority requires common driver",
            ));
        }
        let mut candidate = Coherence::from_state(original.fork_for_preparation()?, false);
        // A domain error may legitimately change diagnostics, controls, failure state
        // or a run fence. Capture and retain the candidate on BOTH outcomes.
        let outcome = operation(&candidate);
        let candidate = std::mem::take(&mut *candidate.state)
            .into_inner()
            .map_err(|_| Error::LockPoisoned)?;
        let image = DomainImage::capture(&candidate, identity)?;
        Ok(Self {
            original,
            candidate,
            image,
            outcome,
        })
    }
    pub fn image(&self) -> &DomainImage {
        &self.image
    }
    /// Private memory-only compatibility helper. Durable authorities use the
    /// shared transaction driver; preparation rejects them before this boundary.
    pub fn materialize(mut self) -> std::result::Result<T, Error> {
        *self.original = self.candidate;
        self.outcome
    }
}
