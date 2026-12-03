use co2_core::*;
use std::sync::{Arc, Barrier};
use std::thread;
fn config() -> LifecycleConfig {
    LifecycleConfig {
        retention: Some(RetentionPolicy::default()),
        ..Default::default()
    }
}
fn core() -> Coherence {
    let c = Coherence::with_lifecycle(config());
    c.register_resource("r".into(), "A".into()).unwrap();
    c
}
fn begin(c: &Coherence, comp: &str, artifacts: &[ArtifactId]) -> (AttemptId, ArtifactId) {
    let a: AttemptId = c.new_identity(IdentityKind::Attempt).unwrap().into();
    let b = c.new_identity(IdentityKind::Artifact).unwrap().into();
    c.begin_with_execution(
        a.clone(),
        comp.into(),
        &["r".into()],
        artifacts,
        ExecutionKind::Deterministic,
    )
    .unwrap();
    (a, b)
}
fn result(c: &Coherence, comp: &str, deps: &[ArtifactId]) -> ArtifactId {
    let (a, b) = begin(c, comp, deps);
    c.complete(&a, b.clone(), b"equal".to_vec()).unwrap();
    b
}
#[test]
fn abandoned_attempt_and_late_context_cannot_publish_after_collection() {
    let c = core();
    let (a, b) = begin(&c, "x", &[]);
    let ctx = c.context(&a).unwrap();
    c.abandon(&a).unwrap();
    assert_eq!(
        c.complete(&a, b.clone(), vec![]),
        Err(Error::AbandonedAttempt)
    );
    c.collect().unwrap();
    assert!(ctx.resource(&"r".into()).is_err());
    assert!(c.complete(&a, b, vec![]).is_err());
    assert!(matches!(
        c.begin(a, "x".into(), &[], &[]),
        Err(Error::DuplicateAttempt(_))
    ));
}
#[test]
fn legacy_fences_survive_record_and_attempt_reclamation() {
    let c = core();
    c.begin("a".into(), "x".into(), &[], &[]).unwrap();
    c.complete(&"a".into(), "old".into(), vec![]).unwrap();
    c.begin("b".into(), "x".into(), &[], &[]).unwrap();
    c.complete(&"b".into(), "new".into(), vec![]).unwrap();
    c.collect().unwrap();
    assert!(matches!(
        c.record(&"old".into()),
        Err(Error::UnknownArtifact(_))
    ));
    assert!(matches!(
        c.begin("a".into(), "x".into(), &[], &[]),
        Err(Error::DuplicateAttempt(_))
    ));
    c.begin("c".into(), "x".into(), &[], &[]).unwrap();
    assert!(matches!(
        c.complete(&"c".into(), "old".into(), vec![]),
        Err(Error::DuplicateArtifact(_))
    ));
    assert_eq!(
        c.lifecycle_statistics().unwrap().legacy_replay_identities,
        5
    );
}
#[test]
fn current_and_transitive_history_survive_then_dynamic_replacement_releases_them() {
    let c = core();
    let a = result(&c, "a", &[]);
    let b = result(&c, "b", std::slice::from_ref(&a));
    let _d = result(&c, "d", std::slice::from_ref(&b));
    let _new_a = result(&c, "a", &[]);
    let before = c.plan().unwrap();
    c.collect().unwrap();
    assert_eq!(before, c.plan().unwrap());
    assert!(c.record(&a).is_ok());
    let _new_b = result(&c, "b", &[]);
    c.collect().unwrap();
    assert!(c.record(&b).is_ok());
    assert!(c.record(&a).is_ok()); // d retains full b->a history
    let _new_d = result(&c, "d", &[]);
    c.collect().unwrap();
    assert!(c.record(&a).is_err());
    assert!(c.record(&b).is_err());
}
#[test]
fn active_snapshot_preserves_superseded_inputs_even_with_empty_effective_declaration() {
    let c = core();
    let old = result(&c, "source", &[]);
    let (a, b) = begin(&c, "pending", std::slice::from_ref(&old));
    let _new = result(&c, "source", &[]);
    c.collect().unwrap();
    assert!(c.record(&old).is_ok());
    assert_eq!(c.complete(&a, b, vec![]), Err(Error::StaleDependency));
    c.abandon(&a).unwrap();
    c.collect().unwrap();
    assert!(c.record(&old).is_err());
}
#[test]
fn full_historical_snapshot_is_preserved_when_effective_set_is_empty() {
    let c = core();
    let old = result(&c, "source", &[]);
    c.begin_with_strategy_and_execution(
        "structured".into(),
        "consumer".into(),
        &[],
        std::slice::from_ref(&old),
        DependencyStrategy::ExplicitStructured,
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete_outputs(
        &"structured".into(),
        vec![OutputSubmission {
            output: OutputId::default(),
            artifact: "consumer".into(),
            value: vec![],
            declaration: Some(Declaration {
                source: DeclarationSource::Developer,
                dependencies: vec![],
            }),
        }],
    )
    .unwrap();
    result(&c, "source", &[]);
    c.collect().unwrap();
    assert!(c.record(&old).is_ok());
    assert_eq!(
        c.plan()
            .unwrap()
            .steps
            .iter()
            .find(|s| s.computation == "consumer".into())
            .unwrap()
            .action,
        PlanAction::Reuse
    );
}
#[test]
fn equal_bytes_and_resource_aba_remain_stale_across_engine_rebuild() {
    let c = core();
    let old = result(&c, "up", &[]);
    result(&c, "down", &[old]);
    result(&c, "up", &[]);
    let expected = c.plan().unwrap();
    c.collect().unwrap();
    assert_eq!(expected, c.plan().unwrap());
    let (a, b) = begin(&c, "late", &[]);
    c.register_resource("r".into(), "B".into()).unwrap();
    c.collect().unwrap();
    c.register_resource("r".into(), "A".into()).unwrap();
    assert_eq!(c.complete(&a, b, vec![]), Err(Error::StaleDependency));
}
#[test]
fn managed_identity_space_stays_compact_for_repeated_supersession() {
    let c = Coherence::with_lifecycle(LifecycleConfig::bounded());
    c.register_resource("r".into(), "A".into()).unwrap();
    let mut first = None;
    for i in 0..2000 {
        let (a, b) = begin(&c, "same", &[]);
        if i == 0 {
            first = Some(a.clone());
        }
        c.complete(&a, b, vec![7; 64]).unwrap();
        if i % 32 == 0 {
            c.collect().unwrap();
        }
    }
    let s = c.collect().unwrap();
    assert_eq!(s.current_artifacts, 1);
    assert_eq!(s.historical_artifacts, 0);
    assert_eq!(s.legacy_replay_identities, 0);
    assert_eq!(s.outstanding_identities, 0);
    assert_eq!(s.completed_attempts, 0);
    assert_eq!(s.reclaimed_artifacts, 1999);
    assert_eq!(s.engine.node_inputs, 1);
    assert!(s.engine.measured_struct_slots <= 2);
    assert!(matches!(
        c.begin(first.unwrap(), "same".into(), &[], &[]),
        Err(Error::DuplicateAttempt(_))
    ));
}
#[test]
fn capacity_failure_is_explicit_and_can_be_retried_after_explicit_cleanup() {
    let mut cfg = config();
    cfg.max_records = Some(2);
    let c = Coherence::with_lifecycle(cfg);
    c.register_resource("r".into(), "A".into()).unwrap();
    result(&c, "x", &[]);
    let current = result(&c, "x", &[]);
    let (a, b) = begin(&c, "x", &[]);
    assert_eq!(
        c.complete(&a, b.clone(), vec![]),
        Err(Error::CapacityExceeded("records".into()))
    );
    assert_eq!(c.plan().unwrap().steps[0].artifact, current);
    c.collect().unwrap();
    c.complete(&a, b, vec![]).unwrap();
    assert_eq!(c.lifecycle_statistics().unwrap().capacity_rejections, 1);
}
#[test]
fn pinned_current_history_exhausts_capacity_instead_of_discarding_dependencies() {
    let mut cfg = config();
    cfg.max_records = Some(3);
    let c = Coherence::with_lifecycle(cfg);
    c.register_resource("r".into(), "A".into()).unwrap();
    let a = result(&c, "a", &[]);
    result(&c, "b", std::slice::from_ref(&a));
    result(&c, "a", &[]);
    c.collect().unwrap();
    let (p, o) = begin(&c, "c", &[]);
    assert!(matches!(
        c.complete(&p, o, vec![]),
        Err(Error::CapacityExceeded(_))
    ));
    assert!(c.record(&a).is_ok());
}
#[test]
fn legacy_replay_ledger_is_capped_not_an_unbounded_tombstone_claim() {
    let mut cfg = config();
    cfg.max_legacy_identities = Some(2);
    let c = Coherence::with_lifecycle(cfg);
    for a in ["1", "2"] {
        c.begin(a.into(), "x".into(), &[], &[]).unwrap();
        c.abandon(&a.into()).unwrap();
        c.collect().unwrap();
    }
    assert!(matches!(
        c.begin("3".into(), "x".into(), &[], &[]),
        Err(Error::CapacityExceeded(_))
    ));
    assert_eq!(
        c.lifecycle_statistics().unwrap().legacy_replay_identities,
        2
    );
}
#[test]
fn reservations_are_bounded_and_cannot_be_forged_or_recycled() {
    let mut cfg = LifecycleConfig::bounded();
    cfg.max_outstanding_identities = Some(1);
    let c = Coherence::with_lifecycle(cfg);
    let id = c.new_identity(IdentityKind::Attempt).unwrap();
    assert!(matches!(
        c.new_identity(IdentityKind::Attempt),
        Err(Error::CapacityExceeded(_))
    ));
    let other = Coherence::with_lifecycle(LifecycleConfig::bounded());
    assert_eq!(
        other.begin(id.clone().into(), "c".into(), &[], &[]),
        Err(Error::InvalidIdentity)
    );
    c.discard_identity(IdentityKind::Attempt, &id).unwrap();
    assert!(matches!(
        c.begin(id.into(), "c".into(), &[], &[]),
        Err(Error::DuplicateAttempt(_))
    ));
    assert!(matches!(
        c.begin("arbitrary".into(), "c".into(), &[], &[]),
        Err(Error::InvalidIdentity)
    ));
}
#[test]
fn collection_serializes_with_publication_and_abandonment() {
    for _ in 0..32 {
        let c = Arc::new(core());
        let (a, b) = begin(&c, "c", &[]);
        let gate = Arc::new(Barrier::new(2));
        let (c2, g2) = (c.clone(), gate.clone());
        let a2 = a.clone();
        let b2 = b.clone();
        let t = thread::spawn(move || {
            g2.wait();
            c2.complete(&a2, b2, vec![])
        });
        gate.wait();
        c.collect().unwrap();
        let r = t.join().unwrap();
        assert!(r.is_ok());
        assert!(c.record(&b).is_ok());
        let (a, b) = begin(&c, "c", &[]);
        let gate = Arc::new(Barrier::new(2));
        let (c2, g2) = (c.clone(), gate.clone());
        let a2 = a.clone();
        let b2 = b.clone();
        let t = thread::spawn(move || {
            g2.wait();
            c2.complete(&a2, b2, vec![])
        });
        gate.wait();
        let abandoned = c.abandon(&a);
        let done = t.join().unwrap();
        assert_ne!(abandoned.is_ok(), done.is_ok());
        c.collect().unwrap();
        assert_eq!(c.record(&b).is_ok(), done.is_ok());
    }
}
#[cfg(feature = "provider-admission")]
mod provider {
    use super::*;
    use co2_core::__provider_admission::*;
    use std::collections::BTreeMap;
    fn prepared(c: &Coherence, e: &Enrollment) -> PreparedExecution {
        let attempt = c.new_identity(IdentityKind::Attempt).unwrap().into();
        let execution = c.new_identity(IdentityKind::Execution).unwrap();
        let artifact = c.new_identity(IdentityKind::Artifact).unwrap().into();
        c.prepare_local(
            e,
            ExecutionRequest {
                attempt,
                computation: "guest".into(),
                execution,
                artifact,
                profile: "p".into(),
                workload_binding: b"opaque".to_vec(),
                resources: vec![],
                artifacts: vec![],
            },
        )
        .unwrap()
    }
    fn enrolled(c: &Coherence) -> Enrollment {
        c.enroll_local(
            "provider".into(),
            "1".into(),
            BTreeMap::from([("p".into(), "1".into())]),
        )
        .unwrap()
    }
    #[test]
    fn consumed_evidence_and_grants_are_reclaimed_without_replay_or_revocation_regression() {
        let c = Coherence::with_lifecycle(LifecycleConfig::bounded());
        let e = enrolled(&c);
        let k = prepared(&c, &e);
        c.start_local(&k).unwrap();
        c.seal_local(&k, vec![1]).unwrap();
        let record = c.admit_local(&k).unwrap();
        let s = c.collect().unwrap();
        assert_eq!(s.provider_runs, 0);
        assert_eq!(s.retained_evidence, 1);
        assert_eq!(
            c.admit_local(&k),
            Err(Error::Admission(AdmissionFailure::Replay))
        );
        c.revoke_local("provider").unwrap();
        c.collect().unwrap();
        assert_eq!(
            c.artifact_status(&record.artifact.id).unwrap(),
            ArtifactStatus::Current(ContextValidity::Stale)
        );
        assert_eq!(
            c.local_enrollment("provider"),
            Err(Error::Admission(AdmissionFailure::RevokedProvider))
        );
        assert_old_enrollment_rejected(&c, &e);
    }
    fn assert_old_enrollment_rejected(c: &Coherence, e: &Enrollment) {
        // Revocation remains authoritative after terminal run/attempt reclamation.
        assert!(
            c.prepare_local(
                e,
                ExecutionRequest {
                    attempt: "x".into(),
                    computation: "guest".into(),
                    execution: "x".into(),
                    artifact: "x".into(),
                    profile: "p".into(),
                    workload_binding: vec![1],
                    resources: vec![],
                    artifacts: vec![]
                }
            )
            .is_err()
        );
    }
    #[test]
    fn verified_and_running_abandonment_fence_admission_after_collection() {
        for verified in [false, true] {
            let c = Coherence::with_lifecycle(LifecycleConfig::bounded());
            let e = enrolled(&c);
            let k = prepared(&c, &e);
            c.start_local(&k).unwrap();
            if verified {
                c.seal_local(&k, vec![]).unwrap();
            }
            c.abandon(k.attempt()).unwrap();
            c.collect().unwrap();
            assert!(c.admit_local(&k).is_err());
            assert!(c.seal_local(&k, vec![]).is_err());
            let s = c.lifecycle_statistics().unwrap();
            assert_eq!(s.current_artifacts, 0);
            assert_eq!(s.outstanding_identities, 0);
        }
    }
    #[test]
    fn cleanup_and_atomic_admission_have_one_serial_order() {
        for _ in 0..32 {
            let c = Arc::new(Coherence::with_lifecycle(LifecycleConfig::bounded()));
            let e = enrolled(&c);
            let k = prepared(&c, &e);
            c.start_local(&k).unwrap();
            c.seal_local(&k, vec![]).unwrap();
            let gate = Arc::new(Barrier::new(2));
            let (c2, k2, g2) = (c.clone(), k.clone(), gate.clone());
            let t = thread::spawn(move || {
                g2.wait();
                c2.admit_local(&k2)
            });
            gate.wait();
            c.collect().unwrap();
            assert!(t.join().unwrap().is_ok());
            c.collect().unwrap();
            assert_eq!(
                c.admit_local(&k),
                Err(Error::Admission(AdmissionFailure::Replay))
            );
            assert_eq!(c.lifecycle_statistics().unwrap().current_artifacts, 1);
        }
    }
}

#[test]
fn entry_byte_and_graph_capacity_rejections_do_not_publish_partial_batches() {
    let mut cfg = config();
    cfg.max_value_bytes = Some(1);
    cfg.max_outputs = Some(1);
    cfg.max_computations = Some(1);
    let c = Coherence::with_lifecycle(cfg);
    c.register_resource("r".into(), "A".into()).unwrap();
    let (a, b) = begin(&c, "x", &[]);
    assert!(matches!(
        c.complete(&a, b.clone(), vec![0; 2]),
        Err(Error::CapacityExceeded(_))
    ));
    let outputs = vec![
        OutputSubmission {
            output: "one".into(),
            artifact: b.clone(),
            value: vec![],
            declaration: None,
        },
        OutputSubmission {
            output: "two".into(),
            artifact: "another".into(),
            value: vec![],
            declaration: None,
        },
    ];
    assert!(matches!(
        c.complete_outputs(&a, outputs),
        Err(Error::CapacityExceeded(_))
    ));
    assert!(c.plan().unwrap().steps.is_empty());
    c.complete(&a, b, vec![1]).unwrap();
    assert!(matches!(
        c.begin("new".into(), "y".into(), &[], &[]),
        Err(Error::CapacityExceeded(_))
    ));
}

#[cfg(feature = "provider-admission")]
#[test]
fn combined_provider_identity_budget_is_preflighted_before_creating_an_attempt() {
    use co2_core::__provider_admission::ExecutionRequest;
    use std::collections::BTreeMap;
    let mut cfg = config();
    cfg.max_legacy_identities = Some(1);
    let c = Coherence::with_lifecycle(cfg);
    let e = c
        .enroll_local(
            "p".into(),
            "1".into(),
            BTreeMap::from([("profile".into(), "1".into())]),
        )
        .unwrap();
    assert!(matches!(
        c.prepare_local(
            &e,
            ExecutionRequest {
                attempt: "attempt".into(),
                computation: "c".into(),
                execution: "execution".into(),
                artifact: "output".into(),
                profile: "profile".into(),
                workload_binding: vec![1],
                resources: vec![],
                artifacts: vec![]
            }
        ),
        Err(Error::CapacityExceeded(_))
    ));
    let s = c.lifecycle_statistics().unwrap();
    assert_eq!(s.active_attempts, 0);
    assert_eq!(s.provider_runs, 0);
    assert_eq!(s.legacy_replay_identities, 0);
}
