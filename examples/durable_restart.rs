//! Deterministic observable parity fixture; no execution of the returned plan.
#[cfg(feature = "persistence-sqlite")]
fn main() -> Result<(), co2_core::Error> {
    use co2_core::*;
    let path = std::path::PathBuf::from(
        std::env::args()
            .nth(1)
            .expect("supply a new store in a private directory"),
    );
    let core = Coherence::create_durable(&path, LifecycleConfig::default())?;
    core.register_resource("status".into(), "active-v1".into())?;
    for (name, kind) in [
        ("assessment", ExecutionKind::ProbabilisticReasoning),
        ("approval", ExecutionKind::HumanDecision),
        ("funding", ExecutionKind::IrreversibleOperation),
    ] {
        core.begin_with_execution(name.into(), name.into(), &["status".into()], &[], kind)?;
        core.complete(
            &name.into(),
            name.into(),
            b"synthetic historical result".to_vec(),
        )?;
    }
    core.close()?;
    let core = Coherence::open_durable(&path)?;
    let blocked = core.plan() == Err(Error::RecoveryRequired);
    let retained = core
        .historical_artifact(&"approval".into())?
        .record
        .is_some();
    let boot = core.authority_status()?.boot.unwrap();
    core.reconcile_source("status".into(), "active-v1".into())?;
    let actions = core
        .plan()?
        .steps
        .into_iter()
        .map(|s| {
            format!(
                "\"{}\":\"{}\"",
                s.computation.as_str(),
                match s.action {
                    PlanAction::Reuse => "reuse",
                    PlanAction::Refresh => "refresh",
                    PlanAction::Recompute => "recompute",
                    PlanAction::Revalidate => "revalidate",
                    PlanAction::Block => "block",
                    PlanAction::Escalate => "escalate",
                }
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "{{\"boot\":{boot},\"planning_blocked_before_reconciliation\":{blocked},\"historical_approval_retained\":{retained},\"actions\":{{{actions}}}}}"
    );
    core.close()
}
#[cfg(not(feature = "persistence-sqlite"))]
fn main() {
    eprintln!("enable the persistence-sqlite build feature");
}
