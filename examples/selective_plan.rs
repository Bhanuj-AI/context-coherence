//! Host-owned synthetic lending assessment under the three dependency strategies.
use co2_core::{
    ArtifactId, Coherence, Declaration, DeclarationSource, DependencyRef, DependencyStrategy,
    Error, ExecutionKind, OutputSubmission, PlanAction, PlanPolicy, ResourceId,
};

fn declared(strategy: DependencyStrategy, dependencies: Vec<DependencyRef>) -> Option<Declaration> {
    (strategy == DependencyStrategy::ExplicitStructured).then_some(Declaration {
        source: DeclarationSource::Developer,
        dependencies,
    })
}

fn resource(id: &str) -> DependencyRef {
    DependencyRef::Resource(id.into())
}
fn artifact(id: &str) -> DependencyRef {
    DependencyRef::Artifact(id.into())
}

fn run(strategy: DependencyStrategy) -> Result<(), Error> {
    let core = Coherence::new();
    for name in ["customer-status", "lending-policy", "credit-history"] {
        core.register_resource(name.into(), "v1".into())?;
    }
    // Synthetic values are owned and computed by this host. The declaration
    // below is a trusted developer assertion about each output's full lineage.
    let status = "active";
    let policy = "active customers only";
    let history = "good";
    let accessible: Vec<ResourceId> = ["customer-status", "lending-policy", "credit-history"]
        .iter()
        .map(|s| (*s).into())
        .collect();
    core.begin_with_strategy_and_execution(
        "assess-1".into(),
        "assessments".into(),
        &accessible,
        &[],
        strategy,
        ExecutionKind::Deterministic,
    )?;
    if strategy == DependencyStrategy::RuntimeEnforced {
        let context = core.context(&"assess-1".into())?;
        for id in &accessible {
            context.resource(id)?;
        }
        // This host is not isolated, so these observations do not authorize a
        // narrower dependency set. RuntimeEnforced falls back to all inputs.
    }
    let eligibility = format!("eligible={} (policy: {policy})", status == "active");
    let credit = format!("credit={history}");
    core.complete_outputs(
        &"assess-1".into(),
        vec![
            OutputSubmission {
                output: "eligibility".into(),
                artifact: "eligibility-1".into(),
                value: eligibility.into_bytes(),
                declaration: declared(
                    strategy,
                    vec![resource("customer-status"), resource("lending-policy")],
                ),
            },
            OutputSubmission {
                output: "credit".into(),
                artifact: "credit-1".into(),
                value: credit.into_bytes(),
                declaration: declared(strategy, vec![resource("credit-history")]),
            },
        ],
    )?;
    let assessments: Vec<ArtifactId> = vec!["eligibility-1".into(), "credit-1".into()];
    core.begin_with_strategy_and_execution(
        "recommend-1".into(),
        "recommendation".into(),
        &[],
        &assessments,
        strategy,
        ExecutionKind::ProbabilisticReasoning,
    )?;
    let (eligibility_input, credit_input) = if strategy == DependencyStrategy::RuntimeEnforced {
        let context = core.context(&"recommend-1".into())?;
        (
            context.artifact(&assessments[0])?.value,
            context.artifact(&assessments[1])?.value,
        )
    } else {
        (
            core.record(&assessments[0])?.artifact.value,
            core.record(&assessments[1])?.artifact.value,
        )
    };
    // The recommendation uses only the two captured artifact values.
    let recommendation =
        if eligibility_input.starts_with(b"eligible=true") && credit_input == b"credit=good" {
            "recommend"
        } else {
            "review"
        };
    core.complete_outputs(
        &"recommend-1".into(),
        vec![OutputSubmission {
            output: "recommendation".into(),
            artifact: "recommendation-1".into(),
            value: recommendation.as_bytes().to_vec(),
            declaration: declared(
                strategy,
                vec![artifact("eligibility-1"), artifact("credit-1")],
            ),
        }],
    )?;

    // These are synthetic records of past host actions, not actions performed by Co2.
    core.begin_with_execution(
        "approval-1".into(),
        "human-approval".into(),
        &[],
        &["recommendation-1".into()],
        ExecutionKind::HumanDecision,
    )?;
    core.complete(
        &"approval-1".into(),
        "approval-1".into(),
        b"approved".to_vec(),
    )?;
    core.begin_with_execution(
        "funding-1".into(),
        "funding".into(),
        &[],
        &["approval-1".into()],
        ExecutionKind::IrreversibleOperation,
    )?;
    core.complete(
        &"funding-1".into(),
        "funding-1".into(),
        b"synthetic past funding record".to_vec(),
    )?;
    let policy = PlanPolicy {
        allow_probabilistic_recomputation: true,
    };

    core.register_resource("customer-status".into(), "v2".into())?;
    println!("\n{strategy:?}: customer status v1 -> v2");
    for step in core.plan_with_policy(policy)?.steps {
        println!(
            "  {} / {}: {:?} ({:?})",
            step.computation, step.output, step.action, step.assurance
        );
        println!(
            "    validity={:?}, execution={:?}, reasons={:?}",
            step.validity, step.execution, step.reasons
        );
        for cause in step.causes {
            println!("    {:?}: {:?}", cause.artifact_path, cause.reason);
        }
    }
    let credit_action = core
        .plan_with_policy(policy)?
        .steps
        .into_iter()
        .find(|s| s.output.as_str() == "credit")
        .map(|s| s.action);
    assert_eq!(
        credit_action,
        Some(if strategy == DependencyStrategy::ExplicitStructured {
            PlanAction::Reuse
        } else {
            PlanAction::Recompute
        })
    );
    let plan = core.plan_with_policy(policy)?;
    assert_eq!(
        plan.steps
            .iter()
            .find(|s| s.computation.as_str() == "recommendation")
            .unwrap()
            .action,
        PlanAction::Recompute
    );
    assert_eq!(
        plan.steps
            .iter()
            .find(|s| s.computation.as_str() == "human-approval")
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
    Ok(())
}

fn main() -> Result<(), Error> {
    for strategy in [
        DependencyStrategy::InvocationLevel,
        DependencyStrategy::ExplicitStructured,
        DependencyStrategy::RuntimeEnforced,
    ] {
        run(strategy)?;
    }
    Ok(())
}
