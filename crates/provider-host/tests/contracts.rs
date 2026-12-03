//! Uses the independently implemented real expression evaluator through public SPI/host APIs.
use co2_bounded_expression_provider::{BoundedExpressionProvider, profile};
use co2_core::{AdmissionFailure, Coherence, Error, PlanAction};
use co2_provider_host::*;
use co2_provider_spi::*;
use std::sync::{Arc, Barrier, Mutex};
fn install(p: Arc<dyn RuntimeEnforcementProviderV1>) -> Result<ReviewedInstallationV1, HostError> {
    ReviewedInstallationV1::install(
        p,
        vec![ProfileReviewV1 {
            profile: profile(),
            validation_reference: "bounded-expression-validation-v1".into(),
        }],
    )
}
fn setup() -> (Arc<Coherence>, ProviderAuthorityV1, EnrolledProviderV1) {
    let c = Arc::new(Coherence::new());
    for id in ["a", "b", "c"] {
        c.register_resource(id.into(), "v1".into()).unwrap();
    }
    let a = ProviderAuthorityV1::new(c.clone());
    let p = a
        .enroll(
            install(Arc::new(BoundedExpressionProvider)).unwrap(),
            "expression".into(),
            "config1".into(),
            vec![profile().id],
        )
        .unwrap();
    (c, a, p)
}
fn request(n: &str) -> PrepareRequestV1 {
    PrepareRequestV1 {
        computation: "sum".into(),
        attempt: n.into(),
        execution: n.into(),
        artifact: n.into(),
        profile: profile().id,
        workload: b"(add (read 0) (mul (const 2) (read 1)))".to_vec(),
        resources: [("a", "000000000000000000000007"), ("b", "4"), ("c", "90")]
            .into_iter()
            .map(|(r, value)| ResourceSnapshotV1 {
                resource: r.into(),
                version: "v1".into(),
                value: value.as_bytes().to_vec(),
            })
            .collect(),
        artifacts: vec![],
    }
}
#[test]
fn real_variable_length_input_output_and_arbitrary_phase() {
    let (c, a, p) = setup();
    let r = p.prepare(request("one")).unwrap();
    let e = p.execute(&r).unwrap();
    assert_eq!(e.output(), b"15");
    let record = a.admit(&r, &e).unwrap();
    assert_eq!(
        record.provenance.evidence.unwrap().accesses[0].phase,
        "evaluate"
    );
    c.register_resource("c".into(), "v2".into()).unwrap();
    assert_eq!(c.plan().unwrap().steps[0].action, PlanAction::Reuse);
    c.register_resource("a".into(), "v2".into()).unwrap();
    assert_eq!(c.plan().unwrap().steps[0].action, PlanAction::Recompute);
}
#[test]
fn no_owner_review_means_no_installation() {
    assert!(ReviewedInstallationV1::install(Arc::new(BoundedExpressionProvider), vec![]).is_err());
}
#[test]
fn review_must_match_exact_profile_not_just_name() {
    let mut changed = profile();
    changed.max_input_bytes += 1;
    assert!(
        ReviewedInstallationV1::install(
            Arc::new(BoundedExpressionProvider),
            vec![ProfileReviewV1 {
                profile: changed,
                validation_reference: "claim".into()
            }]
        )
        .is_err()
    );
}
#[test]
fn revocation_and_unread_inflight_change_reject_without_record() {
    for revoke in [false, true] {
        let (c, a, p) = setup();
        let r = p.prepare(request("one")).unwrap();
        let e = p.execute(&r).unwrap();
        if revoke {
            a.revoke("expression").unwrap();
        } else {
            c.register_resource("c".into(), "v2".into()).unwrap();
        }
        assert!(a.admit(&r, &e).is_err());
        assert!(c.record(&"one".into()).is_err());
    }
}
#[test]
fn concurrent_admission_one_winner() {
    let (c, a, p) = setup();
    let r = Arc::new(p.prepare(request("one")).unwrap());
    let e = Arc::new(p.execute(&r).unwrap());
    let barrier = Arc::new(Barrier::new(2));
    let workers = (0..2)
        .map(|_| {
            let (a, r, e, b) = (a.clone(), r.clone(), e.clone(), barrier.clone());
            std::thread::spawn(move || {
                b.wait();
                a.admit(&r, &e).is_ok()
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(
        workers
            .into_iter()
            .filter(|w| w.thread().name().is_none())
            .map(|w| w.join().unwrap() as usize)
            .sum::<usize>(),
        1
    );
    assert_eq!(c.plan().unwrap().steps.len(), 1);
}
struct Wrapper {
    mode: u8,
    retained: Mutex<Option<Arc<dyn DependencyBrokerV1>>>,
}
impl RuntimeEnforcementProviderV1 for Wrapper {
    fn identity(&self) -> ProviderIdentityV1 {
        let mut id = BoundedExpressionProvider.identity();
        if self.mode == 3 {
            id.spi.major = 99;
        }
        id
    }
    fn profiles(&self) -> Result<Vec<ExecutionProfileV1>, ProviderError> {
        BoundedExpressionProvider.profiles()
    }
    fn validate(&self, p: &ExecutionProfileV1, b: &[u8]) -> Result<(), ProviderError> {
        BoundedExpressionProvider.validate(p, b)
    }
    fn execute(
        &self,
        i: &ExecutionIntentV1,
        b: Arc<dyn DependencyBrokerV1>,
    ) -> Result<ExecutionOutputV1, ProviderError> {
        if self.mode == 1 {
            let _ = b.read(999, "evaluate");
        }
        if self.mode == 2 {
            panic!("intentional provider fault");
        }
        *self.retained.lock().unwrap() = Some(b.clone());
        BoundedExpressionProvider.execute(i, b)
    }
}
#[test]
fn swallowed_denial_cannot_be_verified_or_published() {
    let (c, a, _) = setup();
    let p = a
        .enroll(
            install(Arc::new(Wrapper {
                mode: 1,
                retained: Mutex::new(None),
            }))
            .unwrap(),
            "test-denied".into(),
            "c1".into(),
            vec![profile().id],
        )
        .unwrap();
    let r = p.prepare(request("one")).unwrap();
    assert!(matches!(
        p.execute(&r),
        Err(HostError::Domain(Error::Admission(
            AdmissionFailure::InvalidEvidence
        )))
    ));
    assert!(c.record(&"one".into()).is_err());
}
#[test]
fn provider_panic_closes_attempt_without_publication() {
    let (c, a, _) = setup();
    let p = a
        .enroll(
            install(Arc::new(Wrapper {
                mode: 2,
                retained: Mutex::new(None),
            }))
            .unwrap(),
            "test-panic".into(),
            "c1".into(),
            vec![profile().id],
        )
        .unwrap();
    let r = p.prepare(request("one")).unwrap();
    assert!(p.execute(&r).is_err());
    assert!(p.execute(&r).is_err());
    assert!(c.record(&"one".into()).is_err());
}
#[test]
fn broker_is_closed_after_real_evaluation_no_late_untracked_data() {
    let (_, a, _) = setup();
    let pimpl = Arc::new(Wrapper {
        mode: 0,
        retained: Mutex::new(None),
    });
    let p = a
        .enroll(
            install(pimpl.clone()).unwrap(),
            "test-retain".into(),
            "c1".into(),
            vec![profile().id],
        )
        .unwrap();
    let r = p.prepare(request("one")).unwrap();
    let e = p.execute(&r).unwrap();
    assert_eq!(e.output(), b"15");
    assert!(
        pimpl
            .retained
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .read(2, "late")
            .is_err()
    ); /* no artifact admitted by this lifecycle fixture */
}
#[test]
fn unsupported_spi_version_is_rejected_before_trust_enrollment() {
    assert!(matches!(
        install(Arc::new(Wrapper {
            mode: 3,
            retained: Mutex::new(None)
        })),
        Err(HostError::Domain(Error::Admission(
            AdmissionFailure::UnsupportedSpiVersion
        )))
    ));
}
#[test]
fn replacement_owner_facade_does_not_guess_runtime_from_core_enrollment() {
    let (c, _, _) = setup();
    let fresh = ProviderAuthorityV1::new(c);
    assert!(matches!(
        fresh.provider("expression"),
        Err(HostError::Domain(Error::Admission(
            AdmissionFailure::UnknownProvider
        )))
    ));
}
