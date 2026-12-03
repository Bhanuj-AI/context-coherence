use co2_core::*;

fn set(core: &Coherence, resource: &str, version: &str) {
    core.register_resource(resource.into(), version.into())
        .unwrap();
}
#[allow(clippy::too_many_arguments)]
fn produce(
    core: &Coherence,
    attempt: &str,
    computation: &str,
    kind: ExecutionKind,
    resources: &[&str],
    artifacts: &[&str],
    artifact: &str,
    value: &[u8],
) {
    core.begin_with_execution(
        attempt.into(),
        computation.into(),
        &resources.iter().map(|x| (*x).into()).collect::<Vec<_>>(),
        &artifacts.iter().map(|x| (*x).into()).collect::<Vec<_>>(),
        kind,
    )
    .unwrap();
    core.complete(&attempt.into(), artifact.into(), value.to_vec())
        .unwrap();
}
fn step(core: &Coherence, computation: &str, policy: PlanPolicy) -> PlanStep {
    core.plan_with_policy(policy)
        .unwrap()
        .steps
        .into_iter()
        .find(|s| s.computation.as_str() == computation)
        .unwrap()
}
fn permit() -> PlanPolicy {
    PlanPolicy {
        allow_probabilistic_recomputation: true,
    }
}

#[test]
fn probabilistic_reuse_and_policy_controlled_stale_recomputation() {
    let core = Coherence::new();
    set(&core, "input", "1");
    produce(
        &core,
        "p1",
        "prob",
        ExecutionKind::ProbabilisticReasoning,
        &["input"],
        &[],
        "out-1",
        b"answer one",
    );
    let fresh = step(&core, "prob", PlanPolicy::default());
    assert_eq!(fresh.validity, ContextValidity::Valid);
    assert_eq!(fresh.action, PlanAction::Reuse);
    assert_eq!(fresh.reasons, vec![PlanReason::ContextValid]);
    set(&core, "input", "2");
    let held = step(&core, "prob", PlanPolicy::default());
    assert_eq!(held.validity, ContextValidity::Stale);
    assert_eq!(held.action, PlanAction::Block);
    assert!(
        held.reasons
            .contains(&PlanReason::ProbabilisticRecomputationNotPermitted)
    );
    let allowed = step(&core, "prob", permit());
    assert_eq!(allowed.action, PlanAction::Recompute);
    assert!(
        allowed
            .reasons
            .contains(&PlanReason::ProbabilisticRecomputationPermitted)
    );
    assert_eq!(allowed.causes.len(), 1);
}

#[test]
fn distinct_outputs_with_identical_inputs_are_historical_records_not_equivalence() {
    let core = Coherence::new();
    set(&core, "input", "1");
    produce(
        &core,
        "p1",
        "prob",
        ExecutionKind::ProbabilisticReasoning,
        &["input"],
        &[],
        "out-1",
        b"answer one",
    );
    let first = core.record(&"out-1".into()).unwrap();
    produce(
        &core,
        "p2",
        "prob",
        ExecutionKind::ProbabilisticReasoning,
        &["input"],
        &[],
        "out-2",
        b"answer two",
    );
    let second = core.record(&"out-2".into()).unwrap();
    assert_eq!(
        first.invocation.dependencies,
        second.invocation.dependencies
    );
    assert_ne!(first.artifact.value, second.artifact.value);
    assert_eq!(core.record(&"out-1".into()).unwrap(), first);
    assert_eq!(
        core.artifact_status(&"out-1".into()).unwrap(),
        ArtifactStatus::Superseded {
            current: "out-2".into()
        }
    );
    assert_eq!(
        core.artifact_status(&"out-2".into()).unwrap(),
        ArtifactStatus::Current(ContextValidity::Valid)
    );
    set(&core, "input", "2");
    assert_eq!(
        core.artifact_status(&"out-2".into()).unwrap(),
        ArtifactStatus::Current(ContextValidity::Stale)
    );
    assert_eq!(core.record(&"out-1".into()).unwrap(), first);
}

#[test]
fn stale_read_only_side_effect_irreversible_and_human_dispositions_are_explained() {
    let core = Coherence::new();
    set(&core, "r", "1");
    for (name, kind) in [
        ("observation", ExecutionKind::ReadOnlyObservation),
        ("effect", ExecutionKind::SideEffectingOperation),
        ("irreversible", ExecutionKind::IrreversibleOperation),
        ("human", ExecutionKind::HumanDecision),
        ("deterministic", ExecutionKind::Deterministic),
    ] {
        produce(
            &core,
            name,
            name,
            kind,
            &["r"],
            &[],
            &format!("{name}-out"),
            b"prior result",
        );
        assert_eq!(
            step(&core, name, PlanPolicy::default()).action,
            PlanAction::Reuse
        );
    }
    set(&core, "r", "2");
    for (name, action, reason) in [
        (
            "observation",
            PlanAction::Refresh,
            PlanReason::ObservationRefresh,
        ),
        (
            "effect",
            PlanAction::Block,
            PlanReason::SideEffectReplayBlocked,
        ),
        (
            "irreversible",
            PlanAction::Escalate,
            PlanReason::IrreversibleEscalationRequired,
        ),
        (
            "human",
            PlanAction::Revalidate,
            PlanReason::HumanRevalidationRequired,
        ),
        (
            "deterministic",
            PlanAction::Recompute,
            PlanReason::DeterministicRecomputation,
        ),
    ] {
        let s = step(&core, name, permit());
        assert_eq!(s.validity, ContextValidity::Stale);
        assert_eq!(s.action, action);
        assert_eq!(s.reasons, vec![PlanReason::ContextStale, reason]);
        assert!(!s.causes.is_empty());
    }
}

#[test]
fn unknown_defaults_block_even_current_artifacts_and_propagate() {
    let core = Coherence::new();
    set(&core, "r", "1");
    let inv = core
        .begin("unknown".into(), "unknown".into(), &["r".into()], &[])
        .unwrap();
    assert_eq!(inv.execution, ExecutionKind::Unknown);
    core.complete(&"unknown".into(), "unknown-out".into(), vec![])
        .unwrap();
    produce(
        &core,
        "child",
        "child",
        ExecutionKind::Deterministic,
        &[],
        &["unknown-out"],
        "child-out",
        b"child",
    );
    let root = step(&core, "unknown", permit());
    assert_eq!(root.validity, ContextValidity::Valid);
    assert_eq!(root.action, PlanAction::Block);
    assert_eq!(
        root.reasons,
        vec![
            PlanReason::ContextValid,
            PlanReason::UnknownExecutionSemantics
        ]
    );
    let child = step(&core, "child", permit());
    assert_eq!(child.validity, ContextValidity::Valid);
    assert_eq!(child.action, PlanAction::Block);
    assert!(matches!(
        child.reasons[1],
        PlanReason::PrerequisiteNotReady {
            action: PlanAction::Block,
            ..
        }
    ));
    set(&core, "r", "2");
    assert_eq!(step(&core, "unknown", permit()).action, PlanAction::Block);
    assert_eq!(step(&core, "child", permit()).action, PlanAction::Block);
}

#[test]
fn blocked_prerequisites_propagate_transitively_without_hiding_escalation() {
    let core = Coherence::new();
    set(&core, "r", "1");
    produce(
        &core,
        "effect",
        "effect",
        ExecutionKind::SideEffectingOperation,
        &["r"],
        &[],
        "effect-out",
        b"old",
    );
    produce(
        &core,
        "middle",
        "middle",
        ExecutionKind::Deterministic,
        &[],
        &["effect-out"],
        "middle-out",
        b"old",
    );
    produce(
        &core,
        "leaf",
        "leaf",
        ExecutionKind::ProbabilisticReasoning,
        &[],
        &["middle-out"],
        "leaf-out",
        b"old",
    );
    produce(
        &core,
        "irreversible",
        "irreversible",
        ExecutionKind::IrreversibleOperation,
        &[],
        &["middle-out"],
        "irrev-out",
        b"old",
    );
    set(&core, "r", "2");
    assert_eq!(step(&core, "effect", permit()).action, PlanAction::Block);
    let middle = step(&core, "middle", permit());
    assert_eq!(middle.action, PlanAction::Block);
    assert!(
        matches!(middle.reasons.last().unwrap(), PlanReason::PrerequisiteNotReady { computation, action: PlanAction::Block, .. } if computation.as_str() == "effect")
    );
    let leaf = step(&core, "leaf", permit());
    assert_eq!(leaf.action, PlanAction::Block);
    assert!(
        matches!(leaf.reasons.last().unwrap(), PlanReason::PrerequisiteNotReady { computation, .. } if computation.as_str() == "middle")
    );
    let irrev = step(&core, "irreversible", permit());
    assert_eq!(irrev.action, PlanAction::Escalate);
    assert!(
        irrev
            .reasons
            .contains(&PlanReason::IrreversibleEscalationRequired)
    );
    assert!(
        matches!(irrev.reasons.last().unwrap(), PlanReason::PrerequisiteNotReady { computation, .. } if computation.as_str() == "middle")
    );
    assert_eq!(
        core.plan_with_policy(permit()).unwrap(),
        core.plan_with_policy(permit()).unwrap()
    );
}

#[test]
fn stale_human_decision_blocks_dependent_recomputation() {
    let core = Coherence::new();
    set(&core, "r", "1");
    produce(
        &core,
        "h",
        "approval",
        ExecutionKind::HumanDecision,
        &["r"],
        &[],
        "approval-out",
        b"approved",
    );
    produce(
        &core,
        "c",
        "downstream",
        ExecutionKind::Deterministic,
        &[],
        &["approval-out"],
        "child-out",
        b"old",
    );
    set(&core, "r", "2");
    assert_eq!(
        step(&core, "approval", permit()).action,
        PlanAction::Revalidate
    );
    let child = step(&core, "downstream", permit());
    assert_eq!(child.action, PlanAction::Block);
    assert!(matches!(
        child.reasons.last().unwrap(),
        PlanReason::PrerequisiteNotReady {
            action: PlanAction::Revalidate,
            ..
        }
    ));
}

#[test]
fn execution_kind_cannot_be_changed_to_bypass_a_prior_block() {
    let core = Coherence::new();
    set(&core, "r", "1");
    produce(
        &core,
        "a",
        "x",
        ExecutionKind::SideEffectingOperation,
        &["r"],
        &[],
        "x1",
        b"old",
    );
    assert_eq!(
        core.begin_with_execution(
            "b".into(),
            "x".into(),
            &["r".into()],
            &[],
            ExecutionKind::Deterministic
        ),
        Err(Error::ExecutionClassificationMismatch {
            expected: ExecutionKind::SideEffectingOperation,
            actual: ExecutionKind::Deterministic
        })
    );
    assert_eq!(
        core.artifact_status(&"missing".into()),
        Err(Error::UnknownArtifact("missing".into()))
    );
}

#[test]
fn structured_provenance_and_classification_apply_independently() {
    let core = Coherence::new();
    set(&core, "used", "1");
    set(&core, "other", "1");
    core.begin_with_strategy_and_execution(
        "p".into(),
        "prob".into(),
        &["used".into(), "other".into()],
        &[],
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::ProbabilisticReasoning,
    )
    .unwrap();
    let records = core
        .complete_outputs(
            &"p".into(),
            vec![
                OutputSubmission {
                    output: "trusted".into(),
                    artifact: "trusted".into(),
                    value: b"one".to_vec(),
                    declaration: Some(Declaration {
                        source: DeclarationSource::Developer,
                        dependencies: vec![DependencyRef::Resource("used".into())],
                    }),
                },
                OutputSubmission {
                    output: "model".into(),
                    artifact: "model".into(),
                    value: b"two".to_vec(),
                    declaration: Some(Declaration {
                        source: DeclarationSource::Llm,
                        dependencies: vec![DependencyRef::Resource("used".into())],
                    }),
                },
            ],
        )
        .unwrap();
    assert_eq!(
        records[0].invocation.execution,
        ExecutionKind::ProbabilisticReasoning
    );
    set(&core, "other", "2");
    let plan = core.plan_with_policy(permit()).unwrap();
    let trusted = plan
        .steps
        .iter()
        .find(|s| s.output.as_str() == "trusted")
        .unwrap();
    let model = plan
        .steps
        .iter()
        .find(|s| s.output.as_str() == "model")
        .unwrap();
    assert_eq!(
        (trusted.action, trusted.assurance),
        (PlanAction::Reuse, DependencyAssurance::DeveloperDeclared)
    );
    assert_eq!(
        (model.action, model.assurance),
        (PlanAction::Recompute, DependencyAssurance::LlmFallback)
    );
}

#[test]
fn probabilistic_policy_block_propagates_and_can_be_permitted() {
    let core = Coherence::new();
    set(&core, "r", "1");
    produce(
        &core,
        "p",
        "prob",
        ExecutionKind::ProbabilisticReasoning,
        &["r"],
        &[],
        "p-out",
        b"result",
    );
    produce(
        &core,
        "d",
        "downstream",
        ExecutionKind::Deterministic,
        &[],
        &["p-out"],
        "d-out",
        b"result",
    );
    set(&core, "r", "2");
    assert_eq!(
        step(&core, "prob", PlanPolicy::default()).action,
        PlanAction::Block
    );
    assert_eq!(
        step(&core, "downstream", PlanPolicy::default()).action,
        PlanAction::Block
    );
    assert_eq!(step(&core, "prob", permit()).action, PlanAction::Recompute);
    assert_eq!(
        step(&core, "downstream", permit()).action,
        PlanAction::Recompute
    );
    // Neither planning option registers nor executes new artifacts.
    assert_eq!(
        core.artifact_status(&"p-out".into()).unwrap(),
        ArtifactStatus::Current(ContextValidity::Stale)
    );
}

#[test]
fn classification_does_not_weaken_atomic_late_result_rejection() {
    let core = Coherence::new();
    set(&core, "r", "1");
    core.begin_with_execution(
        "a".into(),
        "prob".into(),
        &["r".into()],
        &[],
        ExecutionKind::ProbabilisticReasoning,
    )
    .unwrap();
    set(&core, "r", "2");
    assert_eq!(
        core.complete(&"a".into(), "late".into(), b"late".to_vec()),
        Err(Error::StaleDependency)
    );
    assert!(core.plan_with_policy(permit()).unwrap().steps.is_empty());
}
