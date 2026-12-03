use super::{codec, model::*, prepared::PreparedMutation, sqlite::SqliteFoundation};
use crate::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(1);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "co2-native-foundation-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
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
fn context() -> IdentityContext {
    IdentityContext {
        namespace: [9; 16],
        boot: 1,
        revision: 0,
        captured_memory_scope: 0,
    }
}
pub(super) fn capture(c: &Coherence) -> DomainImage {
    DomainImage::capture(&c.lock().unwrap(), context()).unwrap()
}
fn ordinary() -> Coherence {
    let c = Coherence::new();
    c.register_resource("r".into(), "1".into()).unwrap();
    c
}
fn publish(
    c: &Coherence,
    attempt: &str,
    comp: &str,
    artifact: &str,
    deps: &[ArtifactId],
    kind: ExecutionKind,
) {
    c.begin_with_execution(attempt.into(), comp.into(), &["r".into()], deps, kind)
        .unwrap();
    c.complete(
        &attempt.into(),
        artifact.into(),
        vec![0, 255, 128, 10, 0, 1],
    )
    .unwrap();
}
fn roundtrip(i: &DomainImage) {
    let data = codec::encode(i).unwrap();
    let decoded: DomainImage = codec::decode(&data).unwrap();
    decoded.validate().unwrap();
    assert_eq!(&decoded, i);
    let t = Temp::new();
    let file = SqliteFoundation::create(&t.db(), i).unwrap();
    assert_eq!(file.read().unwrap(), *i);
    drop(file);
    assert_eq!(SqliteFoundation::open(&t.db()).unwrap().read().unwrap(), *i);
}
#[test]
fn native_delete_extra_and_complete_empty_roundtrip() {
    let c = Coherence::new();
    let t = Temp::new();
    let s = SqliteFoundation::create(&t.db(), &capture(&c)).unwrap();
    let mode: String = s
        .raw()
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    let sync: i64 = s
        .raw()
        .pragma_query_value(None, "synchronous", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
    assert_eq!(sync, 3);
    assert_eq!(rusqlite::version(), "3.54.1");
    roundtrip(&capture(&c));
}
#[test]
fn binary_multioutput_strategies_and_all_assurances_roundtrip() {
    let c = ordinary();
    publish(
        &c,
        "inv",
        "inv",
        "inv-art",
        &[],
        ExecutionKind::Deterministic,
    );
    for (a, observed, source, declared) in [
        ("dev", false, Some(DeclarationSource::Developer), true),
        ("llm", false, Some(DeclarationSource::Llm), false),
        ("missing", false, None, false),
        ("omission", true, Some(DeclarationSource::Developer), false),
    ] {
        c.begin_with_strategy_and_execution(
            a.into(),
            a.into(),
            &["r".into()],
            &[],
            DependencyStrategy::ExplicitStructured,
            ExecutionKind::ProbabilisticReasoning,
        )
        .unwrap();
        if observed {
            c.context(&a.into()).unwrap().resource(&"r".into()).unwrap();
        }
        let declaration = source.map(|source| Declaration {
            source,
            dependencies: if declared {
                vec![DependencyRef::Resource("r".into())]
            } else {
                vec![]
            },
        });
        c.complete_outputs(
            &a.into(),
            vec![
                OutputSubmission {
                    output: "a".into(),
                    artifact: format!("{a}/a").into(),
                    value: vec![0, 255, 0],
                    declaration: declaration.clone(),
                },
                OutputSubmission {
                    output: "b".into(),
                    artifact: format!("{a}/b").into(),
                    value: vec![128, 0],
                    declaration,
                },
            ],
        )
        .unwrap();
    }
    c.begin_with_strategy_and_execution(
        "runtime".into(),
        "runtime".into(),
        &["r".into()],
        &[],
        DependencyStrategy::RuntimeEnforced,
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.context(&"runtime".into())
        .unwrap()
        .resource(&"r".into())
        .unwrap();
    c.complete(&"runtime".into(), "runtime-art".into(), vec![0])
        .unwrap();
    roundtrip(&capture(&c));
    assert_eq!(capture(&c).slots.len(), 10);
}
#[test]
fn every_execution_classification_and_pending_terminal_state_roundtrip() {
    let c = ordinary();
    for (n, kind) in [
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
        publish(
            &c,
            &format!("a{n}"),
            &format!("c{n}"),
            &format!("out{n}"),
            &[],
            kind,
        );
    }
    c.begin("pending".into(), "pending".into(), &["r".into()], &[])
        .unwrap();
    c.context(&"pending".into())
        .unwrap()
        .resource(&"r".into())
        .unwrap();
    c.begin("abandoned".into(), "a".into(), &[], &[]).unwrap();
    c.abandon(&"abandoned".into()).unwrap();
    roundtrip(&capture(&c));
}
#[test]
fn lifecycle_reservations_legacy_floors_and_configuration_roundtrip() {
    let mut config = LifecycleConfig::bounded();
    config.max_legacy_identities = Some(7);
    config.managed_identities = false;
    config.retention = Some(RetentionPolicy {
        historical_artifacts: 2,
        terminal_attempts: 1,
    });
    let c = Coherence::with_lifecycle(config);
    c.register_resource("r".into(), "1".into()).unwrap();
    publish(&c, "legacy", "x", "one", &[], ExecutionKind::Deterministic);
    publish(&c, "legacy2", "x", "two", &[], ExecutionKind::Deterministic);
    c.collect().unwrap();
    for kind in [
        IdentityKind::Attempt,
        IdentityKind::Artifact,
        IdentityKind::Execution,
    ] {
        c.new_identity(kind).unwrap();
    }
    let i = capture(&c);
    assert_eq!(i.lifecycle.outstanding.len(), 3);
    assert_eq!(i.lifecycle.legacy.len(), 4);
    roundtrip(&i);
}
#[cfg(feature = "provider-admission")]
fn provider_state() -> Coherence {
    use crate::__provider_admission::{ExecutionRequest, InputSnapshot};
    let c = Coherence::with_lifecycle(LifecycleConfig {
        retention: Some(RetentionPolicy::default()),
        ..Default::default()
    });
    c.register_resource("r".into(), "1".into()).unwrap();
    let e = c
        .enroll_local(
            "provider".into(),
            "config".into(),
            BTreeMap::from([("profile".into(), "1".into())]),
        )
        .unwrap();
    for (name, terminal) in [
        ("complete", 1),
        ("failed", 2),
        ("verified", 3),
        ("prepared", 0),
        ("running", 4),
    ] {
        let request = ExecutionRequest {
            attempt: name.into(),
            computation: format!("guest/{name}").into(),
            execution: format!("execution/{name}"),
            artifact: format!("artifact/{name}").into(),
            profile: "profile".into(),
            workload_binding: vec![0, 255, 0, 3],
            resources: vec![InputSnapshot {
                resource: "r".into(),
                version: "1".into(),
                value: b"unpublished-grant-contents\0\x01\x02\xff-only-in-native-run".to_vec(),
            }],
            artifacts: vec![],
        };
        let k = c.prepare_local(&e, request).unwrap();
        if terminal != 0 {
            c.start_local(&k).unwrap();
            c.read_local(&k, 0, "initialize").unwrap();
        }
        if terminal == 1 || terminal == 3 {
            c.seal_local(&k, vec![0, 255, 3]).unwrap();
        }
        if terminal == 1 {
            c.admit_local(&k).unwrap();
        }
        if terminal == 2 {
            c.fail_local(&k).unwrap();
        }
    }
    c.revoke_local("provider").unwrap();
    c
}
#[cfg(feature = "provider-admission")]
#[test]
fn scoped_history_revocation_and_unfinished_journal_without_live_handles() {
    let c = provider_state();
    let i = capture(&c);
    assert!(!i.providers["provider"].active);
    assert_eq!(i.executions.len(), 5);
    assert!(
        i.records
            .values()
            .any(|r| r.provenance.assurance == DependencyAssurance::ScopedRuntimeEnforced)
    );
    roundtrip(&i);
    let wire = codec::encode(&i).unwrap();
    let grant = b"unpublished-grant-contents\0\x01\x02\xff-only-in-native-run";
    assert!(!wire.windows(grant.len()).any(|w| w == grant));
    let mut invalid = i.clone();
    invalid
        .executions
        .get_mut("execution/complete")
        .unwrap()
        .artifact = "substitution".into();
    assert!(invalid.validate().is_err());
    let mut invalid = i;
    invalid
        .executions
        .get_mut("execution/complete")
        .unwrap()
        .phase = ExecutionPhase::Running;
    assert!(invalid.validate().is_err());
}
#[test]
fn full_u64_and_utf8_null_identity_roundtrip() {
    let c = ordinary();
    publish(&c, "a", "c", "artifact", &[], ExecutionKind::Deterministic);
    let mut i = capture(&c);
    i.identity.boot = u64::MAX;
    i.identity.revision = u64::MAX;
    i.lifecycle.issued = [u64::MAX; 3];
    i.lifecycle.clock = u64::MAX;
    i.next_workload = u64::MAX;
    i.resources
        .get_mut(&ResourceId::from("r"))
        .unwrap()
        .generation = u64::MAX;
    i.computations
        .get_mut(&ComputationId::from("c"))
        .unwrap()
        .generation = u64::MAX;
    let slot = (ComputationId::from("c"), OutputId::default());
    i.slots.get_mut(&slot).unwrap().generation = u64::MAX;
    i.lifecycle
        .record_generations
        .insert("artifact".into(), u64::MAX);
    let r = i.records.get_mut(&ArtifactId::from("artifact")).unwrap();
    let r = std::sync::Arc::make_mut(r);
    if let Dependency::Resource(o) = &mut r.invocation.dependencies[0] {
        o.generation = u64::MAX;
    }
    if let Dependency::Resource(o) = &mut r.provenance.effective[0] {
        o.generation = u64::MAX;
    }
    i.validate().unwrap();
    roundtrip(&i);
    let c = Coherence::new();
    c.register_resource("\0source/日本語".into(), "v\0✓".into())
        .unwrap();
    roundtrip(&capture(&c));
}
#[test]
fn enum_tags_trailing_data_truncation_and_duplicate_keys_rejected() {
    assert!(codec::decode::<ExecutionKind>(&[255]).is_err());
    assert!(codec::decode::<DependencyStrategy>(&[255]).is_err());
    assert!(codec::decode::<DependencyAssurance>(&[255]).is_err());
    assert!(codec::decode::<AttemptImage>(&[255]).is_err());
    assert!(codec::decode::<bool>(&[2]).is_err());
    let mut data = codec::encode(&capture(&ordinary())).unwrap();
    data.push(0);
    assert!(codec::decode::<DomainImage>(&data).is_err());
    data.truncate(20);
    assert!(codec::decode::<DomainImage>(&data).is_err());
    let mut dup = 2u64.to_be_bytes().to_vec();
    for _ in 0..2 {
        dup.extend(codec::encode(&"x".to_owned()).unwrap());
        dup.extend(codec::encode(&1u64).unwrap());
    }
    assert!(codec::decode::<BTreeMap<String, u64>>(&dup).is_err());
    assert!(codec::decode::<Vec<u8>>(&u64::MAX.to_be_bytes()).is_err());
}
#[test]
fn schema_codec_corruption_rejected_without_reset() {
    for sql in [
        "PRAGMA user_version=99",
        "UPDATE foundation_meta SET record_codec=99",
        "UPDATE foundation_meta SET identity_codec=1",
        "UPDATE foundation_sections SET payload=x'ff' WHERE name='records'",
        "DELETE FROM foundation_sections WHERE name='attempts'",
        "CREATE TABLE unrecognized(x)",
    ] {
        let t = Temp::new();
        let s = SqliteFoundation::create(&t.db(), &capture(&ordinary())).unwrap();
        s.raw().execute_batch(sql).unwrap();
        drop(s);
        let before = std::fs::read(t.db()).unwrap();
        assert!(SqliteFoundation::open(&t.db()).is_err(), "{sql}");
        assert_eq!(std::fs::read(t.db()).unwrap(), before);
    }
    let t = Temp::new();
    std::fs::write(t.db(), b"not a SQLite image").unwrap();
    assert!(SqliteFoundation::open(&t.db()).is_err());
    assert!(SqliteFoundation::create(&t.db(), &capture(&ordinary())).is_err());
}
#[test]
fn referential_structural_and_fallback_omission_corruption_rejected() {
    let c = ordinary();
    publish(&c, "a", "c", "out", &[], ExecutionKind::Deterministic);
    let base = capture(&c);
    let mut i = base.clone();
    std::sync::Arc::make_mut(i.records.get_mut(&ArtifactId::from("out")).unwrap())
        .provenance
        .effective
        .clear();
    assert!(i.validate().is_err());
    let mut i = base.clone();
    i.resources.clear();
    assert!(i.validate().is_err());
    let mut i = base.clone();
    i.lifecycle.record_generations.clear();
    assert!(i.validate().is_err());
    let mut i = base.clone();
    std::sync::Arc::make_mut(i.records.get_mut(&ArtifactId::from("out")).unwrap())
        .artifact
        .attempt = "different".into();
    assert!(i.validate().is_err());
    let mut i = base.clone();
    i.attempts.insert("a".into(), AttemptImage::Abandoned);
    assert!(i.validate().is_err());
    let mut i = base;
    i.lifecycle.outstanding.insert((IdentityKind::Attempt, 10));
    assert!(i.validate().is_err());
}
#[test]
fn transaction_failure_preserves_old_complete_image() {
    let c = ordinary();
    let old = capture(&c);
    let t = Temp::new();
    let mut s = SqliteFoundation::create(&t.db(), &old).unwrap();
    publish(&c, "a", "c", "artifact", &[], ExecutionKind::Deterministic);
    let mut new = capture(&c);
    new.identity.revision = 1;
    s.raw().execute_batch("CREATE TEMP TRIGGER inject BEFORE INSERT ON foundation_sections WHEN NEW.name='records' BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(s.replace(0, &new).is_err());
    assert_eq!(s.read().unwrap(), old);
}
#[test]
fn checkpoint_cas_and_immutable_history_floors() {
    let c = ordinary();
    publish(&c, "a", "c", "out", &[], ExecutionKind::Deterministic);
    let old = capture(&c);
    let t = Temp::new();
    let mut s = SqliteFoundation::create(&t.db(), &old).unwrap();
    let mut new = old.clone();
    new.identity.revision = 1;
    std::sync::Arc::make_mut(new.records.get_mut(&ArtifactId::from("out")).unwrap())
        .artifact
        .value
        .push(3);
    assert!(s.replace(0, &new).is_err());
    new = old.clone();
    new.identity.revision = 1;
    s.replace(0, &new).unwrap();
    assert!(s.replace(0, &new).is_err());
    assert_eq!(s.read().unwrap(), new);
}
#[test]
fn persistent_identity_codec_is_disjoint_and_exact() {
    let c = context();
    for kind in [
        IdentityKind::Attempt,
        IdentityKind::Artifact,
        IdentityKind::Execution,
    ] {
        let id = c.persistent_id(kind, u64::MAX).unwrap();
        assert_eq!(c.parse_id(kind, &id).unwrap(), u64::MAX);
        assert!(!id.starts_with("\0co2-id:"));
        let mut other = c.clone();
        other.namespace = [8; 16];
        assert!(other.parse_id(kind, &id).is_err());
    }
    assert!(c.persistent_id(IdentityKind::Attempt, 0).is_err());
    assert!(
        c.parse_id(IdentityKind::Attempt, "\0co2-id:1:attempt:1")
            .is_err()
    );
}
#[test]
fn preparation_discard_and_materialisation_reuse_existing_rules() {
    let c = ordinary();
    let old = c.plan().unwrap();
    let p = PreparedMutation::prepare(&c, context(), |candidate| {
        publish(
            candidate,
            "a",
            "c",
            "out",
            &[],
            ExecutionKind::Deterministic,
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(p.image().records.len(), 1);
    drop(p);
    assert_eq!(c.plan().unwrap(), old);
    let p = PreparedMutation::prepare(&c, context(), |candidate| {
        candidate.register_resource("r".into(), "2".into())
    })
    .unwrap();
    assert_eq!(p.image().resources[&ResourceId::from("r")].generation, 2);
    assert_eq!(p.materialize().unwrap(), VersionChange::Changed);
}
#[test]
fn prepared_error_preserves_legal_failure_side_effects() {
    let config = LifecycleConfig {
        max_resources: Some(1),
        ..Default::default()
    };
    let c = Coherence::with_lifecycle(config);
    c.register_resource("r".into(), "1".into()).unwrap();
    let p = PreparedMutation::prepare(&c, context(), |candidate| {
        candidate.register_resource("other".into(), "1".into())
    })
    .unwrap();
    assert_eq!(p.image().lifecycle.capacity_rejections, 1);
    assert!(p.materialize().is_err());
    assert_eq!(c.lifecycle_statistics().unwrap().capacity_rejections, 1);
}
#[cfg(feature = "provider-admission")]
#[test]
fn prepared_scoped_collection_uses_same_core_rules() {
    let c = provider_state();
    let p = PreparedMutation::prepare(&c, context(), |candidate| candidate.collect()).unwrap();
    assert!(p.image().executions.len() < 5);
    p.materialize().unwrap();
    roundtrip(&capture(&c));
}

#[cfg(feature = "provider-admission")]
fn call<T>(
    c: &Coherence,
    prepared: bool,
    operation: impl FnOnce(&Coherence) -> std::result::Result<T, Error>,
) -> std::result::Result<T, Error> {
    if prepared {
        PreparedMutation::prepare(c, context(), operation)
            .unwrap()
            .materialize()
    } else {
        operation(c)
    }
}
#[cfg(feature = "provider-admission")]
pub(super) fn mutation_script(c: &Coherence, p: bool) {
    use crate::__provider_admission::{ExecutionRequest, InputSnapshot};
    call(c, p, |c| c.register_resource("r".into(), "1".into())).unwrap();
    let issued = call(c, p, |c| c.new_identity(IdentityKind::Artifact)).unwrap();
    call(c, p, |c| {
        c.discard_identity(IdentityKind::Artifact, &issued)
    })
    .unwrap();
    call(c, p, |c| {
        c.begin_with_execution(
            "late".into(),
            "late".into(),
            &["r".into()],
            &[],
            ExecutionKind::Deterministic,
        )
    })
    .unwrap();
    call(c, p, |c| c.register_resource("r".into(), "2".into())).unwrap();
    assert!(
        call(c, p, |c| c.complete(
            &"late".into(),
            "rejected".into(),
            vec![0]
        ))
        .is_err()
    );
    call(c, p, |c| c.abandon(&"late".into())).unwrap();
    call(c, p, |c| {
        c.begin_with_strategy_and_execution(
            "a".into(),
            "c".into(),
            &["r".into()],
            &[],
            DependencyStrategy::ExplicitStructured,
            ExecutionKind::Deterministic,
        )
    })
    .unwrap();
    call(c, p, |c| c.context(&"a".into())?.resource(&"r".into())).unwrap();
    call(c, p, |c| {
        c.complete_outputs(
            &"a".into(),
            vec![
                OutputSubmission {
                    output: "one".into(),
                    artifact: "one".into(),
                    value: vec![0, 255],
                    declaration: Some(Declaration {
                        source: DeclarationSource::Developer,
                        dependencies: vec![DependencyRef::Resource("r".into())],
                    }),
                },
                OutputSubmission {
                    output: "two".into(),
                    artifact: "two".into(),
                    value: vec![0, 255],
                    declaration: None,
                },
            ],
        )
    })
    .unwrap();
    call(c, p, |c| {
        c.begin_with_execution(
            "read".into(),
            "reader".into(),
            &[],
            &["one".into()],
            ExecutionKind::Deterministic,
        )
    })
    .unwrap();
    call(c, p, |c| c.context(&"read".into())?.artifact(&"one".into())).unwrap();
    call(c, p, |c| {
        c.complete(&"read".into(), "read-art".into(), vec![5])
    })
    .unwrap();
    let e = call(c, p, |c| {
        c.enroll_local(
            "p".into(),
            "1".into(),
            BTreeMap::from([("profile".into(), "1".into())]),
        )
    })
    .unwrap();
    call(c, p, |c| {
        c.configure_local_workload(&e, &"guest".into(), "configuration".into())
    })
    .unwrap();
    call(c, p, |c| {
        c.configure_workload_binding(&e, &"guest".into(), vec![0, 1, 2])
    })
    .unwrap();
    let request = |name: &str| ExecutionRequest {
        attempt: name.into(),
        computation: "guest".into(),
        execution: format!("exec/{name}"),
        artifact: format!("art/{name}").into(),
        profile: "profile".into(),
        workload_binding: vec![0, 1, 2],
        resources: vec![InputSnapshot {
            resource: "r".into(),
            version: "2".into(),
            value: vec![0, 255],
        }],
        artifacts: vec![],
    };
    let k = call(c, p, |c| c.prepare_local(&e, request("fail"))).unwrap();
    call(c, p, |c| c.start_local(&k)).unwrap();
    call(c, p, |c| c.read_local(&k, 0, "read")).unwrap();
    call(c, p, |c| c.seal_local(&k, vec![7])).unwrap();
    call(c, p, |c| c.revoke_local("p")).unwrap();
    assert!(call(c, p, |c| c.admit_local(&k)).is_err());
    let e = call(c, p, |c| {
        c.enroll_local(
            "p".into(),
            "2".into(),
            BTreeMap::from([("profile".into(), "2".into())]),
        )
    })
    .unwrap();
    let k = call(c, p, |c| c.prepare_local(&e, request("success"))).unwrap();
    call(c, p, |c| c.start_local(&k)).unwrap();
    call(c, p, |c| c.read_local(&k, 0, "read")).unwrap();
    call(c, p, |c| c.seal_local(&k, vec![7])).unwrap();
    call(c, p, |c| c.admit_local(&k)).unwrap();
    let k = call(c, p, |c| c.prepare_local(&e, request("execution-failure"))).unwrap();
    call(c, p, |c| c.start_local(&k)).unwrap();
    call(c, p, |c| c.fail_local(&k)).unwrap();
    call(c, p, |c| c.collect()).unwrap();
}
#[cfg(feature = "provider-admission")]
#[test]
fn every_authoritative_mutation_prepared_matches_direct_in_memory_path() {
    let config = LifecycleConfig {
        retention: Some(RetentionPolicy::default()),
        ..Default::default()
    };
    let direct = Coherence::with_lifecycle(config.clone());
    let prepared = Coherence::with_lifecycle(config);
    mutation_script(&direct, false);
    mutation_script(&prepared, true);
    assert_eq!(direct.plan().unwrap(), prepared.plan().unwrap());
    let a = capture(&direct);
    let mut b = capture(&prepared);
    b.identity.captured_memory_scope = a.identity.captured_memory_scope;
    assert_eq!(a, b);
    roundtrip(&a);
}
#[test]
fn valid_binary_payload_bit_flip_and_cross_section_splice_are_detected() {
    use sha2::{Digest, Sha256};
    let c = ordinary();
    publish(&c, "a", "c", "out", &[], ExecutionKind::Deterministic);
    let i = capture(&c);
    let t = Temp::new();
    let s = SqliteFoundation::create(&t.db(), &i).unwrap();
    let mut bytes = codec::encode(&i.records).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    s.raw()
        .execute(
            "UPDATE foundation_sections SET payload=? WHERE name='records'",
            [&bytes],
        )
        .unwrap();
    assert!(s.read().is_err());
    // A valid section copied from another image has its own correct digest,
    // but must still fail the canonical whole-image binding.
    s.raw()
        .execute(
            "UPDATE foundation_sections SET payload=? WHERE name='records'",
            [codec::encode(&i.records).unwrap()],
        )
        .unwrap();
    c.register_resource("unrelated".into(), "1".into()).unwrap();
    let replacement = codec::encode(&capture(&c).resources).unwrap();
    let digest = Sha256::digest(&replacement);
    s.raw()
        .execute(
            "UPDATE foundation_sections SET payload=?,digest=? WHERE name='resources'",
            rusqlite::params![replacement, digest.as_slice()],
        )
        .unwrap();
    assert!(matches!(
        s.read(),
        Err(super::FoundationError::Invalid("image checksum"))
    ));
}

#[test]
fn spent_reservation_cannot_be_resurrected_by_later_checkpoint() {
    let c = ordinary();
    let id = c.new_identity(IdentityKind::Attempt).unwrap();
    c.discard_identity(IdentityKind::Attempt, &id).unwrap();
    let old = capture(&c);
    let t = Temp::new();
    let mut file = SqliteFoundation::create(&t.db(), &old).unwrap();
    let mut next = old.clone();
    next.identity.revision = 1;
    next.lifecycle
        .outstanding
        .insert((IdentityKind::Attempt, 1));
    assert!(next.validate().is_ok());
    assert!(file.replace(0, &next).is_err());
    assert_eq!(file.read().unwrap(), old);
}
#[test]
fn accepted_id_cannot_be_returned_to_outstanding_or_removed_from_legacy_fence() {
    let c = ordinary();
    let a = c.new_identity(IdentityKind::Attempt).unwrap();
    c.begin(a.clone().into(), "c".into(), &[], &[]).unwrap();
    let mut i = capture(&c);
    i.lifecycle.outstanding.insert((IdentityKind::Attempt, 1));
    assert!(i.validate().is_err());
    let c = ordinary();
    publish(&c, "legacy", "c", "out", &[], ExecutionKind::Deterministic);
    let mut i = capture(&c);
    i.lifecycle
        .legacy
        .remove(&(IdentityKind::Artifact, "out".into()));
    assert!(i.validate().is_err());
}
#[test]
fn reading_unknown_journal_mode_does_not_switch_or_reinitialise() {
    let t = Temp::new();
    let file = SqliteFoundation::create(&t.db(), &capture(&ordinary())).unwrap();
    drop(file);
    let raw = rusqlite::Connection::open(t.db()).unwrap();
    let _: String = raw
        .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
        .unwrap();
    drop(raw);
    assert!(SqliteFoundation::open(&t.db()).is_err());
    let raw = rusqlite::Connection::open(t.db()).unwrap();
    let mode: String = raw
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}
