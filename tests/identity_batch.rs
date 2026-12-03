use co2_core::*;
#[test]
fn typed_batch_preserves_order_kind_counters_and_individual_apis() {
    let c = Coherence::with_lifecycle(LifecycleConfig::bounded());
    let kinds = [
        IdentityKind::Attempt,
        IdentityKind::Artifact,
        IdentityKind::Execution,
        IdentityKind::Attempt,
    ];
    let ids = c.new_identities(&kinds).unwrap();
    assert_eq!(ids.iter().map(|i| i.kind).collect::<Vec<_>>(), kinds);
    assert!(ids[0].value.ends_with(":1") && ids[3].value.ends_with(":2"));
    assert!(
        c.new_identity(IdentityKind::Artifact)
            .unwrap()
            .ends_with(":2")
    );
    for id in &ids {
        c.discard_identity(id.kind, &id.value).unwrap();
    }
    assert!(
        c.begin(ids[0].value.as_str().into(), "c".into(), &[], &[])
            .is_err()
    );
    assert!(c.new_identities(&[]).unwrap().is_empty());
    c.close().unwrap();
    assert_eq!(c.new_identities(&[]), Err(Error::AuthorityClosed));
}
#[test]
fn capacity_failure_is_atomic_with_diagnostics_and_retry() {
    let c = Coherence::with_lifecycle(LifecycleConfig {
        max_outstanding_identities: Some(2),
        ..Default::default()
    });
    assert!(matches!(
        c.new_identities(&[
            IdentityKind::Attempt,
            IdentityKind::Artifact,
            IdentityKind::Execution
        ]),
        Err(Error::CapacityExceeded(_))
    ));
    let stats = c.lifecycle_statistics().unwrap();
    assert_eq!(
        (
            stats.issued_identities,
            stats.outstanding_identities,
            stats.capacity_rejections
        ),
        (0, 0, 1)
    );
    let ids = c
        .new_identities(&[IdentityKind::Attempt, IdentityKind::Artifact])
        .unwrap();
    assert!(ids.iter().all(|id| id.value.ends_with(":1")));
}
