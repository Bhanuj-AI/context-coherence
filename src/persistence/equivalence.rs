//! Private durable facts and transition checks. Validity remains the native checker.
use super::{Result, model::*, require};
use crate::equivalence::*;
use crate::store::slot_of;
use crate::{Dependency, ExecutionKind};
use std::collections::BTreeSet;
fn refs(ds: &[Dependency]) -> BTreeSet<crate::ArtifactId> {
    ds.iter()
        .filter_map(|d| {
            if let Dependency::Artifact(a) = d {
                Some(a.clone())
            } else {
                None
            }
        })
        .collect()
}
fn coordinates(c: &OutputCoordinates) -> bool {
    c.artifact_generation > 0
        && c.value_revision > 0
        && c.continuity_epoch > 0
        && c.mandatory_guard_revision > 0
        && c.value_revision <= c.artifact_generation
        && c.mandatory_guard_revision <= c.continuity_epoch
        && c.artifact_generation <= c.continuity_epoch
}
fn binding(
    image: &DomainImage,
    eq: &EquivalenceState,
    a: &crate::ArtifactId,
    c: &OutputCoordinates,
) -> Result<()> {
    let published = eq
        .records
        .get(a)
        .ok_or(super::FoundationError::Invalid("missing captured metadata"))?;
    let head = eq
        .heads
        .get(&slot_of(
            &image
                .records
                .get(a)
                .ok_or(super::FoundationError::Invalid("missing captured artifact"))?
                .artifact,
        ))
        .ok_or(super::FoundationError::Invalid("missing slot coordinates"))?;
    require(
        coordinates(c)
            && c.artifact_generation == published.coordinates.artifact_generation
            && c.value_revision == published.coordinates.value_revision
            && c.mandatory_guard_revision == published.coordinates.mandatory_guard_revision
            && c.continuity_epoch >= published.coordinates.continuity_epoch
            && c.continuity_epoch <= head.continuity_epoch,
        "captured coordinates",
    )?;
    if c.continuity_epoch != published.coordinates.continuity_epoch {
        require(
            eq.witnesses.contains_key(&(a.clone(), c.continuity_epoch)),
            "missing required witness",
        )?;
    }
    Ok(())
}
fn captured_guards(
    image: &DomainImage,
    eq: &EquivalenceState,
    deps: &[Dependency],
    bindings: &std::collections::BTreeMap<crate::ArtifactId, OutputCoordinates>,
) -> Result<BTreeSet<Guard>> {
    let mut guards = BTreeSet::new();
    for dep in deps {
        match dep {
            Dependency::Resource(o)
                if eq.controls.contains(&o.resource)
                    || o.resource.as_str().starts_with("\0co2-control:") =>
            {
                guards.insert(Guard::Resource(o.resource.clone(), o.generation));
            }
            Dependency::Resource(_) => (),
            Dependency::Artifact(a) => {
                let p = eq
                    .records
                    .get(a)
                    .ok_or(super::FoundationError::Invalid("guard producer missing"))?;
                guards.extend(p.guards.iter().cloned());
                if !matches!(
                    image.records[a].invocation.execution,
                    ExecutionKind::Deterministic | ExecutionKind::ProbabilisticReasoning
                ) {
                    let c = bindings
                        .get(a)
                        .ok_or(super::FoundationError::Invalid("guard binding missing"))?;
                    guards.insert(Guard::Prerequisite(
                        slot_of(&image.records[a].artifact),
                        c.continuity_epoch,
                    ));
                }
            }
        }
    }
    Ok(guards)
}
pub(super) fn validate(image: &DomainImage, eq: &EquivalenceState) -> Result<()> {
    require(
        eq.limits.max_witnesses > 0
            && eq.limits.max_guard_entries > 0
            && eq.witnesses.len() <= eq.limits.max_witnesses,
        "equivalence capacities",
    )?;
    require(
        eq.heads.keys().eq(image.slots.keys()) && eq.records.keys().eq(image.records.keys()),
        "equivalence record/slot inventory",
    )?;
    require(
        eq.controls.iter().all(|r| image.resources.contains_key(r)),
        "mandatory control role missing source",
    )?;
    for (slot, head) in &eq.heads {
        let id = &image.slots[slot].artifact;
        let p = &eq.records[id];
        require(
            coordinates(head)
                && head.artifact_generation == image.slots[slot].generation
                && head.artifact_generation == p.coordinates.artifact_generation
                && head.value_revision == p.coordinates.value_revision
                && head.mandatory_guard_revision == p.coordinates.mandatory_guard_revision
                && head.continuity_epoch >= p.coordinates.continuity_epoch,
            "current coordinate floors",
        )?;
        binding(image, eq, id, head)?;
    }
    for (id, p) in &eq.records {
        let record = &image.records[id];
        let head = &eq.heads[&slot_of(&record.artifact)];
        require(
            coordinates(&p.coordinates)
                && p.coordinates.artifact_generation == image.lifecycle.record_generations[id]
                && p.coordinates.value_revision <= head.value_revision
                && p.coordinates.mandatory_guard_revision <= head.mandatory_guard_revision
                && p.coordinates.continuity_epoch <= head.continuity_epoch,
            "historical coordinate floors",
        )?;
        require(
            p.original.dependencies == record.provenance.effective
                && p.full.keys().cloned().collect::<BTreeSet<_>>()
                    == refs(&record.invocation.dependencies)
                && p.original
                    .artifacts
                    .keys()
                    .cloned()
                    .collect::<BTreeSet<_>>()
                    == refs(&p.original.dependencies),
            "immutable captured bindings",
        )?;
        for (a, c) in &p.full {
            binding(image, eq, a, c)?;
        }
        for (a, c) in &p.original.artifacts {
            require(
                p.full.get(a) == Some(c),
                "effective/original captured coordinates",
            )?;
        }
        require(
            p.guards.len() <= eq.limits.max_guard_entries,
            "guard capacity",
        )?;
        require(
            captured_guards(image, eq, &p.original.dependencies, &p.original.artifacts)?
                == p.guards,
            "published mandatory closure mismatch",
        )?;
        for guard in &p.guards {
            match guard {
                Guard::Resource(r, g) => require(
                    *g > 0
                        && image.resources.get(r).is_some_and(|o| o.generation >= *g)
                        && (eq.controls.contains(r) || r.as_str().starts_with("\0co2-control:")),
                    "mandatory source history",
                )?,
                Guard::Prerequisite(slot, c) => require(
                    *c > 0 && eq.heads.get(slot).is_some_and(|h| h.continuity_epoch >= *c),
                    "mandatory prerequisite history",
                )?,
            }
        }
        if let Some(contract) = &p.contract {
            require(
                record.invocation.execution == ExecutionKind::Deterministic
                    && contract.output == record.artifact.output
                    && !contract.mandatory_controls.is_empty(),
                "frozen consumer contract",
            )?;
            let accessible = refs(&record.invocation.dependencies);
            let mut seen = BTreeSet::new();
            for (a, mode) in &contract.artifact_inputs {
                require(accessible.contains(a) && seen.insert(a), "contract input")?;
                if *mode == DependencySemantics::ExactBytes {
                    require(
                        matches!(
                            image.records[a].invocation.execution,
                            ExecutionKind::Deterministic | ExecutionKind::ProbabilisticReasoning
                        ),
                        "restricted exact producer",
                    )?;
                }
            }
            let mut controls = BTreeSet::new();
            for r in &contract.mandatory_controls {
                require(
                    eq.controls.contains(r)
                        && controls.insert(r)
                        && record
                            .invocation
                            .dependencies
                            .iter()
                            .any(|d| matches!(d,Dependency::Resource(o) if &o.resource==r)),
                    "contract mandatory control",
                )?;
            }
        }
    }
    // Pending captured references are required even when not in an output declaration.
    for (attempt, a) in &image.attempts {
        if let AttemptImage::Pending(p) = a {
            let captured = eq
                .pending
                .get(attempt)
                .ok_or(super::FoundationError::Invalid(
                    "missing pending continuity",
                ))?;
            require(
                captured.full.keys().cloned().collect::<BTreeSet<_>>()
                    == refs(&p.invocation.dependencies),
                "pending full snapshot",
            )?;
            for (id, c) in &captured.full {
                binding(image, eq, id, c)?;
            }
            for (output, contract) in &captured.contracts {
                require(
                    output == &contract.output
                        && p.invocation.execution == ExecutionKind::Deterministic
                        && !contract.mandatory_controls.is_empty(),
                    "pending frozen contract",
                )?;
                let mut seen = BTreeSet::new();
                for (id, mode) in &contract.artifact_inputs {
                    require(
                        captured.full.contains_key(id) && seen.insert(id),
                        "pending contract references",
                    )?;
                    if *mode == DependencySemantics::ExactBytes {
                        require(
                            matches!(
                                image.records[id].invocation.execution,
                                ExecutionKind::Deterministic
                                    | ExecutionKind::ProbabilisticReasoning
                            ),
                            "pending restricted input",
                        )?;
                    }
                }
                let mut controls = BTreeSet::new();
                for r in &contract.mandatory_controls {
                    require(
                        controls.insert(r)
                            && eq.controls.contains(r)
                            && p.invocation
                                .dependencies
                                .iter()
                                .any(|d| matches!(d,Dependency::Resource(o) if &o.resource==r)),
                        "pending control",
                    )?;
                }
            }
        }
    }
    require(
        eq.pending.keys().all(|a| image.attempts.contains_key(a)),
        "orphan captured attempt",
    )?;
    for ((id, epoch), w) in &eq.witnesses {
        let p = eq
            .records
            .get(id)
            .ok_or(super::FoundationError::Invalid("orphan witness"))?;
        let head = &eq.heads[&slot_of(&image.records[id].artifact)];
        require(
            &w.artifact == id
                && *epoch == w.epoch
                && w.epoch > p.coordinates.continuity_epoch
                && w.epoch <= head.continuity_epoch
                && w.previous_epoch >= p.coordinates.continuity_epoch
                && w.previous_epoch < w.epoch
                && p.contract.is_some(),
            "witness identity/weak predecessor",
        )?;
        let inputs = refs(&w.effective_dependencies);
        require(
            inputs.len() == w.artifact_bindings.len()
                && inputs
                    == w.artifact_bindings
                        .iter()
                        .map(|b| b.artifact.clone())
                        .collect(),
            "witness bindings",
        )?;
        require(
            w.artifact_bindings
                .windows(2)
                .all(|b| b[0].artifact < b[1].artifact),
            "witness canonical binding order",
        )?;
        let mut deps = BTreeSet::new();
        for d in &w.effective_dependencies {
            require(
                deps.insert(crate::store::dep_ref(d)),
                "duplicate witness dependency",
            )?;
            if let Dependency::Resource(o) = d {
                require(
                    image.resources.get(&o.resource).is_some_and(|r| {
                        r.generation >= o.generation
                            && o.generation > 0
                            && (r.generation != o.generation || r == o)
                    }),
                    "witness source snapshot",
                )?;
            }
        }
        for b in &w.artifact_bindings {
            binding(image, eq, &b.artifact, &b.coordinates)?;
        }
        let bindings = w
            .artifact_bindings
            .iter()
            .map(|b| (b.artifact.clone(), b.coordinates))
            .collect();
        require(
            captured_guards(image, eq, &w.effective_dependencies, &bindings)? == p.guards,
            "witness mandatory closure mismatch",
        )?;
        // A witness may retarget artifact identities within the same slots only.
        // Resources and strict bindings remain exact; byte contracts preserve V/M and bytes.
        require(
            w.previous_epoch.checked_add(1) == Some(w.epoch),
            "witness epoch adjacency",
        )?;
        require(
            w.effective_dependencies.len() == p.original.dependencies.len(),
            "witness dependency narrowing",
        )?;
        for original in &p.original.dependencies {
            match original {
                Dependency::Resource(_) => require(
                    w.effective_dependencies.contains(original),
                    "witness resource rewrite",
                )?,
                Dependency::Artifact(old_id) => {
                    let slot = slot_of(&image.records[old_id].artifact);
                    let replacements = w
                        .artifact_bindings
                        .iter()
                        .filter(|b| slot_of(&image.records[&b.artifact].artifact) == slot)
                        .collect::<Vec<_>>();
                    require(
                        replacements.len() == 1,
                        "witness producer slot substitution",
                    )?;
                    let new = replacements[0];
                    let before = &p.original.artifacts[old_id];
                    let mode = p
                        .contract
                        .as_ref()
                        .unwrap()
                        .artifact_inputs
                        .iter()
                        .find(|(a, _)| a == old_id)
                        .map_or(DependencySemantics::ArtifactVersion, |(_, m)| *m);
                    require(
                        match mode {
                            DependencySemantics::ArtifactVersion => {
                                &new.artifact == old_id && new.coordinates == *before
                            }
                            DependencySemantics::ExactBytes => {
                                new.coordinates.value_revision == before.value_revision
                                    && new.coordinates.mandatory_guard_revision
                                        == before.mandatory_guard_revision
                                    && image.records[old_id].artifact.value
                                        == image.records[&new.artifact].artifact.value
                            }
                        },
                        "witness strict/value/mandatory continuity",
                    )?;
                }
            }
        }
        for b in &w.artifact_bindings {
            binding(image, eq, &b.artifact, &b.coordinates)?;
        }
    }
    Ok(())
}
pub(super) fn transition(old: &DomainImage, new: &DomainImage) -> Result<()> {
    let (a, b) = (&old.equivalence, &new.equivalence);
    require(
        a.is_some() == b.is_some(),
        "equivalence conversion prohibited",
    )?;
    if let (Some(a), Some(b)) = (a, b) {
        require(
            a.limits == b.limits
                && a.controls.is_subset(&b.controls)
                && b.reclaimed_witnesses >= a.reclaimed_witnesses,
            "equivalence configuration/role floors",
        )?;
        for (slot, x) in &a.heads {
            let y = b
                .heads
                .get(slot)
                .ok_or(super::FoundationError::Invalid("coordinate floor removed"))?;
            require(
                y.artifact_generation >= x.artifact_generation
                    && y.value_revision >= x.value_revision
                    && y.continuity_epoch >= x.continuity_epoch
                    && y.mandatory_guard_revision >= x.mandatory_guard_revision
                    && (y != x || old.slots[slot] == new.slots[slot]),
                "G/V/C/M regression",
            )?;
        }
        for (id, p) in &a.records {
            if let Some(q) = b.records.get(id) {
                require(p == q, "immutable equivalence history rewrite")?;
            }
        }
        for (attempt, captured) in &a.pending {
            if let Some(next) = b.pending.get(attempt) {
                require(captured == next, "frozen pending continuity rewrite")?;
            }
        }
        for (id, published) in &b.records {
            if !a.records.contains_key(id) {
                let slot = slot_of(&new.records[id].artifact);
                require(
                    a.heads.get(&slot).is_none_or(|old| {
                        published.coordinates.artifact_generation > old.artifact_generation
                    }),
                    "historical artifact resurrection",
                )?;
            }
        }
        for (id, epoch) in b.witnesses.keys() {
            if !a.witnesses.contains_key(&(id.clone(), *epoch)) {
                let slot = slot_of(&new.records[id].artifact);
                require(
                    a.records.contains_key(id)
                        && a.heads
                            .get(&slot)
                            .is_some_and(|h| *epoch > h.continuity_epoch),
                    "collected witness replay",
                )?;
            }
        }
        for (key, w) in &a.witnesses {
            if let Some(next) = b.witnesses.get(key) {
                require(w == next, "immutable witness rewrite")?;
            }
        }
    }
    Ok(())
}
