use super::{driver::*, model::*, sqlite::SqliteFoundation};
use crate::*;
use std::{
    path::PathBuf,
    sync::{
        Arc, Barrier,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};
static NEXT: AtomicU64 = AtomicU64::new(1);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "co2-tx-{}-{}",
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
fn core(t: &Temp) -> Coherence {
    fresh(
        &t.db(),
        LifecycleConfig {
            retention: Some(RetentionPolicy::default()),
            ..Default::default()
        },
    )
    .unwrap()
}
fn image(c: &Coherence) -> DomainImage {
    let s = c.state.lock().unwrap();
    s.durable.as_ref().unwrap().sqlite.read().unwrap()
}
fn consistent(c: &Coherence) {
    let s = c.state.lock().unwrap();
    let d = s.durable.as_ref().unwrap();
    assert_eq!(d.image, d.sqlite.read().unwrap());
    assert_eq!(
        d.image,
        DomainImage::capture(&s, d.image.identity.clone()).unwrap()
    );
}
fn publish(c: &Coherence, a: &str, comp: &str, art: &str) {
    c.begin_with_execution(
        a.into(),
        comp.into(),
        &["r".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&a.into(), art.into(), vec![0, 255]).unwrap();
}
#[test]
fn every_mutation_durable_matches_memory_and_sql() {
    let t = Temp::new();
    let d = core(&t);
    assert!(
        super::prepared::PreparedMutation::prepare(&d, image(&d).identity, |_| Ok(())).is_err()
    );
    let m = Coherence::with_lifecycle(LifecycleConfig {
        retention: Some(RetentionPolicy::default()),
        ..Default::default()
    });
    super::tests::mutation_script(&d, false);
    super::tests::mutation_script(&m, false);
    assert_eq!(m.plan().unwrap(), d.plan().unwrap());
    consistent(&d);
    let mut expected = super::tests::capture(&m);
    let actual = image(&d);
    expected.identity = actual.identity.clone();
    assert_eq!(expected, actual);
}
#[test]
fn strategies_classifications_dynamic_equal_outputs_and_aba_parity() {
    let t = Temp::new();
    let d = core(&t);
    let m = Coherence::with_lifecycle(LifecycleConfig {
        retention: Some(RetentionPolicy::default()),
        ..Default::default()
    });
    let script = |c: &Coherence| {
        c.register_resource("r".into(), "1".into()).unwrap();
        c.register_resource("s".into(), "1".into()).unwrap();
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
            let a = format!("kind{i}");
            c.begin_with_execution(
                a.as_str().into(),
                a.as_str().into(),
                &["r".into()],
                &[],
                kind,
            )
            .unwrap();
            c.complete(&a.as_str().into(), a.as_str().into(), vec![0])
                .unwrap();
        }
        for (name, strategy) in [
            ("inv", DependencyStrategy::InvocationLevel),
            ("dev", DependencyStrategy::ExplicitStructured),
            ("llm", DependencyStrategy::ExplicitStructured),
            ("runtime", DependencyStrategy::RuntimeEnforced),
        ] {
            for round in 0..2 {
                let a = format!("{name}/{round}");
                c.begin_with_strategy_and_execution(
                    a.as_str().into(),
                    name.into(),
                    &["r".into(), "s".into()],
                    &[],
                    strategy,
                    ExecutionKind::Deterministic,
                )
                .unwrap();
                c.context(&a.as_str().into())
                    .unwrap()
                    .resource(&"s".into())
                    .unwrap();
                let declaration =
                    (strategy == DependencyStrategy::ExplicitStructured).then(|| Declaration {
                        source: if name == "llm" {
                            DeclarationSource::Llm
                        } else {
                            DeclarationSource::Developer
                        },
                        dependencies: if round == 0 {
                            vec![
                                DependencyRef::Resource("r".into()),
                                DependencyRef::Resource("s".into()),
                            ]
                        } else {
                            vec![DependencyRef::Resource("s".into())]
                        },
                    });
                c.complete_outputs(
                    &a.as_str().into(),
                    vec![
                        OutputSubmission {
                            output: "x".into(),
                            artifact: a.as_str().into(),
                            value: vec![0, 255],
                            declaration: declaration.clone(),
                        },
                        OutputSubmission {
                            output: "y".into(),
                            artifact: format!("{a}/y").into(),
                            value: vec![0, 255],
                            declaration,
                        },
                    ],
                )
                .unwrap();
                if round == 0 {
                    let consumer = format!("{name}/consumer");
                    c.begin_with_execution(
                        consumer.as_str().into(),
                        consumer.as_str().into(),
                        &[],
                        &[a.as_str().into()],
                        ExecutionKind::Deterministic,
                    )
                    .unwrap();
                    c.complete(&consumer.as_str().into(), consumer.as_str().into(), vec![0])
                        .unwrap();
                }
            }
        }
        c.begin("late".into(), "late".into(), &["r".into()], &[])
            .unwrap();
        c.register_resource("r".into(), "2".into()).unwrap();
        c.register_resource("r".into(), "1".into()).unwrap();
        assert_eq!(
            c.complete(&"late".into(), "bad".into(), vec![]),
            Err(Error::StaleDependency)
        );
        c.abandon(&"late".into()).unwrap();
    };
    script(&m);
    script(&d);
    assert_eq!(m.plan().unwrap(), d.plan().unwrap());
    assert_eq!(
        m.plan_with_policy(PlanPolicy {
            allow_probabilistic_recomputation: true
        })
        .unwrap(),
        d.plan_with_policy(PlanPolicy {
            allow_probabilistic_recomputation: true
        })
        .unwrap()
    );
    let mut a = super::tests::capture(&m);
    let b = image(&d);
    a.identity = b.identity.clone();
    assert_eq!(a, b);
    consistent(&d);
}
#[test]
fn persistent_reservations_namespace_fences_collection_and_exhaustion() {
    let t = Temp::new();
    let c = fresh(&t.db(), LifecycleConfig::bounded()).unwrap();
    let t2 = Temp::new();
    let other = fresh(&t2.db(), LifecycleConfig::bounded()).unwrap();
    let a = c.new_identity(IdentityKind::Attempt).unwrap();
    let out = c.new_identity(IdentityKind::Artifact).unwrap();
    assert!(a.starts_with("\0co2-durable:2:"));
    assert_eq!(image(&c).lifecycle.outstanding.len(), 2);
    assert!(
        other
            .begin(a.as_str().into(), "c".into(), &[], &[])
            .is_err()
    );
    assert!(c.discard_identity(IdentityKind::Artifact, &a).is_err());
    c.begin(a.as_str().into(), "c".into(), &[], &[]).unwrap();
    c.complete(&a.as_str().into(), out.as_str().into(), vec![])
        .unwrap();
    c.collect().unwrap();
    assert!(c.begin(a.as_str().into(), "c".into(), &[], &[]).is_err());
    let burn = c.new_identity(IdentityKind::Artifact).unwrap();
    c.discard_identity(IdentityKind::Artifact, &burn).unwrap();
    assert!(c.discard_identity(IdentityKind::Artifact, &burn).is_err());
    consistent(&c);
    // Set the issuance floor through the driver: exact MAX is persisted and exhaustion
    // returns a domain error without wrap or a new reservation.
    c.mutate(|s| {
        s.lifecycle.issued[0] = u64::MAX;
        Ok(())
    })
    .unwrap();
    let before = image(&c);
    assert_eq!(
        c.new_identity(IdentityKind::Attempt),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(image(&c), before);
    assert!(fresh(&t.db(), LifecycleConfig::default()).is_err());
}
#[test]
fn domain_error_side_effects_and_real_partial_write_rollback() {
    let t = Temp::new();
    let c = fresh(
        &t.db(),
        LifecycleConfig {
            max_resources: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    c.register_resource("r".into(), "1".into()).unwrap();
    let before = image(&c);
    assert!(matches!(
        c.register_resource("x".into(), "1".into()),
        Err(Error::CapacityExceeded { .. })
    ));
    assert_eq!(
        image(&c).lifecycle.capacity_rejections,
        before.lifecycle.capacity_rejections + 1
    );
    let old = image(&c);
    let s = c.state.lock().unwrap();
    s.durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TRIGGER fail_sections BEFORE INSERT ON main.foundation_sections WHEN NEW.name='resources' BEGIN SELECT RAISE(ABORT,'actual native SQLite fault'); END;").unwrap();
    drop(s);
    assert_eq!(
        c.register_resource("r".into(), "2".into()),
        Err(Error::StorageRolledBack)
    );
    assert_eq!(image(&c), old);
    assert!(c.plan().is_ok());
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute_batch("DROP TRIGGER fail_sections")
        .unwrap();
    c.register_resource("r".into(), "2".into()).unwrap();
    c.begin("batch".into(), "batch".into(), &["r".into()], &[])
        .unwrap();
    let outputs = ["x", "y"]
        .into_iter()
        .map(|name| OutputSubmission {
            output: name.into(),
            artifact: name.into(),
            value: vec![0, 255],
            declaration: None,
        })
        .collect::<Vec<_>>();
    let before = image(&c);
    c.state.lock().unwrap().durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TRIGGER batch_failure BEFORE INSERT ON main.foundation_sections WHEN NEW.name='records' BEGIN SELECT RAISE(ABORT,'multi-output storage failure'); END").unwrap();
    assert_eq!(
        c.complete_outputs(&"batch".into(), outputs.clone()),
        Err(Error::StorageRolledBack)
    );
    assert_eq!(image(&c), before);
    assert!(matches!(
        image(&c).attempts[&AttemptId::from("batch")],
        AttemptImage::Pending(_)
    ));
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute_batch("DROP TRIGGER batch_failure")
        .unwrap();
    assert_eq!(
        c.complete_outputs(&"batch".into(), outputs).unwrap().len(),
        2
    );
    consistent(&c);
}
fn rejected(c: &Coherence) {
    assert!(diagnostics(c).unwrap().0.is_some());
    assert_eq!(c.plan(), Err(Error::AuthorityFaulted));
    assert_eq!(
        c.new_identity(IdentityKind::Attempt),
        Err(Error::AuthorityFaulted)
    );
    assert_eq!(
        c.register_resource("r".into(), "3".into()),
        Err(Error::AuthorityFaulted)
    );
    assert!(matches!(
        c.context(&"a".into()),
        Err(Error::AuthorityFaulted)
    ));
    assert_eq!(
        c.artifact_status(&"out".into()),
        Err(Error::AuthorityFaulted)
    );
    assert_eq!(c.record(&"out".into()), Err(Error::AuthorityFaulted));
    assert_eq!(c.collect(), Err(Error::AuthorityFaulted));
    assert!(matches!(
        c.enroll_local("p".into(), "1".into(), std::collections::BTreeMap::new()),
        Err(Error::AuthorityFaulted)
    ));
}
#[test]
fn uncertain_commit_and_postcommit_materialisation_fail_closed_without_compensation() {
    for inject in [Inject::AmbiguousAfterCommit, Inject::Materialization] {
        let t = Temp::new();
        let c = core(&t);
        c.register_resource("r".into(), "1".into()).unwrap();
        c.begin("a".into(), "c".into(), &["r".into()], &[]).unwrap();
        c.state.lock().unwrap().durable.as_mut().unwrap().inject = inject;
        assert_eq!(
            c.complete(&"a".into(), "out".into(), vec![9]),
            Err(Error::AuthorityFaulted)
        );
        rejected(&c);
        let stored = image(&c);
        assert!(stored.records.contains_key(&ArtifactId::from("out")));
        assert!(matches!(
            stored.attempts[&AttemptId::from("a")],
            AttemptImage::Completed
        ));
        assert!(c.state.lock().unwrap().records.is_empty());
    }
}
#[test]
fn actual_sqlite_commit_error_is_conservatively_faulted() {
    let t = Temp::new();
    let c = core(&t);
    let old = image(&c);
    c.state.lock().unwrap().durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TABLE parent(id INTEGER PRIMARY KEY); CREATE TEMP TABLE child(id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED); CREATE TEMP TRIGGER fail_commit AFTER INSERT ON main.foundation_sections WHEN NEW.name='resources' BEGIN INSERT INTO child VALUES(999); END;").unwrap();
    assert_eq!(
        c.register_resource("r".into(), "1".into()),
        Err(Error::AuthorityFaulted)
    );
    assert_eq!(image(&c), old);
    rejected(&c);
}
#[test]
fn concurrent_update_publication_and_collection_are_one_serial_order() {
    let t = Temp::new();
    let c = Arc::new(core(&t));
    c.register_resource("r".into(), "1".into()).unwrap();
    c.begin("a".into(), "c".into(), &["r".into()], &[]).unwrap();
    let b = Arc::new(Barrier::new(3));
    let update = {
        let c = c.clone();
        let b = b.clone();
        thread::spawn(move || {
            b.wait();
            c.register_resource("r".into(), "2".into())
        })
    };
    let complete = {
        let c = c.clone();
        let b = b.clone();
        thread::spawn(move || {
            b.wait();
            c.complete(&"a".into(), "out".into(), vec![])
        })
    };
    b.wait();
    let gc = {
        let c = c.clone();
        thread::spawn(move || c.collect())
    };
    update.join().unwrap().unwrap();
    let result = complete.join().unwrap();
    gc.join().unwrap().unwrap();
    if result.is_ok() {
        assert_eq!(c.plan().unwrap().steps[0].validity, ContextValidity::Stale)
    } else {
        assert_eq!(result, Err(Error::StaleDependency));
    }
    consistent(&c);
}
#[test]
fn failed_collection_rolls_back_and_pending_full_history_remains() {
    let t = Temp::new();
    let c = core(&t);
    c.register_resource("r".into(), "1".into()).unwrap();
    publish(&c, "a", "producer", "old");
    c.begin("pending".into(), "consumer".into(), &[], &["old".into()])
        .unwrap();
    publish(&c, "b", "producer", "new");
    c.collect().unwrap();
    assert!(image(&c).records.contains_key(&ArtifactId::from("old")));
    c.abandon(&"pending".into()).unwrap();
    let old = image(&c);
    c.state.lock().unwrap().durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TRIGGER no_gc BEFORE INSERT ON main.foundation_sections WHEN NEW.name='records' BEGIN SELECT RAISE(ABORT,'collection storage error'); END").unwrap();
    assert_eq!(c.collect(), Err(Error::StorageRolledBack));
    assert_eq!(old, image(&c));
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute_batch("DROP TRIGGER no_gc")
        .unwrap();
    c.collect().unwrap();
    assert!(!image(&c).records.contains_key(&ArtifactId::from("old")));
    consistent(&c);
}
#[test]
#[ignore = "child process worker, invoked only by process_termination test"]
fn crash_worker() {
    let path = PathBuf::from(std::env::var("CO2_PRIVATE_CRASH_DB").unwrap());
    let c = fresh(&path, LifecycleConfig::default()).unwrap();
    c.register_resource("r".into(), "1".into()).unwrap();
}
#[test]
fn process_termination_before_and_after_native_commit() {
    for point in ["before_commit", "after_commit"] {
        let t = Temp::new();
        let marker = t.0.join("marker");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "persistence::authority_tests::crash_worker",
                "--nocapture",
            ])
            .env("CO2_PRIVATE_CRASH_DB", t.db())
            .env("CO2_PRIVATE_CRASH_POINT", point)
            .env("CO2_PRIVATE_CRASH_MARKER", &marker)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !marker.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "worker did not reach {point}"
            );
            assert!(child.try_wait().unwrap().is_none());
            thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        let i = SqliteFoundation::open(&t.db()).unwrap().read().unwrap();
        assert_eq!(
            i.resources.contains_key(&ResourceId::from("r")),
            point == "after_commit"
        );
        assert_eq!(i.identity.revision, u64::from(point == "after_commit"));
    }
}

#[test]
fn identity_batch_commit_rollback_and_restart_are_all_or_none() {
    let t = Temp::new();
    let c = core(&t);
    let old = image(&c);
    c.state.lock().unwrap().durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TRIGGER identity_failure BEFORE INSERT ON main.foundation_sections WHEN NEW.name='lifecycle' BEGIN SELECT RAISE(ABORT,'identity reservation write fault'); END").unwrap();
    let kinds = [
        IdentityKind::Attempt,
        IdentityKind::Artifact,
        IdentityKind::Execution,
    ];
    assert_eq!(c.new_identities(&kinds), Err(Error::StorageRolledBack));
    assert_eq!(image(&c), old);
    consistent(&c);
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute_batch("DROP TRIGGER identity_failure")
        .unwrap();
    let before = c
        .state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .transactions;
    let ids = c.new_identities(&kinds).unwrap();
    assert_eq!(
        c.state
            .lock()
            .unwrap()
            .durable
            .as_ref()
            .unwrap()
            .transactions,
        before + 1
    );
    assert_eq!(image(&c).lifecycle.issued, [1; 3]);
    consistent(&c);
    c.close().unwrap();
    let reopened = Coherence::open_durable(t.db()).unwrap();
    for id in ids {
        assert!(reopened.discard_identity(id.kind, &id.value).is_err());
    }
    assert!(
        reopened
            .new_identities(&kinds)
            .unwrap()
            .iter()
            .all(|id| id.value.ends_with(":2"))
    );
}
#[test]
fn identity_batch_lost_ack_and_materialisation_fault_preserve_committed_floors() {
    for inject in [Inject::AmbiguousAfterCommit, Inject::Materialization] {
        let t = Temp::new();
        let c = core(&t);
        c.state.lock().unwrap().durable.as_mut().unwrap().inject = inject;
        assert_eq!(
            c.new_identities(&[
                IdentityKind::Attempt,
                IdentityKind::Artifact,
                IdentityKind::Execution
            ]),
            Err(Error::AuthorityFaulted)
        );
        assert_eq!(image(&c).lifecycle.issued, [1; 3]);
        assert_eq!(c.state.lock().unwrap().lifecycle.issued, [0; 3]);
        assert_eq!(
            c.new_identity(IdentityKind::Attempt),
            Err(Error::AuthorityFaulted)
        );
        c.close().unwrap();
        let reopened = Coherence::open_durable(t.db()).unwrap();
        assert!(
            reopened
                .new_identity(IdentityKind::Attempt)
                .unwrap()
                .ends_with(":2")
        );
        assert_eq!(
            reopened
                .lifecycle_statistics()
                .unwrap()
                .outstanding_identities,
            1
        );
    }
}
#[test]
fn identity_batch_real_commit_error_faults_without_partial_issuance() {
    let t = Temp::new();
    let c = core(&t);
    let before = image(&c);
    c.state.lock().unwrap().durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TABLE identity_parent(id INTEGER PRIMARY KEY); CREATE TEMP TABLE identity_child(id INTEGER REFERENCES identity_parent(id) DEFERRABLE INITIALLY DEFERRED); CREATE TEMP TRIGGER identity_commit_failure AFTER INSERT ON main.foundation_sections WHEN NEW.name='lifecycle' BEGIN INSERT INTO identity_child VALUES(999); END").unwrap();
    assert_eq!(
        c.new_identities(&[IdentityKind::Attempt, IdentityKind::Artifact]),
        Err(Error::AuthorityFaulted)
    );
    assert_eq!(image(&c), before);
}
#[test]
#[ignore = "identity batch crash worker"]
fn identity_batch_crash_worker() {
    let path = PathBuf::from(std::env::var("CO2_PRIVATE_CRASH_DB").unwrap());
    let c = fresh(&path, Default::default()).unwrap();
    c.new_identities(&[
        IdentityKind::Attempt,
        IdentityKind::Artifact,
        IdentityKind::Execution,
    ])
    .unwrap();
}
#[test]
fn identity_batch_sigkill_has_complete_old_or_new_reservations() {
    for point in ["before_commit", "after_commit"] {
        let t = Temp::new();
        let marker = t.0.join("batch-marker");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "persistence::authority_tests::identity_batch_crash_worker",
            ])
            .env("CO2_PRIVATE_CRASH_DB", t.db())
            .env("CO2_PRIVATE_CRASH_POINT", point)
            .env("CO2_PRIVATE_CRASH_MARKER", &marker)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !marker.exists() {
            assert!(std::time::Instant::now() < deadline);
            assert!(child.try_wait().unwrap().is_none());
            thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        let stored = SqliteFoundation::open(&t.db()).unwrap().read().unwrap();
        assert_eq!(
            stored.lifecycle.issued,
            if point == "after_commit" {
                [1; 3]
            } else {
                [0; 3]
            }
        );
        assert_eq!(
            stored.lifecycle.outstanding.len(),
            if point == "after_commit" { 3 } else { 0 }
        );
        let recovered = Coherence::open_durable(t.db()).unwrap();
        assert_eq!(
            recovered
                .lifecycle_statistics()
                .unwrap()
                .outstanding_identities,
            0
        );
        assert!(
            recovered
                .new_identity(IdentityKind::Attempt)
                .unwrap()
                .ends_with(if point == "after_commit" { ":2" } else { ":1" })
        );
    }
}

#[test]
fn lifecycle_candidate_preserves_engine_and_immutable_snapshot_ownership() {
    let t = Temp::new();
    let c = core(&t);
    c.register_resource("r".into(), "1".into()).unwrap();
    c.begin_with_execution(
        "a".into(),
        "c".into(),
        &["r".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&"a".into(), "artifact".into(), vec![42; 1024 * 1024])
        .unwrap();
    let captured = image(&c);
    let engine_before = c.state.lock().unwrap().engine.statistics();
    let bundle = c
        .new_identities(&[IdentityKind::Attempt, IdentityKind::Artifact])
        .unwrap();
    let engine_after = c.state.lock().unwrap().engine.statistics();
    assert_eq!(engine_before, engine_after);
    assert_eq!(c.plan_actions().unwrap().steps[0].action, PlanAction::Reuse);
    for id in bundle {
        c.discard_identity(id.kind, &id.value).unwrap();
    }
    c.register_resource("r".into(), "2".into()).unwrap();
    assert_eq!(
        c.plan_actions().unwrap().steps[0].validity,
        ContextValidity::Stale
    );
    assert_eq!(
        captured.records[&ArtifactId::from("artifact")]
            .artifact
            .value,
        vec![42; 1024 * 1024]
    );
    let record = captured.records[&ArtifactId::from("artifact")].as_ref();
    assert_eq!(
        super::codec::encode(record).unwrap(),
        super::codec::encode(&std::sync::Arc::new(record.clone())).unwrap()
    );
}

#[test]
fn unchanged_records_are_not_rewritten_and_two_changed_sections_roll_back() {
    let t = Temp::new();
    let c = fresh(
        &t.db(),
        LifecycleConfig {
            managed_identities: true,
            ..Default::default()
        },
    )
    .unwrap();
    c.register_resource("r".into(), "1".into()).unwrap();
    let before = image(&c);
    // A records-write trigger must never run for identity reservation.
    c.state.lock().unwrap().durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TRIGGER untouched_records BEFORE INSERT ON main.foundation_sections WHEN NEW.name='records' BEGIN SELECT RAISE(ABORT,'unchanged records must not be rewritten'); END;").unwrap();
    let bundle = c
        .new_identities(&[IdentityKind::Attempt, IdentityKind::Artifact])
        .unwrap();
    assert_eq!(image(&c).records, before.records);
    let old = image(&c);
    // begin writes attempts before lifecycle. Reject the later statement and
    // verify rollback restores BOTH sections plus the metadata revision.
    c.state.lock().unwrap().durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TRIGGER later_section BEFORE INSERT ON main.foundation_sections WHEN NEW.name='lifecycle' BEGIN SELECT RAISE(ABORT,'second section fails'); END;").unwrap();
    assert_eq!(
        c.begin(
            bundle[0].value.as_str().into(),
            "c".into(),
            &["r".into()],
            &[]
        ),
        Err(Error::StorageRolledBack)
    );
    assert_eq!(image(&c), old);
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute_batch("DROP TRIGGER later_section; DROP TRIGGER untouched_records;")
        .unwrap();
    c.begin(
        bundle[0].value.as_str().into(),
        "c".into(),
        &["r".into()],
        &[],
    )
    .unwrap();
    c.complete(
        &bundle[0].value.as_str().into(),
        bundle[1].value.as_str().into(),
        vec![1],
    )
    .unwrap();
    c.close().unwrap();
    let recovered = Coherence::open_durable(t.db()).unwrap();
    assert!(
        recovered
            .historical_artifact(&bundle[1].value.as_str().into())
            .unwrap()
            .record
            .is_some()
    );
}

#[test]
fn untouched_section_corruption_is_detected_before_lifecycle_publication() {
    let t = Temp::new();
    let c = core(&t);
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute(
            "UPDATE foundation_sections SET payload=x'ff' WHERE name='records'",
            [],
        )
        .unwrap();
    assert_eq!(
        c.new_identities(&[IdentityKind::Attempt, IdentityKind::Artifact]),
        Err(Error::AuthorityFaulted)
    );
    rejected(&c);
}
