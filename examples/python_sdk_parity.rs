//! Identical fixture is replayed through the Python SDK by test_parity.py.
use co2_core::*;

fn print_plan(core: &Coherence, phase: &str, policy: PlanPolicy) {
    for step in core.plan_with_policy(policy).unwrap().steps {
        let mut reasons = Vec::new();
        for reason in step.reasons {
            match reason {
                PlanReason::PrerequisiteNotReady {
                    computation,
                    output,
                    artifact,
                    action,
                } => reasons.push(format!(
                    "PrerequisiteNotReady({computation},{output},{artifact},{action:?})"
                )),
                other => reasons.push(format!("{other:?}")),
            }
        }
        let paths = step
            .causes
            .iter()
            .map(|cause| {
                cause
                    .artifact_path
                    .iter()
                    .map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(">")
            })
            .collect::<Vec<_>>()
            .join(",");
        println!(
            "{phase}|{}|{}|{:?}|{:?}|{:?}|{}|{paths}",
            step.computation,
            step.output,
            step.validity,
            step.action,
            step.assurance,
            reasons.join(",")
        );
    }
}
fn main() {
    let core = Coherence::new();
    core.register_resource("status".into(), "1".into()).unwrap();
    core.register_resource("other".into(), "1".into()).unwrap();
    core.begin_with_strategy_and_execution(
        "a".into(),
        "assess".into(),
        &["status".into(), "other".into()],
        &[],
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::ProbabilisticReasoning,
    )
    .unwrap();
    let declaration = |source| {
        Some(Declaration {
            source,
            dependencies: vec![DependencyRef::Resource("status".into())],
        })
    };
    let records = core
        .complete_outputs(
            &"a".into(),
            vec![
                OutputSubmission {
                    output: "developer".into(),
                    artifact: "dev".into(),
                    value: b"yes".to_vec(),
                    declaration: declaration(DeclarationSource::Developer),
                },
                OutputSubmission {
                    output: "model".into(),
                    artifact: "llm".into(),
                    value: b"maybe".to_vec(),
                    declaration: declaration(DeclarationSource::Llm),
                },
            ],
        )
        .unwrap();
    for record in records {
        println!(
            "record|{}|{:?}|{}|{}",
            record.artifact.id,
            record.provenance.assurance,
            record.provenance.effective.len(),
            record.artifact.value.len()
        );
    }
    core.begin_with_strategy_and_execution(
        "b".into(),
        "runtime".into(),
        &[],
        &["dev".into()],
        DependencyStrategy::RuntimeEnforced,
        ExecutionKind::Deterministic,
    )
    .unwrap();
    core.context(&"b".into())
        .unwrap()
        .artifact(&"dev".into())
        .unwrap();
    let r = core
        .complete(&"b".into(), "runtime-out".into(), b"runtime".to_vec())
        .unwrap();
    println!(
        "observed|{:?}|{}",
        r.provenance.assurance,
        r.provenance.observed.len()
    );
    core.begin_with_execution(
        "c".into(),
        "approval".into(),
        &[],
        &["llm".into()],
        ExecutionKind::HumanDecision,
    )
    .unwrap();
    core.complete(&"c".into(), "approval-out".into(), b"approved".to_vec())
        .unwrap();
    core.register_resource("other".into(), "2".into()).unwrap();
    print_plan(&core, "default", PlanPolicy::default());
    print_plan(
        &core,
        "permitted",
        PlanPolicy {
            allow_probabilistic_recomputation: true,
        },
    );
    core.begin_with_execution(
        "late".into(),
        "late".into(),
        &["status".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    core.register_resource("status".into(), "2".into()).unwrap();
    println!(
        "late|{:?}",
        core.complete(&"late".into(), "late-out".into(), vec![])
            .unwrap_err()
    );
}
