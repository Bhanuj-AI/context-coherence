use co2_core::*;
fn project(step: &PlanStep) -> ActionPlanStep {
    ActionPlanStep {
        execution: step.execution,
        validity: step.validity,
        reasons: step.reasons.clone(),
        output: step.output.clone(),
        assurance: step.assurance,
        computation: step.computation.clone(),
        artifact: step.artifact.clone(),
        action: step.action,
    }
}
fn parity(c: &Coherence, policy: PlanPolicy) {
    let detailed = c.plan_with_policy(policy).unwrap();
    let light = c.plan_actions_with_policy(policy).unwrap();
    assert_eq!(
        light.steps,
        detailed.steps.iter().map(project).collect::<Vec<_>>()
    );
    for step in detailed.steps {
        assert_eq!(
            c.explain_artifact_with_policy(&step.artifact, policy)
                .unwrap(),
            step
        );
    }
}
#[test]
fn identical_dispositions_reasons_assurance_order_and_complete_inspection() {
    let c = Coherence::new();
    c.register_resource("r".into(), "1".into()).unwrap();
    for (i, kind) in [
        ExecutionKind::Unknown,
        ExecutionKind::Deterministic,
        ExecutionKind::ReadOnlyObservation,
        ExecutionKind::ProbabilisticReasoning,
        ExecutionKind::SideEffectingOperation,
        ExecutionKind::IrreversibleOperation,
        ExecutionKind::HumanDecision,
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("z{i}");
        let output = format!("out{i}");
        c.begin_with_execution(
            name.as_str().into(),
            name.as_str().into(),
            &["r".into()],
            &[],
            kind,
        )
        .unwrap();
        c.complete(&name.as_str().into(), output.as_str().into(), vec![7])
            .unwrap();
        let child = format!("a{i}");
        c.begin_with_execution(
            child.as_str().into(),
            child.as_str().into(),
            &[],
            &[output.as_str().into()],
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete(&child.as_str().into(), format!("child{i}").into(), vec![8])
            .unwrap();
    }
    parity(&c, PlanPolicy::default());
    c.register_resource("r".into(), "2".into()).unwrap();
    for permitted in [false, true] {
        parity(
            &c,
            PlanPolicy {
                allow_probabilistic_recomputation: permitted,
            },
        );
    }
    let plan = c.plan_actions().unwrap();
    assert_eq!(
        plan.steps
            .iter()
            .find(|s| s.computation.as_str() == "z3")
            .unwrap()
            .action,
        PlanAction::Block
    );
    assert_eq!(
        plan.steps
            .iter()
            .find(|s| s.computation.as_str() == "a6")
            .unwrap()
            .action,
        PlanAction::Block
    );
    assert_eq!(
        plan.steps
            .iter()
            .find(|s| s.computation.as_str() == "z5")
            .unwrap()
            .action,
        PlanAction::Escalate
    );
}
#[test]
fn dynamic_equal_bytes_partial_outputs_and_superseded_inspection() {
    let c = Coherence::new();
    for r in ["r", "s"] {
        c.register_resource(r.into(), "1".into()).unwrap();
    }
    for round in 0..2 {
        let attempt = format!("p{round}");
        c.begin_with_strategy_and_execution(
            attempt.as_str().into(),
            "producer".into(),
            &["r".into(), "s".into()],
            &[],
            DependencyStrategy::ExplicitStructured,
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete_outputs(
            &attempt.as_str().into(),
            ["x", "y"]
                .into_iter()
                .map(|out| OutputSubmission {
                    output: out.into(),
                    artifact: format!("{attempt}/{out}").into(),
                    value: vec![7],
                    declaration: Some(Declaration {
                        source: DeclarationSource::Developer,
                        dependencies: vec![DependencyRef::Resource(if round == 0 && out == "x" {
                            "r".into()
                        } else {
                            "s".into()
                        })],
                    }),
                })
                .collect(),
        )
        .unwrap();
        parity(&c, Default::default());
    }
    assert_eq!(
        c.explain_artifact(&"p0/x".into()),
        Err(Error::StaleDependency)
    );
    c.register_resource("r".into(), "2".into()).unwrap();
    assert!(
        c.plan_actions()
            .unwrap()
            .steps
            .iter()
            .all(|s| s.action == PlanAction::Reuse)
    );
    c.register_resource("s".into(), "2".into()).unwrap();
    c.register_resource("s".into(), "1".into()).unwrap();
    parity(&c, Default::default());
    assert!(
        c.plan_actions()
            .unwrap()
            .steps
            .iter()
            .all(|s| s.validity == ContextValidity::Stale)
    );
}
#[test]
fn ten_thousand_chain_actions_and_one_complete_path() {
    let c = Coherence::with_lifecycle(LifecycleConfig {
        managed_identities: true,
        ..Default::default()
    });
    c.register_resource("r".into(), "1".into()).unwrap();
    let mut previous = None;
    for i in 0..10000 {
        let ids = c
            .new_identities(&[IdentityKind::Attempt, IdentityKind::Artifact])
            .unwrap();
        let a: AttemptId = ids[0].value.as_str().into();
        let out: ArtifactId = ids[1].value.as_str().into();
        let resources = if i == 0 {
            vec![ResourceId::from("r")]
        } else {
            Vec::new()
        };
        c.begin_with_execution(
            a.clone(),
            format!("node/{i:06}").into(),
            &resources,
            previous.as_slice(),
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete(&a, out.clone(), vec![7]).unwrap();
        previous = Some(out);
    }
    assert!(
        c.plan_actions()
            .unwrap()
            .steps
            .iter()
            .all(|s| s.action == PlanAction::Reuse)
    );
    c.register_resource("r".into(), "2".into()).unwrap();
    let actions = c.plan_actions().unwrap();
    assert_eq!(actions.steps.len(), 10000);
    assert!(
        actions
            .steps
            .iter()
            .all(|s| s.validity == ContextValidity::Stale && s.action == PlanAction::Recompute)
    );
    let inspected = c.explain_artifact(&previous.unwrap()).unwrap();
    assert_eq!(inspected.causes.len(), 1);
    assert_eq!(inspected.causes[0].path.len(), 10000);
}
