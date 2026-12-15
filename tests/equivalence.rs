#![cfg(feature = "dependency-equivalence")]
use co2_core::equivalence::*;
use co2_core::*;
use std::sync::{Arc, Barrier};

fn core() -> Coherence {
    let c = Coherence::with_dependency_equivalence(
        LifecycleConfig::default(),
        EquivalenceLimits {
            max_witnesses: 100_000,
            max_guard_entries: 4096,
        },
    )
    .unwrap();
    c.register_mandatory_resource("code".into(), "v1".into())
        .unwrap();
    c.register_mandatory_resource("policy".into(), "p1".into())
        .unwrap();
    c.register_resource("data".into(), "d1".into()).unwrap();
    c.register_resource("other".into(), "o1".into()).unwrap();
    c
}
#[allow(clippy::too_many_arguments)]
fn publish(
    c: &Coherence,
    name: &str,
    serial: u64,
    parent: Option<&str>,
    mode: DependencySemantics,
    policy: bool,
    value: &[u8],
) -> String {
    let attempt = AttemptId::from(format!("{name}-attempt-{serial}"));
    let artifact = format!("{name}-artifact-{serial}");
    let mut resources = vec!["code".into()];
    if parent.is_none() {
        resources.push("data".into());
    }
    if policy {
        resources.push("policy".into());
    }
    let artifacts = parent
        .iter()
        .map(|a| ArtifactId::from(*a))
        .collect::<Vec<_>>();
    if mode == DependencySemantics::ExactBytes {
        c.begin_contracted(
            attempt.clone(),
            name.into(),
            &resources,
            &artifacts,
            DependencyStrategy::InvocationLevel,
            ExecutionKind::Deterministic,
            &[TrustedOutputContract {
                output: OutputId::default(),
                artifact_inputs: vec![(parent.unwrap().into(), mode)],
                mandatory_controls: vec!["code".into()],
            }],
        )
        .unwrap();
    } else {
        c.begin_with_execution(
            attempt.clone(),
            name.into(),
            &resources,
            &artifacts,
            ExecutionKind::Deterministic,
        )
        .unwrap();
    }
    c.complete(&attempt, artifact.clone().into(), value.to_vec())
        .unwrap();
    artifact
}
fn status(c: &Coherence, a: &str) -> CurrentValidity {
    c.current_validity(&a.into()).unwrap()
}
fn action(c: &Coherence, comp: &str) -> PlanAction {
    c.plan_actions()
        .unwrap()
        .steps
        .into_iter()
        .find(|s| s.computation.as_str() == comp)
        .unwrap()
        .action
}

#[test]
fn equal_values_append_witnesses_without_rewriting_history_or_strict_children() {
    let c = core();
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    let b = publish(
        &c,
        "B",
        1,
        Some(&a),
        DependencySemantics::ExactBytes,
        false,
        b"derived",
    );
    let strict = publish(
        &c,
        "strict",
        1,
        Some(&b),
        DependencySemantics::ArtifactVersion,
        false,
        b"strict",
    );
    let child = publish(
        &c,
        "value",
        1,
        Some(&b),
        DependencySemantics::ExactBytes,
        false,
        b"value",
    );
    let original = c.record(&b.clone().into()).unwrap();
    let captured = status(&c, &b);
    publish(
        &c,
        "A",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    assert_eq!(action(&c, "B"), PlanAction::Recompute); // Plans perform no reconciliation.
    let assessment = c.assess_reuse(&b.clone().into()).unwrap();
    assert_eq!(assessment.context_validity, ContextValidity::Stale);
    assert_eq!(
        assessment.eligibility,
        ReuseEligibility::ReconciliationEligible
    );
    let outcome = c.reconcile_reuse(&b.clone().into()).unwrap();
    let ReconciliationOutcome::Reconciled(witness) = outcome else {
        panic!()
    };
    assert_eq!(witness.epoch, 2);
    assert_eq!(c.record(&b.clone().into()).unwrap(), original);
    assert_eq!(
        status(&c, &b).captured_artifact_bindings,
        captured.captured_artifact_bindings
    );
    assert_eq!(status(&c, &b).contract, captured.contract);
    assert_eq!(status(&c, &b).coordinates.artifact_generation, 1);
    assert_eq!(status(&c, &b).coordinates.value_revision, 1);
    assert!(!status(&c, &b).original_snapshot_current);
    assert_eq!(
        status(&c, &b).basis,
        ValidityBasis::ValueContinuity { epoch: 2 }
    );
    assert_eq!(action(&c, "B"), PlanAction::Reuse);
    assert_eq!(action(&c, "strict"), PlanAction::Recompute);
    let detail = c.plan().unwrap();
    assert!(
        detail
            .steps
            .iter()
            .find(|s| s.artifact.as_str() == strict)
            .unwrap()
            .causes
            .iter()
            .any(|cause| matches!(
                cause.reason,
                InvalidationReason::ContextContinuityChanged { .. }
            ))
    );
    c.reconcile_reuse(&child.clone().into()).unwrap();
    assert_eq!(action(&c, "value"), PlanAction::Reuse);
    assert_eq!(
        c.continuity_witness(&b.clone().into(), 2).unwrap(),
        Some(witness)
    );
    assert_eq!(
        c.reconcile_reuse(&b.into()).unwrap(),
        ReconciliationOutcome::Unchanged
    );
}

#[test]
fn transitive_mandatory_aba_crosses_all_mixed_edges_without_global_invalidation() {
    for depth in 1..=4 {
        for mask in 0..1usize << depth {
            let c = core();
            let a = publish(
                &c,
                "A",
                1,
                None,
                DependencySemantics::ArtifactVersion,
                false,
                b"same",
            );
            c.begin_with_execution(
                "j1".into(),
                "independent".into(),
                &["other".into()],
                &[],
                ExecutionKind::Deterministic,
            )
            .unwrap();
            c.complete(&"j1".into(), "J".into(), b"untouched".to_vec())
                .unwrap();
            let independent = status(&c, "J");
            let mut parent = a;
            let mut chain = Vec::new();
            for i in 0..depth {
                let name = format!("mid-{i}");
                let mode = if mask & (1 << i) == 0 {
                    DependencySemantics::ArtifactVersion
                } else {
                    DependencySemantics::ExactBytes
                };
                parent = publish(&c, &name, 1, Some(&parent), mode, false, b"same");
                chain.push((name, mode));
            }
            let target = publish(
                &c,
                "target",
                1,
                Some(&parent),
                DependencySemantics::ExactBytes,
                false,
                b"same",
            );
            publish(
                &c,
                "A",
                2,
                None,
                DependencySemantics::ArtifactVersion,
                true,
                b"same",
            );
            let mut parent = publish(
                &c,
                "A",
                3,
                None,
                DependencySemantics::ArtifactVersion,
                false,
                b"same",
            );
            assert_eq!(status(&c, &parent).coordinates.mandatory_guard_revision, 3);
            for (name, mode) in chain {
                parent = publish(&c, &name, 2, Some(&parent), mode, false, b"same");
                assert_eq!(status(&c, &parent).coordinates.mandatory_guard_revision, 2);
                assert_eq!(status(&c, &parent).coordinates.value_revision, 1);
            }
            assert_eq!(
                c.assess_reuse(&target.clone().into()).unwrap().eligibility,
                ReuseEligibility::Ineligible(ReuseRejection::MandatoryControlChanged)
            );
            assert!(c.reconcile_reuse(&target.into()).is_err());
            assert_eq!(status(&c, "J"), independent);
            assert_eq!(action(&c, "independent"), PlanAction::Reuse);
        }
    }
}

#[test]
fn already_valid_context_is_not_already_reusable_when_prerequisites_block() {
    let c = core();
    c.begin("u".into(), "unknown".into(), &[], &[]).unwrap();
    c.complete(&"u".into(), "U".into(), vec![]).unwrap();
    let b = publish(
        &c,
        "B",
        1,
        Some("U"),
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    let assessment = c.assess_reuse(&b.clone().into()).unwrap();
    assert_eq!(assessment.context_validity, ContextValidity::Valid);
    assert_eq!(assessment.action, PlanAction::Block);
    assert_eq!(
        assessment.eligibility,
        ReuseEligibility::Ineligible(ReuseRejection::PrerequisiteNotReady)
    );
    assert!(c.reconcile_reuse(&b.clone().into()).is_err());
    assert_eq!(status(&c, &b).coordinates.continuity_epoch, 1);
}

#[test]
fn changed_paths_allow_equal_bytes_but_value_aba_never_revives_history() {
    let c = core();
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    let b = publish(
        &c,
        "B",
        1,
        Some(&a),
        DependencySemantics::ExactBytes,
        false,
        b"B",
    );
    c.begin_with_execution(
        "a2".into(),
        "A".into(),
        &["code".into(), "other".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&"a2".into(), "A2".into(), b"A".to_vec())
        .unwrap();
    c.reconcile_reuse(&b.clone().into()).unwrap();
    publish(
        &c,
        "A",
        3,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"different",
    );
    publish(
        &c,
        "A",
        4,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    assert_eq!(
        c.assess_reuse(&b.into()).unwrap().eligibility,
        ReuseEligibility::Ineligible(ReuseRejection::ValueChanged)
    );
}

#[test]
fn continuity_changes_reject_full_pending_snapshots_and_scoped_reads() {
    let c = core();
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    let b = publish(
        &c,
        "B",
        1,
        Some(&a),
        DependencySemantics::ExactBytes,
        false,
        b"B",
    );
    c.begin_with_execution(
        "late".into(),
        "late".into(),
        &[],
        &[b.clone().into()],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    publish(
        &c,
        "A",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    c.reconcile_reuse(&b.clone().into()).unwrap();
    assert_eq!(
        c.context(&"late".into()).unwrap().artifact(&b.into()),
        Err(Error::StaleDependency)
    );
    assert_eq!(
        c.complete(&"late".into(), "late-value".into(), vec![]),
        Err(Error::StaleDependency)
    );
    assert!(c.record(&"late-value".into()).is_err());
}

#[test]
fn resources_omitted_from_output_declarations_still_fence_new_results() {
    let c = core();
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    c.begin_contracted(
        "late".into(),
        "B".into(),
        &["code".into(), "other".into()],
        &[a.clone().into()],
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::Deterministic,
        &[TrustedOutputContract {
            output: OutputId::default(),
            artifact_inputs: vec![(a.clone().into(), DependencySemantics::ExactBytes)],
            mandatory_controls: vec!["code".into()],
        }],
    )
    .unwrap();
    c.register_resource("other".into(), "o2".into()).unwrap();
    let output = OutputSubmission {
        output: OutputId::default(),
        artifact: "B".into(),
        value: vec![],
        declaration: Some(Declaration {
            source: DeclarationSource::Developer,
            dependencies: vec![
                DependencyRef::Resource("code".into()),
                DependencyRef::Artifact(a.into()),
            ],
        }),
    };
    assert_eq!(
        c.complete_outputs(&"late".into(), vec![output]),
        Err(Error::StaleDependency)
    );
    // An omitted ARTIFACT is also part of the complete invocation fence. Scoped
    // checking must use every accessible input, not only the output declaration.
    let unused = publish(
        &c,
        "unused",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"unused",
    );
    let current_a = ArtifactId::from("A-artifact-1");
    c.begin_contracted(
        "late-artifact".into(),
        "C".into(),
        &["code".into()],
        &[current_a.clone(), unused.into()],
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::Deterministic,
        &[TrustedOutputContract {
            output: OutputId::default(),
            artifact_inputs: vec![(current_a.clone(), DependencySemantics::ExactBytes)],
            mandatory_controls: vec!["code".into()],
        }],
    )
    .unwrap();
    publish(
        &c,
        "unused",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"unused",
    );
    c.collect().unwrap();
    let out = OutputSubmission {
        output: OutputId::default(),
        artifact: "late-C".into(),
        value: vec![],
        declaration: Some(Declaration {
            source: DeclarationSource::Developer,
            dependencies: vec![
                DependencyRef::Resource("code".into()),
                DependencyRef::Artifact(current_a),
            ],
        }),
    };
    assert_eq!(
        c.complete_outputs(&"late-artifact".into(), vec![out]),
        Err(Error::StaleDependency)
    );
    assert!(c.record(&"late-C".into()).is_err());
    // Same artifact ID and continuity epoch, but its source context becomes stale.
    c.begin_with_execution(
        "u-context".into(),
        "unused-context".into(),
        &["other".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&"u-context".into(), "U-context".into(), vec![])
        .unwrap();
    c.begin_contracted(
        "late-stale-input".into(),
        "D".into(),
        &["code".into()],
        &["A-artifact-1".into(), "U-context".into()],
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::Deterministic,
        &[TrustedOutputContract {
            output: OutputId::default(),
            artifact_inputs: vec![("A-artifact-1".into(), DependencySemantics::ExactBytes)],
            mandatory_controls: vec!["code".into()],
        }],
    )
    .unwrap();
    c.register_resource("other".into(), "o3".into()).unwrap();
    c.collect().unwrap();
    let out = OutputSubmission {
        output: OutputId::default(),
        artifact: "late-D".into(),
        value: vec![],
        declaration: Some(Declaration {
            source: DeclarationSource::Developer,
            dependencies: vec![
                DependencyRef::Resource("code".into()),
                DependencyRef::Artifact("A-artifact-1".into()),
            ],
        }),
    };
    assert_eq!(
        c.complete_outputs(&"late-stale-input".into(), vec![out]),
        Err(Error::StaleDependency)
    );
    assert!(c.record(&"late-D".into()).is_err());
}

#[test]
fn immutable_multi_output_contracts_and_batch_failure_are_atomic() {
    let c = core();
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    c.begin_contracted(
        "multi".into(),
        "multi".into(),
        &["code".into()],
        &[a.clone().into()],
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::Deterministic,
        &[TrustedOutputContract {
            output: "y".into(),
            artifact_inputs: vec![(a.clone().into(), DependencySemantics::ExactBytes)],
            mandatory_controls: vec!["code".into()],
        }],
    )
    .unwrap();
    let output = |name: &str, aid: &str, deps: Vec<DependencyRef>| OutputSubmission {
        output: name.into(),
        artifact: aid.into(),
        value: vec![0, 255],
        declaration: Some(Declaration {
            source: DeclarationSource::Developer,
            dependencies: deps,
        }),
    };
    let good = output("x", "X", vec![DependencyRef::Resource("code".into())]);
    let bad = output("y", "Y", vec![DependencyRef::Artifact(a.clone().into())]); // Omits frozen mandatory code control.
    assert!(
        c.complete_outputs(&"multi".into(), vec![good.clone(), bad])
            .is_err()
    );
    assert!(c.record(&"X".into()).is_err());
    let good_y = output(
        "y",
        "Y",
        vec![
            DependencyRef::Resource("code".into()),
            DependencyRef::Artifact(a.into()),
        ],
    );
    c.complete_outputs(&"multi".into(), vec![good, good_y])
        .unwrap();
    publish(
        &c,
        "A",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    c.reconcile_reuse(&"Y".into()).unwrap();
    assert_eq!(status(&c, "X").coordinates.continuity_epoch, 1);
    assert_eq!(status(&c, "Y").coordinates.continuity_epoch, 2);
}

#[test]
fn human_effect_and_irreversible_operations_never_gain_value_contracts_or_replay() {
    let c = core();
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    let b = publish(
        &c,
        "B",
        1,
        Some(&a),
        DependencySemantics::ExactBytes,
        false,
        b"B",
    );
    for (name, kind) in [
        ("human", ExecutionKind::HumanDecision),
        ("effect", ExecutionKind::SideEffectingOperation),
        ("funding", ExecutionKind::IrreversibleOperation),
    ] {
        assert!(
            c.begin_contracted(
                format!("contract-{name}").into(),
                name.into(),
                &["code".into()],
                &[b.clone().into()],
                DependencyStrategy::InvocationLevel,
                kind,
                &[]
            )
            .is_err()
        );
        c.begin_with_execution(name.into(), name.into(), &[], &[b.clone().into()], kind)
            .unwrap();
        c.complete(&name.into(), name.into(), vec![]).unwrap();
    }
    publish(
        &c,
        "A",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    c.reconcile_reuse(&b.into()).unwrap();
    assert_eq!(action(&c, "human"), PlanAction::Revalidate);
    assert_eq!(action(&c, "effect"), PlanAction::Block);
    assert_eq!(action(&c, "funding"), PlanAction::Escalate);
}

#[test]
fn runtime_fallback_keeps_full_dependency_set_and_assurance() {
    let c = core();
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    c.begin_contracted(
        "runtime".into(),
        "runtime".into(),
        &["code".into(), "other".into()],
        &[a.clone().into()],
        DependencyStrategy::RuntimeEnforced,
        ExecutionKind::Deterministic,
        &[TrustedOutputContract {
            output: OutputId::default(),
            artifact_inputs: vec![(a.clone().into(), DependencySemantics::ExactBytes)],
            mandatory_controls: vec!["code".into()],
        }],
    )
    .unwrap();
    let record = c.complete(&"runtime".into(), "R".into(), vec![]).unwrap();
    assert_eq!(
        record.provenance.assurance,
        DependencyAssurance::RuntimeObservedFallback
    );
    assert_eq!(record.provenance.effective.len(), 3);
    publish(
        &c,
        "A",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    c.reconcile_reuse(&"R".into()).unwrap();
    assert_eq!(c.record(&"R".into()).unwrap(), record);
    c.register_resource("other".into(), "o2".into()).unwrap();
    assert_eq!(action(&c, "runtime"), PlanAction::Recompute);
}

#[test]
fn collection_preserves_current_witnesses_and_original_history() {
    Coherence::with_dependency_equivalence(
        LifecycleConfig {
            retention: Some(RetentionPolicy::default()),
            ..Default::default()
        },
        EquivalenceLimits::default(),
    )
    .unwrap();
    let c = core();
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    let b = publish(
        &c,
        "B",
        1,
        Some(&a),
        DependencySemantics::ExactBytes,
        false,
        b"B",
    );
    publish(
        &c,
        "A",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    c.reconcile_reuse(&b.clone().into()).unwrap();
    let before = status(&c, &b);
    c.collect().unwrap();
    assert_eq!(status(&c, &b), before);
    assert!(c.continuity_witness(&b.into(), 2).unwrap().is_some());
}

#[test]
fn concurrent_reconciliation_publishes_one_witness_and_duplicate_completion_one_result() {
    let c = Arc::new(core());
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    let b = publish(
        &c,
        "B",
        1,
        Some(&a),
        DependencySemantics::ExactBytes,
        false,
        b"B",
    );
    publish(
        &c,
        "A",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"A",
    );
    let barrier = Arc::new(Barrier::new(3));
    let mut joins = vec![];
    for _ in 0..2 {
        let c = c.clone();
        let barrier = barrier.clone();
        let b = b.clone();
        joins.push(std::thread::spawn(move || {
            barrier.wait();
            c.reconcile_reuse(&b.into()).unwrap()
        }));
    }
    barrier.wait();
    let outcomes = joins
        .into_iter()
        .map(|j| j.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        outcomes
            .iter()
            .filter(|v| matches!(v, ReconciliationOutcome::Reconciled(_)))
            .count(),
        1
    );
    assert_eq!(status(&c, &b).coordinates.continuity_epoch, 2);
    c.begin_with_execution(
        "late".into(),
        "late".into(),
        &["data".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    let barrier = Arc::new(Barrier::new(3));
    let mut joins = vec![];
    for i in 0..2 {
        let c = c.clone();
        let barrier = barrier.clone();
        joins.push(std::thread::spawn(move || {
            barrier.wait();
            c.complete(&"late".into(), format!("result{i}").into(), vec![])
        }));
    }
    barrier.wait();
    assert_eq!(
        joins
            .into_iter()
            .map(|j| j.join().unwrap())
            .filter(Result::is_ok)
            .count(),
        1
    );
}

#[test]
fn deep_graph_and_explanation_budget_remain_stack_safe() {
    let c = core();
    let mut parent = publish(
        &c,
        "root",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    for i in 0..1024 {
        parent = publish(
            &c,
            &format!("n{i}"),
            1,
            Some(&parent),
            DependencySemantics::ArtifactVersion,
            false,
            b"same",
        );
    }
    c.register_resource("data".into(), "d2".into()).unwrap();
    let before = c.plan_actions().unwrap();
    c.collect().unwrap();
    assert_eq!(c.plan_actions().unwrap(), before);
    assert_eq!(action(&c, "n1023"), PlanAction::Recompute);
    assert!(matches!(
        c.plan_with_budget(PlanPolicy::default(), ExplanationBudget { max_bytes: 1 }),
        Err(Error::ExplanationBudgetExceeded { .. })
    ));
}

#[test]
fn generated_mixed_state_machine_matches_independent_binding_and_guard_oracle() {
    // Independent test oracle: each node retains its parent's captured epoch/M.
    // No production checker, Salsa result or assessment feeds expected validity.
    for seed in [7u64, 314159, 20261215, 999983] {
        let c = retained_core(100_000, None);
        let n = 8;
        let modes = (0..n)
            .map(|i| {
                if (seed >> i) & 1 == 0 {
                    DependencySemantics::ArtifactVersion
                } else {
                    DependencySemantics::ExactBytes
                }
            })
            .collect::<Vec<_>>();
        let mut ids = vec![publish(
            &c,
            "n0",
            1,
            None,
            DependencySemantics::ArtifactVersion,
            false,
            b"same",
        )];
        let mut epochs = vec![1u64; n];
        let mut guards = vec![1u64; n];
        let mut captured_epoch = vec![1u64; n];
        let mut captured_guard = vec![1u64; n];
        let mut generations = vec![1u64; n];
        for i in 1..n {
            ids.push(publish(
                &c,
                &format!("n{i}"),
                1,
                Some(&ids[i - 1]),
                modes[i],
                false,
                b"same",
            ));
        }
        let mut random = seed;
        let mut policy = false;
        for step in 0..160u64 {
            random = random
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let i = (random as usize) % n;
            let mut valid = vec![true; n];
            for j in 1..n {
                valid[j] = valid[j - 1] && captured_epoch[j] == epochs[j - 1];
            }
            if i == 0 {
                let next_policy = (random >> 8) & 1 == 1;
                if policy != next_policy {
                    guards[0] += 1;
                }
                policy = next_policy;
                generations[0] += 1;
                epochs[0] += 1;
                ids[0] = publish(
                    &c,
                    "n0",
                    generations[0],
                    None,
                    DependencySemantics::ArtifactVersion,
                    policy,
                    b"same",
                );
            } else if valid[i - 1] {
                let candidate = !valid[i]
                    && modes[i] == DependencySemantics::ExactBytes
                    && captured_guard[i] == guards[i - 1];
                if (random >> 16) & 1 == 1 {
                    let before = c.record(&ids[i].clone().into()).unwrap();
                    let result = c.reconcile_reuse(&ids[i].clone().into());
                    assert_eq!(
                        result.is_ok(),
                        valid[i] || candidate,
                        "seed {seed}, step {step}, i {i}"
                    );
                    if candidate {
                        epochs[i] += 1;
                        captured_epoch[i] = epochs[i - 1];
                        captured_guard[i] = guards[i - 1];
                    }
                    assert_eq!(c.record(&ids[i].clone().into()).unwrap(), before);
                } else {
                    if captured_guard[i] != guards[i - 1] {
                        guards[i] += 1;
                    }
                    generations[i] += 1;
                    epochs[i] += 1;
                    captured_epoch[i] = epochs[i - 1];
                    captured_guard[i] = guards[i - 1];
                    ids[i] = publish(
                        &c,
                        &format!("n{i}"),
                        generations[i],
                        Some(&ids[i - 1]),
                        modes[i],
                        false,
                        b"same",
                    );
                }
            }
            let mut valid = vec![true; n];
            for j in 1..n {
                valid[j] = valid[j - 1] && captured_epoch[j] == epochs[j - 1];
            }
            if step % 9 == 0 {
                c.collect().unwrap();
            }
            let detailed = c.plan().unwrap();
            let actions = c.plan_actions().unwrap();
            for j in 0..n {
                let view = status(&c, &ids[j]);
                assert_eq!(view.coordinates.continuity_epoch, epochs[j]);
                assert_eq!(view.coordinates.artifact_generation, generations[j]);
                assert_eq!(view.coordinates.mandatory_guard_revision, guards[j]);
                assert_eq!(
                    view.status,
                    ArtifactStatus::Current(if valid[j] {
                        ContextValidity::Valid
                    } else {
                        ContextValidity::Stale
                    })
                );
                assert_eq!(detailed.steps[j].validity, actions.steps[j].validity);
                assert_eq!(detailed.steps[j].action, actions.steps[j].action);
            }
        }
    }
}

#[test]
fn independent_output_value_revisions_advance_only_for_changed_bytes() {
    let c = core();
    let output = |name: &str, id: &str, value: u8| OutputSubmission {
        output: name.into(),
        artifact: id.into(),
        value: vec![value],
        declaration: None,
    };
    for (attempt, x, y) in [("first", 1, 2), ("second", 3, 2)] {
        c.begin_with_execution(
            attempt.into(),
            "multi".into(),
            &["code".into()],
            &[],
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete_outputs(
            &attempt.into(),
            vec![
                output("x", &format!("x-{attempt}"), x),
                output("y", &format!("y-{attempt}"), y),
            ],
        )
        .unwrap();
    }
    assert_eq!(status(&c, "x-second").coordinates.value_revision, 2);
    assert_eq!(status(&c, "y-second").coordinates.value_revision, 1);
    assert_eq!(status(&c, "x-second").coordinates.artifact_generation, 2);
    assert_eq!(status(&c, "y-second").coordinates.artifact_generation, 2);
}

#[test]
fn source_update_from_another_thread_rejects_late_result_even_after_aba() {
    let c = Arc::new(core());
    c.begin_with_execution(
        "late".into(),
        "late".into(),
        &["data".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let updater = {
        let c = c.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            c.register_resource("data".into(), "d2".into()).unwrap();
            c.register_resource("data".into(), "d1".into()).unwrap();
            barrier.wait();
        })
    };
    barrier.wait();
    updater.join().unwrap();
    assert_eq!(
        c.complete(&"late".into(), "late-result".into(), vec![]),
        Err(Error::StaleDependency)
    );
    assert!(c.record(&"late-result".into()).is_err());
}

#[test]
fn default_authorities_do_not_silently_enable_value_semantics() {
    let c = Coherence::new();
    assert_eq!(
        c.begin_contracted(
            "a".into(),
            "A".into(),
            &[],
            &[],
            DependencyStrategy::InvocationLevel,
            ExecutionKind::Deterministic,
            &[]
        ),
        Err(EquivalenceError::Disabled)
    );
    c.begin_with_execution(
        "a1".into(),
        "A".into(),
        &[],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&"a1".into(), "A1".into(), vec![]).unwrap();
    c.begin_with_execution(
        "b1".into(),
        "B".into(),
        &[],
        &["A1".into()],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&"b1".into(), "B1".into(), vec![]).unwrap();
    c.begin_with_execution(
        "a2".into(),
        "A".into(),
        &[],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&"a2".into(), "A2".into(), vec![]).unwrap();
    assert_eq!(action(&c, "B"), PlanAction::Recompute);
}

#[test]
fn removing_a_previous_data_path_preserves_only_its_mandatory_history_fence() {
    for mandatory_transition in [false, true] {
        let c = core();
        let a = publish(
            &c,
            "A",
            1,
            None,
            DependencySemantics::ArtifactVersion,
            false,
            b"same",
        );
        let b = publish(
            &c,
            "B",
            1,
            Some(&a),
            DependencySemantics::ArtifactVersion,
            false,
            b"same",
        );
        let child = publish(
            &c,
            "C",
            1,
            Some(&b),
            DependencySemantics::ExactBytes,
            false,
            b"same",
        );
        if mandatory_transition {
            publish(
                &c,
                "A",
                2,
                None,
                DependencySemantics::ArtifactVersion,
                true,
                b"same",
            );
            publish(
                &c,
                "A",
                3,
                None,
                DependencySemantics::ArtifactVersion,
                false,
                b"same",
            );
        } else {
            publish(
                &c,
                "A",
                2,
                None,
                DependencySemantics::ArtifactVersion,
                false,
                b"same",
            );
        }
        // B's new computation drops A, so final materialised guard sets are equal.
        c.begin_with_execution(
            "b-new".into(),
            "B".into(),
            &["code".into(), "other".into()],
            &[],
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete(&"b-new".into(), "B-new".into(), b"same".to_vec())
            .unwrap();
        assert_eq!(
            status(&c, "B-new").coordinates.mandatory_guard_revision,
            if mandatory_transition { 2 } else { 1 }
        );
        assert_eq!(
            c.reconcile_reuse(&child.into()).is_err(),
            mandatory_transition
        );
    }
}

#[test]
fn superseded_assessment_never_borrows_current_outputs_reuse_disposition() {
    let c = core();
    let old = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    publish(
        &c,
        "A",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    let assessment = c.assess_reuse(&old.into()).unwrap();
    assert_eq!(assessment.action, PlanAction::Block);
    assert_eq!(assessment.context_validity, ContextValidity::Stale);
    assert_eq!(
        assessment.eligibility,
        ReuseEligibility::Ineligible(ReuseRejection::Superseded)
    );
}

#[test]
fn probabilistic_upstream_requires_actual_publication_and_explicit_planning_policy() {
    let c = core();
    let producer = |n: &str| {
        c.begin_with_execution(
            n.into(),
            "P".into(),
            &["data".into()],
            &[],
            ExecutionKind::ProbabilisticReasoning,
        )
        .unwrap();
        c.complete(&n.into(), n.into(), b"same".to_vec()).unwrap();
    };
    producer("P1");
    let b = publish(
        &c,
        "B",
        1,
        Some("P1"),
        DependencySemantics::ExactBytes,
        false,
        b"constant",
    );
    c.register_resource("data".into(), "d2".into()).unwrap();
    assert_eq!(action(&c, "P"), PlanAction::Block);
    let permitted = c
        .plan_actions_with_policy(PlanPolicy {
            allow_probabilistic_recomputation: true,
        })
        .unwrap();
    assert_eq!(
        permitted
            .steps
            .iter()
            .find(|s| s.computation.as_str() == "P")
            .unwrap()
            .action,
        PlanAction::Recompute
    );
    assert!(c.reconcile_reuse(&b.clone().into()).is_err());
    producer("P2");
    c.reconcile_reuse(&b.into()).unwrap();
    assert_eq!(action(&c, "B"), PlanAction::Reuse);
}

#[test]
fn continuity_explanations_preserve_exact_budget_boundaries() {
    let c = core();
    let a = publish(
        &c,
        "A",
        1,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    let b = publish(
        &c,
        "B",
        1,
        Some(&a),
        DependencySemantics::ExactBytes,
        false,
        b"same",
    );
    let strict = publish(
        &c,
        "strict",
        1,
        Some(&b),
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    publish(
        &c,
        "A",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    c.reconcile_reuse(&b.into()).unwrap();
    let step = c.explain_artifact(&strict.clone().into()).unwrap();
    let bytes = step
        .causes
        .iter()
        .map(|cause| {
            let paths = cause
                .path
                .iter()
                .map(|p| 32 + p.as_str().len())
                .sum::<usize>()
                + cause
                    .artifact_path
                    .iter()
                    .map(|p| 32 + p.as_str().len())
                    .sum::<usize>();
            let reason = match &cause.reason {
                InvalidationReason::ContextContinuityChanged { artifact, .. } => {
                    artifact.as_str().len() + 16
                }
                InvalidationReason::ArtifactSuperseded { artifact, current } => {
                    artifact.as_str().len() + current.as_str().len()
                }
                InvalidationReason::ResourceChanged { observed, current } => {
                    observed.resource.as_str().len()
                        + observed.version.as_str().len()
                        + current.resource.as_str().len()
                        + current.version.as_str().len()
                }
            };
            (1024 + paths + reason) as u64
        })
        .sum::<u64>();
    assert!(matches!(
        c.explain_artifact_with_budget(
            &strict.clone().into(),
            PlanPolicy::default(),
            ExplanationBudget {
                max_bytes: bytes - 1
            }
        ),
        Err(Error::ExplanationBudgetExceeded { .. })
    ));
    assert_eq!(
        c.explain_artifact_with_budget(
            &strict.into(),
            PlanPolicy::default(),
            ExplanationBudget { max_bytes: bytes }
        )
        .unwrap(),
        step
    );
}

fn retained_core(max_witnesses: usize, max_records: Option<usize>) -> Coherence {
    let c = Coherence::with_dependency_equivalence(
        LifecycleConfig {
            retention: Some(RetentionPolicy::default()),
            max_records,
            ..Default::default()
        },
        EquivalenceLimits {
            max_witnesses,
            max_guard_entries: 4096,
        },
    )
    .unwrap();
    for name in ["code", "policy"] {
        c.register_mandatory_resource(name.into(), "1".into())
            .unwrap();
    }
    for name in ["data", "other"] {
        c.register_resource(name.into(), "1".into()).unwrap();
    }
    c
}
fn source(c: &Coherence, serial: u64, policy: bool) -> String {
    publish(
        c,
        "A",
        serial,
        None,
        DependencySemantics::ArtifactVersion,
        policy,
        b"same",
    )
}
fn derived(
    c: &Coherence,
    name: &str,
    serial: u64,
    parent: &str,
    mode: DependencySemantics,
) -> String {
    publish(c, name, serial, Some(parent), mode, false, b"same")
}
#[test]
fn collection_keeps_original_and_current_support_without_previous_epoch_chains() {
    let c = retained_core(8, None);
    let a1 = source(&c, 1, false);
    let b = derived(&c, "B", 1, &a1, DependencySemantics::ExactBytes);
    let original = c.record(&b.clone().into()).unwrap();
    let mut last_witness = None;
    for n in 2..=20 {
        c.collect().unwrap();
        source(&c, n, false);
        if let ReconciliationOutcome::Reconciled(w) = c.reconcile_reuse(&b.clone().into()).unwrap()
        {
            last_witness = Some(w);
        } else {
            panic!("expected changed binding");
        }
        let before = c.plan().unwrap();
        c.collect().unwrap();
        assert_eq!(c.plan().unwrap(), before);
        assert_eq!(c.record(&b.clone().into()).unwrap(), original);
        assert_eq!(c.equivalence_statistics().unwrap().retained_witnesses, 1);
        assert_eq!(c.lifecycle_statistics().unwrap().current_artifacts, 2);
        assert_eq!(c.lifecycle_statistics().unwrap().historical_artifacts, 1); // original A1
        assert!(c.record(&a1.clone().into()).is_ok());
    }
    let w = last_witness.unwrap();
    assert_eq!(w.epoch, 20);
    assert_eq!(w.previous_epoch, 19); // weak, deliberately no longer queryable
    assert!(
        c.continuity_witness(&b.clone().into(), 19)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        c.continuity_witness(&b.clone().into(), 20).unwrap(),
        Some(w)
    );
    assert_eq!(status(&c, &b).coordinates.continuity_epoch, 20);
    assert_eq!(status(&c, &b).coordinates.value_revision, 1);
    assert_eq!(c.equivalence_statistics().unwrap().reclaimed_witnesses, 18);
    assert!(matches!(
        c.record(&"A-artifact-10".into()),
        Err(Error::UnknownArtifact(_))
    ));
    assert_eq!(c.explain_artifact(&a1.into()), Err(Error::StaleDependency));
    assert!(matches!(
        c.explain_artifact(&"A-artifact-10".into()),
        Err(Error::UnknownArtifact(_))
    ));
}
#[test]
fn pending_and_omitted_original_inputs_pin_captured_old_witnesses() {
    let c = retained_core(20, None);
    let a = source(&c, 1, false);
    let b = derived(&c, "B", 1, &a, DependencySemantics::ExactBytes);
    source(&c, 2, false);
    c.reconcile_reuse(&b.clone().into()).unwrap();
    let old_witness = c.continuity_witness(&b.clone().into(), 2).unwrap();
    c.begin_with_execution(
        "pending".into(),
        "pending-node".into(),
        &[],
        &[b.clone().into()],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.begin_with_strategy_and_execution(
        "history".into(),
        "history-node".into(),
        &[],
        &[b.clone().into()],
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::Deterministic,
    )
    .unwrap();
    let history = c
        .complete_outputs(
            &"history".into(),
            vec![OutputSubmission {
                output: OutputId::default(),
                artifact: "history-record".into(),
                value: vec![],
                declaration: Some(Declaration {
                    source: DeclarationSource::Developer,
                    dependencies: vec![],
                }),
            }],
        )
        .unwrap()
        .pop()
        .unwrap();
    source(&c, 3, false);
    c.reconcile_reuse(&b.clone().into()).unwrap();
    c.collect().unwrap();
    assert_eq!(
        c.continuity_witness(&b.clone().into(), 2).unwrap(),
        old_witness
    );
    assert_eq!(c.record(&"history-record".into()).unwrap(), history);
    assert_eq!(
        c.complete(&"pending".into(), "late".into(), vec![]),
        Err(Error::StaleDependency)
    );
    c.abandon(&"pending".into()).unwrap();
    c.collect().unwrap();
    assert!(
        c.continuity_witness(&b.clone().into(), 2)
            .unwrap()
            .is_some()
    ); // immutable full history
    c.begin_with_execution(
        "history-new".into(),
        "history-node".into(),
        &[],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&"history-new".into(), "history-replacement".into(), vec![])
        .unwrap();
    c.collect().unwrap();
    assert!(
        c.continuity_witness(&b.clone().into(), 2)
            .unwrap()
            .is_none()
    );
    assert!(c.record(&"history-record".into()).is_err());
    assert!(c.continuity_witness(&b.into(), 3).unwrap().is_some());
}
#[test]
fn pending_alone_protects_historical_continuity_until_abandoned() {
    let c = retained_core(10, None);
    let a = source(&c, 1, false);
    let b = derived(&c, "B", 1, &a, DependencySemantics::ExactBytes);
    source(&c, 2, false);
    c.reconcile_reuse(&b.clone().into()).unwrap();
    c.begin_with_execution(
        "pending-only".into(),
        "consumer".into(),
        &[],
        &[b.clone().into()],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    source(&c, 3, false);
    c.reconcile_reuse(&b.clone().into()).unwrap();
    c.collect().unwrap();
    assert!(
        c.continuity_witness(&b.clone().into(), 2)
            .unwrap()
            .is_some()
    );
    c.abandon(&"pending-only".into()).unwrap();
    c.collect().unwrap();
    assert!(c.continuity_witness(&b.into(), 2).unwrap().is_none());
}
#[test]
fn collection_target_failure_and_capacity_rejection_are_atomic() {
    let c = retained_core(1, None);
    let a = source(&c, 1, false);
    let b = derived(&c, "B", 1, &a, DependencySemantics::ExactBytes);
    source(&c, 2, false);
    c.reconcile_reuse(&b.clone().into()).unwrap();
    let view = status(&c, &b);
    let plan = c.plan().unwrap();
    let stats = c.lifecycle_statistics().unwrap();
    assert!(matches!(
        c.collect_with_witness_budget(0),
        Err(Error::CapacityExceeded(_))
    ));
    assert_eq!(c.lifecycle_statistics().unwrap(), stats);
    assert_eq!(status(&c, &b), view);
    assert_eq!(c.plan().unwrap(), plan);
    source(&c, 3, false);
    let view = status(&c, &b);
    assert!(c.reconcile_reuse(&b.clone().into()).is_err()); // current witness cannot be evicted
    c.collect().unwrap();
    assert_eq!(status(&c, &b), view);
    assert_eq!(c.equivalence_statistics().unwrap().retained_witnesses, 1);
    derived(&c, "B", 2, "A-artifact-3", DependencySemantics::ExactBytes);
    c.collect_with_witness_budget(0).unwrap();
    assert_eq!(c.equivalence_statistics().unwrap().retained_witnesses, 0);
    let a = source(&c, 4, false);
    assert_eq!(status(&c, &a).coordinates.artifact_generation, 4);
    c.reconcile_reuse(&"B-artifact-2".into()).unwrap();
    assert_eq!(status(&c, "B-artifact-2").coordinates.continuity_epoch, 4);
}
#[test]
fn mandatory_aba_floors_cross_collection_and_mixed_intermediates() {
    for depth in 1..=4 {
        for mask in 0..(1 << depth) {
            let c = retained_core(100, None);
            let mut parent = source(&c, 1, false);
            for i in 0..depth {
                let mode = if mask & (1 << i) == 0 {
                    DependencySemantics::ExactBytes
                } else {
                    DependencySemantics::ArtifactVersion
                };
                parent = derived(&c, &format!("middle{i}"), 1, &parent, mode);
            }
            let target = derived(&c, "target", 1, &parent, DependencySemantics::ExactBytes);
            c.begin_with_execution(
                "island".into(),
                "island".into(),
                &["other".into()],
                &[],
                ExecutionKind::Deterministic,
            )
            .unwrap();
            c.complete(&"island".into(), "island".into(), vec![])
                .unwrap();
            source(&c, 2, true);
            c.collect().unwrap();
            let mut parent = source(&c, 3, false);
            c.collect().unwrap();
            assert_eq!(status(&c, &parent).coordinates.mandatory_guard_revision, 3);
            for i in 0..depth {
                let mode = if mask & (1 << i) == 0 {
                    DependencySemantics::ExactBytes
                } else {
                    DependencySemantics::ArtifactVersion
                };
                parent = derived(&c, &format!("middle{i}"), 2, &parent, mode);
                c.collect().unwrap();
                assert_eq!(status(&c, &parent).coordinates.mandatory_guard_revision, 2);
            }
            assert_eq!(
                c.assess_reuse(&target.into()).unwrap().eligibility,
                ReuseEligibility::Ineligible(ReuseRejection::MandatoryControlChanged)
            );
            assert_eq!(action(&c, "island"), PlanAction::Reuse);
        }
    }
}
#[test]
fn collection_publication_and_reconciliation_serialize_without_lost_support() {
    let c = Arc::new(retained_core(1000, None));
    let a = source(&c, 1, false);
    let b = derived(&c, "B", 1, &a, DependencySemantics::ExactBytes);
    let barrier = Arc::new(Barrier::new(3));
    std::thread::scope(|scope| {
        let c1 = c.clone();
        let barrier1 = barrier.clone();
        scope.spawn(move || {
            barrier1.wait();
            for n in 2..=35 {
                c1.register_resource("data".into(), n.to_string().into())
                    .unwrap();
                source(&c1, n, false);
            }
        });
        let c2 = c.clone();
        let barrier2 = barrier.clone();
        let b2 = b.clone();
        scope.spawn(move || {
            barrier2.wait();
            for _ in 0..60 {
                let _ = c2.reconcile_reuse(&b2.clone().into());
            }
        });
        barrier.wait();
        for _ in 0..35 {
            c.collect().unwrap();
            c.plan_actions().unwrap();
        }
    });
    c.reconcile_reuse(&b.clone().into()).unwrap();
    c.collect().unwrap();
    assert_eq!(action(&c, "B"), PlanAction::Reuse);
    assert_eq!(
        status(&c, "A-artifact-35").coordinates.artifact_generation,
        35
    );
    assert_eq!(c.equivalence_statistics().unwrap().retained_witnesses, 1);
}
#[test]
fn record_and_payload_limits_never_evict_pinned_original_execution() {
    let c = retained_core(10, Some(3));
    let a = source(&c, 1, false);
    let b = derived(&c, "B", 1, &a, DependencySemantics::ExactBytes);
    source(&c, 2, false);
    c.reconcile_reuse(&b.clone().into()).unwrap();
    c.collect().unwrap();
    c.begin_with_execution(
        "new".into(),
        "A".into(),
        &["data".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    assert!(matches!(
        c.complete(&"new".into(), "too-many".into(), vec![]),
        Err(Error::CapacityExceeded(_))
    ));
    let before = status(&c, &b);
    c.collect().unwrap();
    assert_eq!(status(&c, &b), before);
    assert!(c.record(&a.into()).is_ok());
    let d = Coherence::with_dependency_equivalence(
        LifecycleConfig {
            max_value_bytes: Some(2),
            ..Default::default()
        },
        EquivalenceLimits::default(),
    )
    .unwrap();
    d.begin_with_execution(
        "d".into(),
        "D".into(),
        &[],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    assert!(matches!(
        d.complete(&"d".into(), "bad".into(), vec![0; 3]),
        Err(Error::CapacityExceeded(_))
    ));
    assert!(d.record(&"bad".into()).is_err());
    d.collect().unwrap();
    d.complete(&"d".into(), "ok".into(), vec![0; 2]).unwrap();
}
#[test]
fn fanin_multioutput_collection_preserves_selective_support_and_explanations() {
    let c = retained_core(100, None);
    let parents = (0..64)
        .map(|i| {
            publish(
                &c,
                &format!("p{i}"),
                1,
                None,
                DependencySemantics::ArtifactVersion,
                false,
                b"same",
            )
        })
        .collect::<Vec<_>>();
    let artifacts = parents
        .iter()
        .map(|p| ArtifactId::from(p.clone()))
        .collect::<Vec<_>>();
    let contracts =
        [("left", &artifacts[..32]), ("right", &artifacts[32..])].map(|(name, inputs)| {
            TrustedOutputContract {
                output: name.into(),
                artifact_inputs: inputs
                    .iter()
                    .cloned()
                    .map(|a| (a, DependencySemantics::ExactBytes))
                    .collect(),
                mandatory_controls: vec!["code".into()],
            }
        });
    c.begin_contracted(
        "batch".into(),
        "batch".into(),
        &["code".into()],
        &artifacts,
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::Deterministic,
        &contracts,
    )
    .unwrap();
    c.complete_outputs(
        &"batch".into(),
        contracts
            .iter()
            .map(|ct| OutputSubmission {
                output: ct.output.clone(),
                artifact: ct.output.as_str().into(),
                value: vec![7],
                declaration: Some(Declaration {
                    source: DeclarationSource::Developer,
                    dependencies: std::iter::once(DependencyRef::Resource("code".into()))
                        .chain(
                            ct.artifact_inputs
                                .iter()
                                .map(|(a, _)| DependencyRef::Artifact(a.clone())),
                        )
                        .collect(),
                }),
            })
            .collect(),
    )
    .unwrap();
    c.collect().unwrap();
    publish(
        &c,
        "p0",
        2,
        None,
        DependencySemantics::ArtifactVersion,
        false,
        b"same",
    );
    let right = status(&c, "right");
    c.reconcile_reuse(&"left".into()).unwrap();
    c.collect().unwrap();
    assert_eq!(status(&c, "right"), right);
    let plan = c.plan().unwrap();
    assert!(plan.steps.iter().all(|s| s.action == PlanAction::Reuse));
    c.register_resource("code".into(), "v2".into()).unwrap();
    let before = c.plan().unwrap();
    c.collect().unwrap();
    assert_eq!(c.plan().unwrap(), before);
}

#[test]
fn guard_capacity_rejection_preserves_history_across_collection() {
    let c = Coherence::with_dependency_equivalence(
        LifecycleConfig {
            retention: Some(RetentionPolicy::default()),
            ..Default::default()
        },
        EquivalenceLimits {
            max_witnesses: 4,
            max_guard_entries: 1,
        },
    )
    .unwrap();
    for name in ["code", "policy"] {
        c.register_mandatory_resource(name.into(), "1".into())
            .unwrap();
    }
    c.begin_with_execution(
        "a1".into(),
        "A".into(),
        &["code".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&"a1".into(), "A1".into(), vec![1]).unwrap();
    c.collect().unwrap();
    c.begin_with_execution(
        "a2".into(),
        "A".into(),
        &["code".into(), "policy".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    let before = status(&c, "A1");
    assert!(matches!(
        c.complete(&"a2".into(), "A2".into(), vec![1]),
        Err(Error::CapacityExceeded(_))
    ));
    c.collect().unwrap();
    assert_eq!(status(&c, "A1"), before);
    assert!(c.record(&"A2".into()).is_err());
    assert_eq!(c.equivalence_statistics().unwrap().guard_entries, 1);
}
