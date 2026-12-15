//! Native synthetic values only; no external operation or model execution.
#[cfg(feature = "dependency-equivalence")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use co2_core::equivalence::*;
    use co2_core::*;
    use std::collections::BTreeMap;
    fn execute(
        name: &'static str,
        value: &[u8],
        counts: &mut BTreeMap<&'static str, u64>,
    ) -> Vec<u8> {
        *counts.entry(name).or_default() += 1;
        value.to_vec()
    }
    let mut executions = BTreeMap::new();
    let c = Coherence::with_dependency_equivalence(
        LifecycleConfig::default(),
        EquivalenceLimits::default(),
    )?;
    c.register_mandatory_resource("consumer-code".into(), "1".into())?;
    c.register_resource("status".into(), "1".into())?;
    c.begin_with_execution(
        "a1".into(),
        "assessment".into(),
        &["status".into()],
        &[],
        ExecutionKind::Deterministic,
    )?;
    c.complete(
        &"a1".into(),
        "A1".into(),
        execute("assessment", b"eligible", &mut executions),
    )?;
    c.begin_contracted(
        "b1".into(),
        "summary".into(),
        &["consumer-code".into()],
        &["A1".into()],
        DependencyStrategy::InvocationLevel,
        ExecutionKind::Deterministic,
        &[TrustedOutputContract {
            output: OutputId::default(),
            artifact_inputs: vec![("A1".into(), DependencySemantics::ExactBytes)],
            mandatory_controls: vec!["consumer-code".into()],
        }],
    )?;
    c.complete(
        &"b1".into(),
        "B1".into(),
        execute("summary", b"synthetic summary", &mut executions),
    )?;
    let original = c.record(&"B1".into())?;
    for (name, kind, input) in [
        ("strict-child", ExecutionKind::Deterministic, "B1"),
        ("approval", ExecutionKind::HumanDecision, "B1"),
        ("funding", ExecutionKind::IrreversibleOperation, "approval"),
    ] {
        c.begin_with_execution(name.into(), name.into(), &[], &[input.into()], kind)?;
        c.complete(
            &name.into(),
            name.into(),
            execute(name, b"", &mut executions),
        )?;
    }
    c.register_resource("status".into(), "2".into())?;
    c.begin_with_execution(
        "a2".into(),
        "assessment".into(),
        &["status".into()],
        &[],
        ExecutionKind::Deterministic,
    )?;
    c.complete(
        &"a2".into(),
        "A2".into(),
        execute("assessment", b"eligible", &mut executions),
    )?;
    println!("Before reconciliation: {:?}", c.assess_reuse(&"B1".into())?);
    let before_reconciliation = executions.clone();
    println!("Reconciliation: {:?}", c.reconcile_reuse(&"B1".into())?);
    assert_eq!(executions, before_reconciliation);
    assert_eq!(c.record(&"B1".into())?, original);
    println!("Actual synthetic execution counts: {executions:?}");
    for step in c.plan_actions()?.steps {
        println!(
            "{}: {:?} {:?}",
            step.computation, step.validity, step.action
        );
    }
    Ok(())
}
#[cfg(not(feature = "dependency-equivalence"))]
fn main() {
    eprintln!("Enable --features dependency-equivalence for this native-only demonstration.");
}
