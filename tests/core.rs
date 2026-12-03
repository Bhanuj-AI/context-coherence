use co2_core::*;
use std::sync::{Arc, Barrier};
use std::thread;

fn set(core: &Coherence, name: &str, version: &str) -> VersionChange {
    core.register_resource(name.into(), version.into()).unwrap()
}
fn begin(
    core: &Coherence,
    attempt: &str,
    computation: &str,
    resources: &[&str],
    artifacts: &[&str],
) -> Invocation {
    core.begin_with_execution(
        attempt.into(),
        computation.into(),
        &resources.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
        &artifacts.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
        ExecutionKind::Deterministic,
    )
    .unwrap()
}
fn finish(core: &Coherence, attempt: &str, artifact: &str, value: &str) -> ComputationRecord {
    core.complete(&attempt.into(), artifact.into(), value.as_bytes().to_vec())
        .unwrap()
}
fn action(core: &Coherence, name: &str) -> PlanAction {
    core.plan()
        .unwrap()
        .steps
        .into_iter()
        .find(|s| s.computation.as_str() == name)
        .unwrap()
        .action
}
fn step(core: &Coherence, name: &str) -> PlanStep {
    core.plan()
        .unwrap()
        .steps
        .into_iter()
        .find(|s| s.computation.as_str() == name)
        .unwrap()
}

#[test]
fn unchanged_direct_transitive_and_independent_branches_are_explained() {
    let core = Coherence::new();
    assert_eq!(set(&core, "status", "v1"), VersionChange::Registered);
    set(&core, "credit", "v1");
    begin(&core, "elig-1", "eligibility", &["status"], &[]);
    finish(&core, "elig-1", "elig-art-1", "yes");
    begin(&core, "credit-1", "credit-check", &["credit"], &[]);
    finish(&core, "credit-1", "credit-art-1", "good");
    begin(
        &core,
        "rec-1",
        "recommendation",
        &[],
        &["elig-art-1", "credit-art-1"],
    );
    finish(&core, "rec-1", "rec-art-1", "yes");
    assert_eq!(set(&core, "status", "v1"), VersionChange::Unchanged);
    assert!(
        core.plan()
            .unwrap()
            .steps
            .iter()
            .all(|s| s.action == PlanAction::Reuse)
    );
    assert_eq!(set(&core, "status", "v2"), VersionChange::Changed);
    assert_eq!(action(&core, "eligibility"), PlanAction::Recompute);
    assert_eq!(action(&core, "recommendation"), PlanAction::Recompute);
    assert_eq!(action(&core, "credit-check"), PlanAction::Reuse);
    let cause = step(&core, "recommendation").causes.remove(0);
    assert_eq!(
        cause.path,
        vec![
            ComputationId::from("recommendation"),
            ComputationId::from("eligibility")
        ]
    );
    match cause.reason {
        InvalidationReason::ResourceChanged { observed, current } => {
            assert_eq!(
                (observed.version.as_str(), current.version.as_str()),
                ("v1", "v2")
            );
        }
        _ => panic!("wrong cause"),
    }
    let steps = core.plan().unwrap().steps;
    let position = |name| {
        steps
            .iter()
            .position(|s| s.computation.as_str() == name)
            .unwrap()
    };
    assert!(position("eligibility") < position("recommendation"));
    assert!(position("credit-check") < position("recommendation"));
    assert_eq!(core.plan().unwrap(), core.plan().unwrap());
}

#[test]
fn replacement_updates_provenance_even_when_output_is_equal() {
    let core = Coherence::new();
    set(&core, "status", "v1");
    set(&core, "credit", "v1");
    begin(&core, "a1", "assessment", &["status"], &[]);
    finish(&core, "a1", "old", "same");
    begin(&core, "down1", "downstream", &[], &["old"]);
    finish(&core, "down1", "down-old", "same");
    begin(&core, "a2", "assessment", &["credit"], &[]);
    let latest = finish(&core, "a2", "new", "same");
    assert!(
        matches!(&latest.invocation.dependencies[..], [Dependency::Resource(obs)] if obs.resource.as_str() == "credit")
    );
    assert_eq!(
        core.record(&"old".into()).unwrap().artifact.value,
        latest.artifact.value
    );
    let cause = step(&core, "downstream").causes.remove(0);
    assert!(
        matches!(cause.reason, InvalidationReason::ArtifactSuperseded { artifact, current } if artifact.as_str() == "old" && current.as_str() == "new")
    );
    set(&core, "status", "v2");
    assert_eq!(action(&core, "assessment"), PlanAction::Reuse);
    set(&core, "credit", "v2");
    assert_eq!(action(&core, "assessment"), PlanAction::Recompute);
}

#[test]
fn rejects_late_and_aba_results_and_stale_artifacts() {
    let core = Coherence::new();
    set(&core, "r", "v1");
    let snapshot = begin(&core, "late", "x", &["r"], &[]);
    set(&core, "r", "v2");
    set(&core, "r", "v1");
    assert_eq!(
        core.complete(&"late".into(), "lost".into(), vec![]),
        Err(Error::StaleDependency)
    );
    assert_eq!(
        core.record(&"lost".into()),
        Err(Error::UnknownArtifact("lost".into()))
    );
    let new = begin(&core, "fresh", "x", &["r"], &[]);
    assert_ne!(snapshot.dependencies, new.dependencies);
    finish(&core, "fresh", "valid", "ok");
    set(&core, "r", "v2");
    assert_eq!(
        core.begin("bad".into(), "y".into(), &[], &["valid".into()]),
        Err(Error::StaleDependency)
    );
}

#[test]
fn rejects_duplicate_attempts_artifacts_and_late_competing_attempts() {
    let core = Coherence::new();
    set(&core, "r", "v1");
    begin(&core, "one", "x", &["r"], &[]);
    begin(&core, "two", "x", &["r"], &[]);
    assert_eq!(
        core.begin("one".into(), "other".into(), &[], &[]),
        Err(Error::DuplicateAttempt("one".into()))
    );
    finish(&core, "one", "x1", "ok");
    assert_eq!(
        core.complete(&"one".into(), "x2".into(), vec![]),
        Err(Error::DuplicateAttempt("one".into()))
    );
    assert_eq!(
        core.complete(&"two".into(), "x2".into(), vec![]),
        Err(Error::SupersededAttempt)
    );
    begin(&core, "three", "y", &[], &[]);
    assert_eq!(
        core.complete(&"three".into(), "x1".into(), vec![]),
        Err(Error::DuplicateArtifact("x1".into()))
    );
}

#[test]
fn cycles_are_rejected_without_changing_registered_graph() {
    let core = Coherence::new();
    begin(&core, "a1", "a", &[], &[]);
    finish(&core, "a1", "a-old", "a");
    begin(&core, "b1", "b", &[], &["a-old"]);
    finish(&core, "b1", "b-old", "b");
    begin(&core, "a2", "a", &[], &["b-old"]);
    assert_eq!(
        core.complete(&"a2".into(), "a-new".into(), vec![]),
        Err(Error::Cycle)
    );
    assert!(
        core.plan()
            .unwrap()
            .steps
            .iter()
            .all(|s| s.action == PlanAction::Reuse)
    );
    assert_eq!(
        core.begin("self".into(), "a".into(), &[], &["a-old".into()]),
        Err(Error::Cycle)
    );
}

#[test]
fn updates_and_registration_are_serialized_and_duplicate_commit_has_one_winner() {
    let core = Arc::new(Coherence::new());
    set(&core, "r", "v1");
    begin(&core, "late", "x", &["r"], &[]);
    let ready = Arc::new(Barrier::new(3));
    let threads: Vec<_> = ["v2", "v3"]
        .into_iter()
        .map(|version| {
            let core = Arc::clone(&core);
            let ready = Arc::clone(&ready);
            thread::spawn(move || {
                ready.wait();
                set(&core, "r", version)
            })
        })
        .collect();
    ready.wait();
    for t in threads {
        assert_eq!(t.join().unwrap(), VersionChange::Changed);
    }
    assert_eq!(
        core.complete(&"late".into(), "late-art".into(), vec![]),
        Err(Error::StaleDependency)
    );
    begin(&core, "fresh", "x", &["r"], &[]);
    let barrier = Arc::new(Barrier::new(3));
    let commits: Vec<_> = ["first", "second"]
        .into_iter()
        .map(|id| {
            let core = Arc::clone(&core);
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                barrier.wait();
                core.complete(&"fresh".into(), id.into(), vec![])
            })
        })
        .collect();
    barrier.wait();
    let results: Vec<_> = commits.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Err(Error::DuplicateAttempt(_))))
            .count(),
        1
    );
    assert_eq!(action(&core, "x"), PlanAction::Reuse);
}

#[test]
fn rejects_missing_or_duplicate_inputs_without_reserving_attempt() {
    let core = Coherence::new();
    assert!(matches!(
        core.begin("a".into(), "x".into(), &["missing".into()], &[]),
        Err(Error::UnknownResource(_))
    ));
    set(&core, "r", "1");
    assert_eq!(
        core.begin("a".into(), "x".into(), &["r".into(), "r".into()], &[]),
        Err(Error::DuplicateDependency)
    );
    begin(&core, "a", "x", &["r"], &[]);
    finish(&core, "a", "out", "value");
}

#[test]
fn updates_racing_registration_never_leave_a_stale_result_reusable() {
    for _ in 0..100 {
        let core = Arc::new(Coherence::new());
        set(&core, "r", "v1");
        begin(&core, "attempt", "x", &["r"], &[]);
        let barrier = Arc::new(Barrier::new(3));
        let update_core = Arc::clone(&core);
        let update_barrier = Arc::clone(&barrier);
        let update = thread::spawn(move || {
            update_barrier.wait();
            set(&update_core, "r", "v2");
        });
        let commit_core = Arc::clone(&core);
        let commit_barrier = Arc::clone(&barrier);
        let commit = thread::spawn(move || {
            commit_barrier.wait();
            commit_core.complete(&"attempt".into(), "artifact".into(), vec![])
        });
        barrier.wait();
        update.join().unwrap();
        match commit.join().unwrap() {
            Ok(_) => assert_eq!(action(&core, "x"), PlanAction::Recompute),
            Err(Error::StaleDependency) => assert!(core.plan().unwrap().steps.is_empty()),
            other => panic!("unexpected race result: {other:?}"),
        }
    }
}

#[test]
fn late_result_rejected_when_an_upstream_artifact_becomes_stale() {
    let core = Coherence::new();
    set(&core, "source", "v1");
    begin(&core, "parent", "parent", &["source"], &[]);
    finish(&core, "parent", "parent-artifact", "parent");
    begin(&core, "child", "child", &[], &["parent-artifact"]);
    set(&core, "source", "v2");
    assert_eq!(
        core.complete(&"child".into(), "child-artifact".into(), vec![]),
        Err(Error::StaleDependency)
    );
    assert!(matches!(
        core.record(&"child-artifact".into()),
        Err(Error::UnknownArtifact(_))
    ));
}

#[test]
fn pending_result_rejected_if_an_equal_upstream_result_is_replaced() {
    let core = Coherence::new();
    set(&core, "source", "v1");
    begin(&core, "parent-1", "parent", &["source"], &[]);
    finish(&core, "parent-1", "first", "same");
    begin(&core, "child", "child", &[], &["first"]);
    begin(&core, "parent-2", "parent", &["source"], &[]);
    finish(&core, "parent-2", "second", "same");
    assert_eq!(
        core.complete(&"child".into(), "child-out".into(), vec![]),
        Err(Error::StaleDependency)
    );
    assert_eq!(action(&core, "parent"), PlanAction::Reuse);
}

#[test]
fn failed_recomputation_does_not_replace_last_artifact() {
    let core = Coherence::new();
    set(&core, "source", "v1");
    begin(&core, "first", "x", &["source"], &[]);
    finish(&core, "first", "old", "before");
    set(&core, "source", "v2");
    begin(&core, "second", "x", &["source"], &[]);
    set(&core, "source", "v3");
    assert_eq!(
        core.complete(&"second".into(), "new".into(), b"late".to_vec()),
        Err(Error::StaleDependency)
    );
    assert_eq!(step(&core, "x").artifact, ArtifactId::from("old"));
    assert_eq!(step(&core, "x").action, PlanAction::Recompute);
    assert_eq!(
        core.record(&"old".into()).unwrap().artifact.value,
        b"before"
    );
}

#[test]
fn multiple_changed_resources_are_all_explained_in_stable_order() {
    let core = Coherence::new();
    set(&core, "z", "1");
    set(&core, "a", "1");
    begin(&core, "attempt", "both", &["z", "a"], &[]);
    finish(&core, "attempt", "out", "value");
    set(&core, "z", "2");
    set(&core, "a", "2");
    let causes = step(&core, "both").causes;
    let resource_names: Vec<_> = causes
        .iter()
        .map(|cause| match &cause.reason {
            InvalidationReason::ResourceChanged { observed, .. } => observed.resource.as_str(),
            other => panic!("unexpected cause: {other:?}"),
        })
        .collect();
    assert_eq!(resource_names, ["a", "z"]);
}
