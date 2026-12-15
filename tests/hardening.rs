use co2_core::*;
use std::process::Command;

fn publish(
    c: &Coherence,
    at: &str,
    name: &str,
    out: &str,
    resources: &[ResourceId],
    deps: &[ArtifactId],
    value: u64,
) {
    c.begin_with_execution(
        at.into(),
        name.into(),
        resources,
        deps,
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&at.into(), out.into(), value.to_le_bytes().to_vec())
        .unwrap();
}
fn accounted(causes: &[InvalidationCause]) -> u64 {
    causes
        .iter()
        .map(|c| {
            let paths = c.path.iter().map(|p| 32 + p.as_str().len()).sum::<usize>()
                + c.artifact_path
                    .iter()
                    .map(|p| 32 + p.as_str().len())
                    .sum::<usize>();
            let reason = match &c.reason {
                #[cfg(feature = "dependency-equivalence")]
                InvalidationReason::ContextContinuityChanged {
                    artifact,
                    observed_epoch,
                    current_epoch,
                } => {
                    artifact.as_str().len()
                        + std::mem::size_of_val(observed_epoch)
                        + std::mem::size_of_val(current_epoch)
                }
                InvalidationReason::ResourceChanged { observed, current } => {
                    observed.resource.as_str().len()
                        + observed.version.as_str().len()
                        + current.resource.as_str().len()
                        + current.version.as_str().len()
                }
                InvalidationReason::ArtifactSuperseded { artifact, current } => {
                    artifact.as_str().len() + current.as_str().len()
                }
            };
            (1024 + paths + reason) as u64
        })
        .sum()
}
#[test]
fn complete_explanations_have_exact_accounting_boundaries_and_no_partial_result() {
    let c = Coherence::new();
    c.register_resource("r".into(), "1".into()).unwrap();
    publish(&c, "a", "a", "a1", &["r".into()], &[], 1);
    publish(&c, "b", "b", "b1", &[], &["a1".into()], 2);
    publish(&c, "c", "c", "c1", &[], &["a1".into(), "b1".into()], 3);
    c.register_resource("r".into(), "2".into()).unwrap();
    let full = c.plan().unwrap();
    let required = full.steps.iter().map(|s| accounted(&s.causes)).sum();
    assert_eq!(
        c.plan_with_budget(
            PlanPolicy::default(),
            ExplanationBudget {
                max_bytes: required
            }
        )
        .unwrap(),
        full
    );
    assert_eq!(
        c.plan_with_budget(
            PlanPolicy::default(),
            ExplanationBudget {
                max_bytes: required - 1
            }
        ),
        Err(Error::ExplanationBudgetExceeded {
            max_bytes: required - 1
        })
    );
    for step in &full.steps {
        let cost = accounted(&step.causes);
        assert_eq!(
            c.explain_artifact_with_budget(
                &step.artifact,
                PlanPolicy::default(),
                ExplanationBudget { max_bytes: cost }
            )
            .unwrap(),
            *step
        );
    }
    // Supersession is a terminal cause, not a traversal into the current producer.
    publish(&c, "new", "a", "a2", &["r".into()], &[], 1);
    let full = c.plan().unwrap();
    let required = full.steps.iter().map(|s| accounted(&s.causes)).sum();
    assert_eq!(
        c.plan_with_budget(
            PlanPolicy::default(),
            ExplanationBudget {
                max_bytes: required
            }
        )
        .unwrap(),
        full
    );
    assert!(c.plan_actions().is_ok());
}
#[test]
fn exponential_routes_are_rejected_before_materialisation_even_at_maximum_budget() {
    let c = Coherence::new();
    c.register_resource("r".into(), "1".into()).unwrap();
    let mut prior = vec![];
    for level in 0..80 {
        let mut next = vec![];
        for side in 0..2 {
            let name = format!("{level:03}-{side}");
            let resources = if level == 0 { vec!["r".into()] } else { vec![] };
            publish(&c, &name, &name, &name, &resources, &prior, 1);
            next.push(name.into());
        }
        prior = next;
    }
    publish(&c, "unrelated", "unrelated", "unrelated", &[], &[], 7);
    c.register_resource("r".into(), "2".into()).unwrap();
    assert_eq!(c.plan_actions().unwrap().steps.len(), 161);
    for budget in [
        ExplanationBudget::default(),
        ExplanationBudget {
            max_bytes: u64::MAX,
        },
    ] {
        assert_eq!(
            c.plan_with_budget(PlanPolicy::default(), budget),
            Err(Error::ExplanationBudgetExceeded {
                max_bytes: budget.max_bytes
            })
        );
        assert_eq!(
            c.explain_artifact_with_budget(&prior[0], PlanPolicy::default(), budget),
            Err(Error::ExplanationBudgetExceeded {
                max_bytes: budget.max_bytes
            })
        );
    }
    assert!(
        c.explain_artifact_with_budget(
            &"unrelated".into(),
            PlanPolicy::default(),
            ExplanationBudget { max_bytes: 0 }
        )
        .unwrap()
        .causes
        .is_empty()
    );
}
#[test]
fn identifier_bytes_are_budgeted_and_zero_budget_allows_valid_outputs() {
    let c = Coherence::new();
    let id = ResourceId::from("🌳".repeat(4096));
    c.register_resource(id.clone(), "1".into()).unwrap();
    publish(&c, "a", "a", "a", std::slice::from_ref(&id), &[], 1);
    assert!(
        c.plan_with_budget(PlanPolicy::default(), ExplanationBudget { max_bytes: 0 })
            .is_ok()
    );
    c.register_resource(id, "2".into()).unwrap();
    assert_eq!(
        c.plan_with_budget(PlanPolicy::default(), ExplanationBudget { max_bytes: 1024 }),
        Err(Error::ExplanationBudgetExceeded { max_bytes: 1024 })
    );
}
#[test]
fn deep_chain_lifecycle_is_safe_in_a_small_stack_subprocess() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "deep_chain_worker", "--nocapture"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("deep lifecycle complete"));
}
#[test]
#[ignore = "isolated child invoked by deep_chain_lifecycle_is_safe_in_a_small_stack_subprocess"]
fn deep_chain_worker() {
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let c = Coherence::with_lifecycle(LifecycleConfig {
                retention: Some(RetentionPolicy::default()),
                ..Default::default()
            });
            c.register_resource("r".into(), "1".into()).unwrap();
            let n = 10000;
            let mut ids = Vec::<ArtifactId>::new();
            for i in 0..n {
                let name = format!("c/{i:06}");
                let out = format!("initial/{i}");
                let resources = if i == 0 { vec!["r".into()] } else { vec![] };
                let deps = ids.last().cloned().into_iter().collect::<Vec<_>>();
                publish(&c, &out, &name, &out, &resources, &deps, i + 1);
                ids.push(out.into());
            }
            assert!(matches!(
                c.artifact_status(ids.last().unwrap()).unwrap(),
                ArtifactStatus::Current(ContextValidity::Valid)
            ));
            c.collect().unwrap();
            assert!(
                c.plan_actions()
                    .unwrap()
                    .steps
                    .iter()
                    .all(|s| s.action == PlanAction::Reuse)
            );
            // Equal-byte replacement invalidates a deep consumer. Prewarm includes
            // mismatched-generation producers, not merely currently matching edges.
            let middle = n / 2;
            publish(
                &c,
                "middle-attempt",
                &format!("c/{middle:06}"),
                "middle-output",
                &[],
                &[ids[middle as usize - 1].clone()],
                middle + 1,
            );
            ids[middle as usize] = "middle-output".into();
            assert!(matches!(
                c.artifact_status(ids.last().unwrap()).unwrap(),
                ArtifactStatus::Current(ContextValidity::Stale)
            ));
            c.register_resource("r".into(), "2".into()).unwrap();
            assert!(matches!(
                c.plan(),
                Err(Error::ExplanationBudgetExceeded { .. })
            ));
            assert_eq!(
                c.explain_artifact(ids.last().unwrap()).unwrap().causes[0]
                    .path
                    .len(),
                (n - middle - 1) as usize
            );
            for i in 0..n {
                let name = format!("c/{i:06}");
                let out = format!("replacement/{i}");
                let resources = if i == 0 { vec!["r".into()] } else { vec![] };
                let deps = if i == 0 {
                    vec![]
                } else {
                    vec![ids[i as usize - 1].clone()]
                };
                publish(&c, &out, &name, &out, &resources, &deps, i + 2);
                ids[i as usize] = out.into();
            }
            c.collect().unwrap();
            assert!(
                c.plan()
                    .unwrap()
                    .steps
                    .iter()
                    .all(|s| s.action == PlanAction::Reuse)
            );
            assert_eq!(
                c.record(ids.last().unwrap()).unwrap().artifact.value,
                (n + 1).to_le_bytes()
            );
            c.register_resource("r".into(), "3".into()).unwrap();
            assert_eq!(
                c.explain_artifact(ids.last().unwrap()).unwrap().causes[0]
                    .path
                    .len(),
                n as usize
            );
            println!("deep lifecycle complete");
        })
        .unwrap()
        .join()
        .unwrap();
}
