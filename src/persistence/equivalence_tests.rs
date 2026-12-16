use super::{codec, driver, model::*, sqlite::SqliteFoundation};
use crate::equivalence::*;
use crate::*;
use std::{
    path::PathBuf,
    sync::{
        Arc, Barrier,
        atomic::{AtomicU64, Ordering},
    },
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "co2-durable-eq-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn db(&self) -> PathBuf {
        self.0.join("state.db")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn config() -> LifecycleConfig {
    LifecycleConfig {
        retention: Some(RetentionPolicy::default()),
        ..Default::default()
    }
}
fn fresh(t: &Temp) -> Coherence {
    Coherence::create_durable_with_dependency_equivalence(
        t.db(),
        config(),
        EquivalenceLimits {
            max_witnesses: 4096,
            max_guard_entries: 1024,
        },
    )
    .unwrap()
}
fn image(c: &Coherence) -> DomainImage {
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .read()
        .unwrap()
}
fn consistent(c: &Coherence) {
    let s = c.state.lock().unwrap();
    let d = s.durable.as_ref().unwrap();
    assert_eq!(d.image, d.sqlite.read().unwrap());
    assert_eq!(
        d.image,
        DomainImage::capture(&s, d.image.identity.clone()).unwrap()
    );
    s.action_plan(PlanPolicy::default()).unwrap();
}
fn source(c: &Coherence, n: u64, value: &[u8]) {
    let a = format!("a{n}");
    c.begin_with_execution(
        a.clone().into(),
        "A".into(),
        &["data".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&a.into(), format!("A{n}").into(), value.to_vec())
        .unwrap();
}
fn consumer(
    c: &Coherence,
    attempt: &str,
    node: &str,
    input: &str,
    artifact: &str,
    mode: DependencySemantics,
) {
    c.begin_contracted(
        attempt.into(),
        node.into(),
        &["code".into()],
        &[input.into()],
        DependencyStrategy::InvocationLevel,
        ExecutionKind::Deterministic,
        &[TrustedOutputContract {
            output: OutputId::default(),
            artifact_inputs: vec![(input.into(), mode)],
            mandatory_controls: vec!["code".into()],
        }],
    )
    .unwrap();
    c.complete(&attempt.into(), artifact.into(), vec![0, 255, 0, 7])
        .unwrap();
}
fn setup(c: &Coherence) {
    c.register_resource("data".into(), "1".into()).unwrap();
    c.register_mandatory_resource("code".into(), "1".into())
        .unwrap();
    source(c, 1, b"same");
    consumer(c, "b1", "B", "A1", "B1", DependencySemantics::ExactBytes);
}
fn recover(t: &Temp) -> Coherence {
    let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
    assert_eq!(
        c.authority_status().unwrap().readiness,
        AuthorityReadiness::RecoveryRequired
    );
    for r in c.authority_status().unwrap().pending_sources {
        c.reconcile_source(r, "rechecked".into()).unwrap();
    }
    c.acknowledge_durable_equivalence_recovery().unwrap();
    c
}
#[test]
fn durable_contract_witness_original_and_current_support_roundtrip() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    let original = c.record(&"B1".into()).unwrap();
    source(&c, 2, b"same");
    assert!(matches!(
        c.reconcile_reuse(&"B1".into()).unwrap(),
        ReconciliationOutcome::Reconciled(_)
    ));
    assert_eq!(c.record(&"B1".into()).unwrap(), original);
    let before = image(&c);
    assert_eq!(
        codec::decode::<DomainImage>(&codec::encode(&before).unwrap()).unwrap(),
        before
    );
    consistent(&c);
    drop(c);
    assert!(Coherence::open_durable(t.db()).is_err());
    let c = recover(&t);
    assert_eq!(c.record(&"B1".into()).unwrap(), original);
    assert!(c.continuity_witness(&"B1".into(), 2).unwrap().is_some());
    assert_eq!(
        c.current_validity(&"B1".into()).unwrap().basis,
        ValidityBasis::ValueContinuity { epoch: 2 }
    );
    assert_eq!(
        c.artifact_status(&"B1".into()).unwrap(),
        ArtifactStatus::Current(ContextValidity::Stale)
    );
    consistent(&c);
}
#[test]
fn constant_outputs_do_not_become_ready_merely_by_reopening() {
    let t = Temp::new();
    let c = fresh(&t);
    c.begin_with_execution(
        "a".into(),
        "constant".into(),
        &[],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&"a".into(), "out".into(), vec![1]).unwrap();
    drop(c);
    let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
    assert!(c.authority_status().unwrap().pending_sources.is_empty());
    assert!(matches!(c.plan_actions(), Err(Error::RecoveryRequired)));
    c.acknowledge_durable_equivalence_recovery().unwrap();
    assert_eq!(c.plan_actions().unwrap().steps[0].action, PlanAction::Reuse);
}
#[test]
fn pending_capture_is_durable_full_snapshot_and_late_results_reject() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    c.begin_contracted(
        "late".into(),
        "late".into(),
        &["code".into()],
        &["A1".into()],
        DependencyStrategy::InvocationLevel,
        ExecutionKind::Deterministic,
        &[TrustedOutputContract {
            output: OutputId::default(),
            artifact_inputs: vec![("A1".into(), DependencySemantics::ExactBytes)],
            mandatory_controls: vec!["code".into()],
        }],
    )
    .unwrap();
    assert!(
        image(&c)
            .equivalence
            .unwrap()
            .pending
            .contains_key(&"late".into())
    );
    source(&c, 2, b"same");
    assert!(matches!(
        c.complete(&"late".into(), "late-result".into(), vec![1]),
        Err(Error::StaleDependency)
    ));
    assert!(matches!(
        c.record(&"late-result".into()),
        Err(Error::UnknownArtifact(_))
    ));
    consistent(&c);
    drop(c);
    let c = recover(&t);
    assert!(
        c.complete(&"late".into(), "old-boot".into(), vec![1])
            .is_err()
    );
    assert_eq!(
        c.historical_attempt(&"late".into()).unwrap().state,
        HistoricalAttemptState::Abandoned
    );
}
#[test]
fn witness_collection_weak_predecessors_and_impossible_budget_are_atomic() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    for n in 2..6 {
        source(&c, n, b"same");
        c.reconcile_reuse(&"B1".into()).unwrap();
    }
    let before = image(&c);
    assert!(c.collect_with_witness_budget(0).is_err());
    assert_eq!(image(&c), before);
    c.collect_with_witness_budget(1).unwrap();
    let after = image(&c);
    assert_eq!(after.equivalence.as_ref().unwrap().witnesses.len(), 1);
    assert!(c.continuity_witness(&"B1".into(), 2).unwrap().is_none());
    let w = c.continuity_witness(&"B1".into(), 5).unwrap().unwrap();
    assert_eq!(w.previous_epoch, 4);
    assert!(c.continuity_witness(&"B1".into(), 4).unwrap().is_none());
    assert_eq!(
        before.equivalence.unwrap().heads,
        after.equivalence.as_ref().unwrap().heads
    );
    consistent(&c);
    drop(c);
    let c = recover(&t);
    assert_eq!(image(&c).equivalence.unwrap().witnesses.len(), 1);
}
fn reject(c: &Coherence) {
    c.state.lock().unwrap().durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TRIGGER reject_eq BEFORE INSERT ON main.foundation_sections BEGIN SELECT RAISE(ABORT,'test rollback'); END").unwrap();
}
fn allow(c: &Coherence) {
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute_batch("DROP TRIGGER reject_eq")
        .unwrap();
}
#[test]
fn confirmed_rollback_never_installs_contract_witness_or_collection() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    source(&c, 2, b"same");
    let before = image(&c);
    reject(&c);
    assert!(matches!(
        c.reconcile_reuse(&"B1".into()),
        Err(EquivalenceError::Core(Error::StorageRolledBack))
    ));
    assert_eq!(image(&c), before);
    assert!(c.continuity_witness(&"B1".into(), 2).unwrap().is_none());
    allow(&c);
    c.reconcile_reuse(&"B1".into()).unwrap();
    source(&c, 3, b"same");
    c.reconcile_reuse(&"B1".into()).unwrap();
    let before = image(&c);
    reject(&c);
    assert!(matches!(c.collect(), Err(Error::StorageRolledBack)));
    assert_eq!(image(&c), before);
    allow(&c);
    consistent(&c);
}
#[test]
fn ambiguous_commit_faults_and_recovery_preserves_committed_witness() {
    for injection in [
        driver::Inject::AmbiguousAfterCommit,
        driver::Inject::Materialization,
    ] {
        let t = Temp::new();
        let c = fresh(&t);
        setup(&c);
        source(&c, 2, b"same");
        c.state.lock().unwrap().durable.as_mut().unwrap().inject = injection;
        assert!(c.reconcile_reuse(&"B1".into()).is_err());
        assert!(matches!(c.plan_actions(), Err(Error::AuthorityFaulted)));
        assert_eq!(image(&c).equivalence.unwrap().witnesses.len(), 1);
        drop(c);
        let c = recover(&t);
        assert!(c.continuity_witness(&"B1".into(), 2).unwrap().is_some());
    }
}
#[test]
fn mixed_transitive_mandatory_aba_survives_collection_and_intermediates() {
    for depth in [1, 2, 4] {
        let t = Temp::new();
        let c = fresh(&t);
        c.register_resource("data".into(), "1".into()).unwrap();
        c.register_mandatory_resource("code".into(), "1".into())
            .unwrap();
        c.register_mandatory_resource("policy".into(), "1".into())
            .unwrap();
        source(&c, 1, b"same");
        let mut input = "A1".to_owned();
        for i in 0..depth {
            let id = format!("D{i}-1");
            consumer(
                &c,
                &format!("d{i}-1"),
                &format!("D{i}"),
                &input,
                &id,
                if i % 2 == 0 {
                    DependencySemantics::ArtifactVersion
                } else {
                    DependencySemantics::ExactBytes
                },
            );
            input = id;
        }
        consumer(&c, "z1", "Z", &input, "Z1", DependencySemantics::ExactBytes);
        c.begin_with_execution(
            "ind".into(),
            "independent".into(),
            &[],
            &[],
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete(&"ind".into(), "ind".into(), vec![0]).unwrap();
        c.begin_with_execution(
            "a2".into(),
            "A".into(),
            &["data".into(), "policy".into()],
            &[],
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete(&"a2".into(), "A2".into(), b"same".to_vec())
            .unwrap();
        source(&c, 3, b"same");
        c.collect().unwrap();
        let mut input = "A3".to_owned();
        for i in 0..depth {
            let id = format!("D{i}-2");
            consumer(
                &c,
                &format!("d{i}-2"),
                &format!("D{i}"),
                &input,
                &id,
                if i % 2 == 0 {
                    DependencySemantics::ArtifactVersion
                } else {
                    DependencySemantics::ExactBytes
                },
            );
            input = id;
        }
        assert!(matches!(
            c.reconcile_reuse(&"Z1".into()),
            Err(EquivalenceError::Ineligible(
                ReuseRejection::MandatoryControlChanged
            ))
        ));
        assert_eq!(
            c.artifact_status(&"ind".into()).unwrap(),
            ArtifactStatus::Current(ContextValidity::Valid)
        );
        consistent(&c);
    }
}
#[test]
fn corrupt_missing_required_support_and_fabricated_witness_are_rejected() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    source(&c, 2, b"same");
    c.reconcile_reuse(&"B1".into()).unwrap();
    let baseline = image(&c);
    let mut i = baseline.clone();
    i.equivalence.as_mut().unwrap().witnesses.clear();
    assert!(i.validate().is_err());
    let mut i = baseline.clone();
    let w = i
        .equivalence
        .as_mut()
        .unwrap()
        .witnesses
        .values_mut()
        .next()
        .unwrap();
    w.effective_dependencies.clear();
    w.artifact_bindings.clear();
    assert!(i.validate().is_err());
    let mut i = baseline.clone();
    i.equivalence
        .as_mut()
        .unwrap()
        .records
        .get_mut(&"B1".into())
        .unwrap()
        .contract = None;
    assert!(i.validate().is_err());
    let bytes = codec::encode(&DependencySemantics::ExactBytes).unwrap();
    assert_eq!(
        codec::decode::<DependencySemantics>(&bytes).unwrap(),
        DependencySemantics::ExactBytes
    );
    assert!(codec::decode::<DependencySemantics>(&[2]).is_err());
}
#[test]
fn exact_unsigned_coordinates_and_unsupported_codec_are_fenced() {
    let n = OutputCoordinates {
        artifact_generation: u64::MAX,
        value_revision: u64::MAX,
        continuity_epoch: u64::MAX,
        mandatory_guard_revision: u64::MAX,
    };
    assert_eq!(
        codec::decode::<OutputCoordinates>(&codec::encode(&n).unwrap()).unwrap(),
        n
    );
    let t = Temp::new();
    let c = fresh(&t);
    let sql = c.state.lock().unwrap();
    assert_eq!(
        sql.durable
            .as_ref()
            .unwrap()
            .sqlite
            .raw()
            .query_row("SELECT record_codec FROM foundation_meta", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        3
    );
    sql.durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute("UPDATE foundation_meta SET record_codec=99", [])
        .unwrap();
    drop(sql);
    drop(c);
    assert!(Coherence::open_durable_with_dependency_equivalence(t.db()).is_err());
}
#[test]
fn strict_format_and_explicit_open_modes_remain_separate() {
    let t = Temp::new();
    let c = Coherence::create_durable(t.db(), config()).unwrap();
    assert_eq!(image(&c).record_codec(), 2);
    drop(c);
    assert!(Coherence::open_durable_with_dependency_equivalence(t.db()).is_err());
    let c = Coherence::open_durable(t.db()).unwrap();
    assert_eq!(image(&c).identity.boot, 2);
    assert_eq!(
        c.authority_status().unwrap().readiness,
        AuthorityReadiness::Ready
    );
}
#[test]
fn concurrent_update_publication_and_reconciliation_are_serialized() {
    for _ in 0..4 {
        let t = Temp::new();
        let c = Arc::new(fresh(&t));
        setup(&c);
        source(&c, 2, b"same");
        let gate = Arc::new(Barrier::new(3));
        let a = c.clone();
        let g = gate.clone();
        let one = std::thread::spawn(move || {
            g.wait();
            a.reconcile_reuse(&"B1".into())
        });
        let a = c.clone();
        let g = gate.clone();
        let two = std::thread::spawn(move || {
            g.wait();
            a.register_resource("data".into(), "2".into())
        });
        gate.wait();
        let _ = one.join().unwrap();
        two.join().unwrap().unwrap();
        assert_eq!(
            c.artifact_status(&"B1".into()).unwrap(),
            ArtifactStatus::Current(ContextValidity::Stale)
        );
        consistent(&c);
    }
}
#[test]
fn generated_durable_and_memory_traces_agree() {
    for seed in 1..5u64 {
        let t = Temp::new();
        let d = fresh(&t);
        let m = Coherence::with_dependency_equivalence(
            config(),
            EquivalenceLimits {
                max_witnesses: 4096,
                max_guard_entries: 1024,
            },
        )
        .unwrap();
        setup(&d);
        setup(&m);
        let mut x = seed;
        for n in 2..14 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            let value = if x >> 63 == 0 {
                b"same".as_slice()
            } else {
                b"changed".as_slice()
            };
            for c in [&d, &m] {
                source(c, n, value);
                let _ = c.reconcile_reuse(&"B1".into());
                if n % 3 == 0 {
                    c.collect().unwrap();
                }
            }
            assert_eq!(d.plan_actions().unwrap(), m.plan_actions().unwrap());
            assert_eq!(
                d.current_validity(&"B1".into()).unwrap(),
                m.current_validity(&"B1".into()).unwrap()
            );
            assert_eq!(
                d.equivalence_statistics().unwrap(),
                m.equivalence_statistics().unwrap()
            );
            consistent(&d);
        }
    }
}

#[test]
fn multioutput_atomicity_independent_value_revisions_and_full_snapshot() {
    let t = Temp::new();
    let c = fresh(&t);
    c.register_mandatory_resource("code".into(), "1".into())
        .unwrap();
    for (attempt, x, y) in [("one", 1, 2), ("two", 3, 2)] {
        c.begin_contracted(
            attempt.into(),
            "multi".into(),
            &["code".into()],
            &[],
            DependencyStrategy::InvocationLevel,
            ExecutionKind::Deterministic,
            &["x", "y"].map(|name| TrustedOutputContract {
                output: name.into(),
                artifact_inputs: vec![],
                mandatory_controls: vec!["code".into()],
            }),
        )
        .unwrap();
        let out = |name: &str, value| OutputSubmission {
            output: name.into(),
            artifact: format!("{name}-{attempt}").into(),
            value: vec![value],
            declaration: None,
        };
        let before = image(&c);
        reject(&c);
        assert!(matches!(
            c.complete_outputs(&attempt.into(), vec![out("x", x), out("y", y)]),
            Err(Error::StorageRolledBack)
        ));
        assert_eq!(image(&c), before);
        allow(&c);
        c.complete_outputs(&attempt.into(), vec![out("x", x), out("y", y)])
            .unwrap();
    }
    assert_eq!(
        c.current_validity(&"x-two".into())
            .unwrap()
            .coordinates
            .value_revision,
        2
    );
    assert_eq!(
        c.current_validity(&"y-two".into())
            .unwrap()
            .coordinates
            .value_revision,
        1
    );
    consistent(&c);
}
#[test]
fn pending_old_witness_is_pinned_until_abandonment_and_recovery() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    source(&c, 2, b"same");
    c.reconcile_reuse(&"B1".into()).unwrap();
    c.begin_with_execution(
        "pending".into(),
        "pending".into(),
        &[],
        &["B1".into()],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    source(&c, 3, b"same");
    c.reconcile_reuse(&"B1".into()).unwrap();
    c.collect().unwrap();
    assert!(c.continuity_witness(&"B1".into(), 2).unwrap().is_some());
    let before = image(&c);
    assert!(c.collect_with_witness_budget(1).is_err());
    assert_eq!(before, image(&c));
    c.abandon(&"pending".into()).unwrap();
    c.collect_with_witness_budget(1).unwrap();
    assert!(c.continuity_witness(&"B1".into(), 2).unwrap().is_none());
    consistent(&c);
}
#[test]
fn changed_bytes_a_to_b_to_a_never_restore_value_eligibility() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    source(&c, 2, b"different");
    source(&c, 3, b"same");
    assert_eq!(
        c.current_validity(&"A3".into())
            .unwrap()
            .coordinates
            .value_revision,
        3
    );
    assert!(matches!(
        c.reconcile_reuse(&"B1".into()),
        Err(EquivalenceError::Ineligible(ReuseRejection::ValueChanged))
    ));
    consistent(&c);
}
#[test]
fn guard_closure_corruption_and_coordinate_regression_fail_closed() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    let before = image(&c);
    let mut invalid = before.clone();
    invalid
        .equivalence
        .as_mut()
        .unwrap()
        .records
        .get_mut(&"B1".into())
        .unwrap()
        .guards
        .clear();
    assert!(invalid.validate().is_err());
    source(&c, 2, b"same");
    c.reconcile_reuse(&"B1".into()).unwrap();
    let after = image(&c);
    let mut regressed = after.clone();
    regressed.identity.revision += 1;
    let eq = regressed.equivalence.as_mut().unwrap();
    eq.heads
        .get_mut(&("B".into(), OutputId::default()))
        .unwrap()
        .continuity_epoch = 1;
    assert!(
        c.state
            .lock()
            .unwrap()
            .durable
            .as_mut()
            .unwrap()
            .sqlite
            .replace_bound(after.identity.revision, &regressed, Some(&after))
            .is_err()
    );
    assert_eq!(image(&c), after);
}
#[test]
fn provider_reenrollment_is_required_before_explicit_recovery_ack() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    c.enroll_local(
        "provider".into(),
        "1".into(),
        std::collections::BTreeMap::from([("profile".into(), "1".into())]),
    )
    .unwrap();
    drop(c);
    let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
    for r in c.authority_status().unwrap().pending_sources {
        c.reconcile_source(r, "1".into()).unwrap();
    }
    assert!(matches!(
        c.acknowledge_durable_equivalence_recovery(),
        Err(Error::InvalidReconciliation)
    ));
    c.revoke_provider("provider").unwrap();
    c.acknowledge_durable_equivalence_recovery().unwrap();
    consistent(&c);
}
#[test]
fn exhausted_recovery_revision_never_wraps_or_changes_store() {
    let t = Temp::new();
    let c = fresh(&t);
    let mut state = image(&c);
    drop(c);
    std::fs::remove_file(t.db()).unwrap();
    state.identity.revision = u64::MAX;
    let sql = SqliteFoundation::create(&t.db(), &state).unwrap();
    drop(sql);
    assert!(matches!(
        Coherence::open_durable_with_dependency_equivalence(t.db()),
        Err(Error::GenerationExhausted)
    ));
    assert_eq!(
        SqliteFoundation::open(&t.db())
            .unwrap()
            .read()
            .unwrap()
            .identity
            .revision,
        u64::MAX
    );
}

#[test]
fn historical_human_and_irreversible_semantics_survive_witnesses_and_recovery() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    for (name, input, kind) in [
        ("approval", "B1", ExecutionKind::HumanDecision),
        ("funding", "approval", ExecutionKind::IrreversibleOperation),
    ] {
        c.begin_with_execution(name.into(), name.into(), &[], &[input.into()], kind)
            .unwrap();
        c.complete(&name.into(), name.into(), vec![0]).unwrap();
    }
    let approval = c.record(&"approval".into()).unwrap();
    source(&c, 2, b"same");
    c.reconcile_reuse(&"B1".into()).unwrap();
    let plan = c.plan_actions().unwrap();
    assert_eq!(
        plan.steps
            .iter()
            .find(|s| s.computation.as_str() == "approval")
            .unwrap()
            .action,
        PlanAction::Revalidate
    );
    assert_eq!(
        plan.steps
            .iter()
            .find(|s| s.computation.as_str() == "funding")
            .unwrap()
            .action,
        PlanAction::Escalate
    );
    let before = image(&c);
    assert!(c.reconcile_reuse(&"approval".into()).is_err());
    assert_eq!(image(&c), before);
    drop(c);
    let c = recover(&t);
    assert_eq!(c.record(&"approval".into()).unwrap(), approval);
    assert_eq!(
        c.plan_actions()
            .unwrap()
            .steps
            .iter()
            .find(|s| s.computation.as_str() == "funding")
            .unwrap()
            .action,
        PlanAction::Escalate
    );
}
#[test]
fn dependency_strategy_assurance_is_not_upgraded_by_durable_equivalence() {
    for (strategy, assurance) in [
        (
            DependencyStrategy::InvocationLevel,
            DependencyAssurance::InvocationLevel,
        ),
        (
            DependencyStrategy::ExplicitStructured,
            DependencyAssurance::MissingDeclarationFallback,
        ),
        (
            DependencyStrategy::RuntimeEnforced,
            DependencyAssurance::RuntimeObservedFallback,
        ),
    ] {
        let t = Temp::new();
        let c = fresh(&t);
        setup(&c);
        c.begin_contracted(
            "strategy".into(),
            "strategy".into(),
            &["code".into()],
            &["A1".into()],
            strategy,
            ExecutionKind::Deterministic,
            &[TrustedOutputContract {
                output: OutputId::default(),
                artifact_inputs: vec![("A1".into(), DependencySemantics::ExactBytes)],
                mandatory_controls: vec!["code".into()],
            }],
        )
        .unwrap();
        c.complete(&"strategy".into(), "strategy".into(), vec![1])
            .unwrap();
        source(&c, 2, b"same");
        c.reconcile_reuse(&"strategy".into()).unwrap();
        assert_eq!(
            c.record(&"strategy".into()).unwrap().provenance.assurance,
            assurance
        );
        consistent(&c);
    }
}
#[test]
fn collected_witness_cannot_be_reintroduced_below_retained_epoch_floor() {
    let t = Temp::new();
    let c = Coherence::create_durable_with_dependency_equivalence(
        t.db(),
        LifecycleConfig {
            retention: Some(RetentionPolicy {
                historical_artifacts: 64,
                terminal_attempts: 64,
            }),
            ..Default::default()
        },
        EquivalenceLimits::default(),
    )
    .unwrap();
    setup(&c);
    source(&c, 2, b"same");
    c.reconcile_reuse(&"B1".into()).unwrap();
    let old = image(&c).equivalence.unwrap().witnesses[&("B1".into(), 2)].clone();
    source(&c, 3, b"same");
    c.reconcile_reuse(&"B1".into()).unwrap();
    c.collect().unwrap();
    let before = image(&c);
    assert!(
        !before
            .equivalence
            .as_ref()
            .unwrap()
            .witnesses
            .contains_key(&("B1".into(), 2))
    );
    let mut after = before.clone();
    after.identity.revision += 1;
    after
        .equivalence
        .as_mut()
        .unwrap()
        .witnesses
        .insert(("B1".into(), 2), old);
    assert!(after.validate().is_ok());
    assert!(
        c.state
            .lock()
            .unwrap()
            .durable
            .as_mut()
            .unwrap()
            .sqlite
            .replace_bound(before.identity.revision, &after, Some(&before))
            .is_err()
    );
    assert_eq!(image(&c), before);
}
#[test]
fn source_omitted_by_structured_output_still_fences_late_publication() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    c.register_resource("unread".into(), "1".into()).unwrap();
    c.begin_contracted(
        "omission".into(),
        "omission".into(),
        &["code".into(), "unread".into()],
        &["A1".into()],
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::Deterministic,
        &[TrustedOutputContract {
            output: OutputId::default(),
            artifact_inputs: vec![("A1".into(), DependencySemantics::ExactBytes)],
            mandatory_controls: vec!["code".into()],
        }],
    )
    .unwrap();
    c.register_resource("unread".into(), "2".into()).unwrap();
    let before = image(&c);
    assert!(matches!(
        c.complete_outputs(
            &"omission".into(),
            vec![OutputSubmission {
                output: OutputId::default(),
                artifact: "omitted-result".into(),
                value: vec![1],
                declaration: Some(Declaration {
                    source: DeclarationSource::Developer,
                    dependencies: vec![
                        DependencyRef::Resource("code".into()),
                        DependencyRef::Artifact("A1".into())
                    ]
                })
            }]
        ),
        Err(Error::StaleDependency)
    ));
    assert_eq!(image(&c), before);
}

#[test]
#[ignore = "isolated child used by durable equivalence commit smoke"]
fn equivalence_crash_worker() {
    let path = std::path::PathBuf::from(std::env::var("CO2_EQ_CRASH_DB").unwrap());
    let c = Coherence::create_durable_with_dependency_equivalence(
        path,
        config(),
        EquivalenceLimits::default(),
    )
    .unwrap();
    c.state
        .lock()
        .unwrap()
        .durable
        .as_mut()
        .unwrap()
        .sqlite
        .pause_enabled = false;
    setup(&c);
    source(&c, 2, b"same");
    c.state
        .lock()
        .unwrap()
        .durable
        .as_mut()
        .unwrap()
        .sqlite
        .pause_enabled = true;
    c.reconcile_reuse(&"B1".into()).unwrap();
    panic!("crash point was not reached");
}
#[test]
fn sigkill_reconciliation_before_and_after_commit_is_whole() {
    for (point, epoch, witnesses) in [("before_commit", 1, 0), ("after_commit", 2, 1)] {
        let t = Temp::new();
        let marker = t.0.join("ready");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "persistence::equivalence_tests::equivalence_crash_worker",
            ])
            .env("CO2_EQ_CRASH_DB", t.db())
            .env("CO2_PRIVATE_CRASH_MARKER", &marker)
            .env("CO2_PRIVATE_CRASH_POINT", point)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !marker.exists() {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("child exited before marker: {status}");
            }
            if std::time::Instant::now() > deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("crash marker timeout");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
        let i = image(&c);
        assert_eq!(
            i.equivalence.as_ref().unwrap().heads[&("B".into(), OutputId::default())]
                .continuity_epoch,
            epoch
        );
        assert_eq!(i.equivalence.as_ref().unwrap().witnesses.len(), witnesses);
        assert!(matches!(c.plan_actions(), Err(Error::RecoveryRequired)));
    }
}

mod fault_qualification;
