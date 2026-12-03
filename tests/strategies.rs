use co2_core::*;
use std::sync::{Arc, Barrier};
use std::thread;

fn resource(id: &str) -> DependencyRef {
    DependencyRef::Resource(id.into())
}
fn artifact(id: &str) -> DependencyRef {
    DependencyRef::Artifact(id.into())
}
fn declaration(source: DeclarationSource, dependencies: Vec<DependencyRef>) -> Option<Declaration> {
    Some(Declaration {
        source,
        dependencies,
    })
}
fn output(
    name: &str,
    id: &str,
    source: Option<DeclarationSource>,
    dependencies: Vec<DependencyRef>,
) -> OutputSubmission {
    OutputSubmission {
        output: name.into(),
        artifact: id.into(),
        value: b"value".to_vec(),
        declaration: source.and_then(|s| declaration(s, dependencies)),
    }
}
fn register(core: &Coherence, id: &str, version: &str) {
    core.register_resource(id.into(), version.into()).unwrap();
}
fn start(
    core: &Coherence,
    attempt: &str,
    computation: &str,
    resources: &[&str],
    artifacts: &[&str],
    strategy: DependencyStrategy,
) {
    core.begin_with_strategy_and_execution(
        attempt.into(),
        computation.into(),
        &resources.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
        &artifacts.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
        strategy,
        ExecutionKind::Deterministic,
    )
    .unwrap();
}
fn status(core: &Coherence, comp: &str, output: &str) -> PlanStep {
    core.plan()
        .unwrap()
        .steps
        .into_iter()
        .find(|s| s.computation.as_str() == comp && s.output.as_str() == output)
        .unwrap()
}

#[test]
fn structured_outputs_are_independent_and_partial_replacement_is_selective() {
    let core = Coherence::new();
    register(&core, "status", "1");
    register(&core, "policy", "1");
    register(&core, "credit", "1");
    start(
        &core,
        "a1",
        "assess",
        &["status", "policy", "credit"],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    let records = core
        .complete_outputs(
            &"a1".into(),
            vec![
                output(
                    "eligibility",
                    "elig-1",
                    Some(DeclarationSource::Developer),
                    vec![resource("status"), resource("policy")],
                ),
                output(
                    "credit",
                    "credit-1",
                    Some(DeclarationSource::Developer),
                    vec![resource("credit")],
                ),
            ],
        )
        .unwrap();
    assert!(
        records
            .iter()
            .all(|r| r.provenance.assurance == DependencyAssurance::DeveloperDeclared)
    );
    start(
        &core,
        "r1",
        "recommend",
        &[],
        &["elig-1", "credit-1"],
        DependencyStrategy::InvocationLevel,
    );
    core.complete(&"r1".into(), "rec-1".into(), vec![]).unwrap();
    register(&core, "status", "2");
    assert_eq!(
        status(&core, "assess", "eligibility").action,
        PlanAction::Recompute
    );
    assert_eq!(status(&core, "assess", "credit").action, PlanAction::Reuse);
    assert_eq!(
        status(&core, "recommend", "default").action,
        PlanAction::Recompute
    );
    start(
        &core,
        "a2",
        "assess",
        &["status", "policy", "credit"],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    core.complete_outputs(
        &"a2".into(),
        vec![output(
            "eligibility",
            "elig-2",
            Some(DeclarationSource::Developer),
            vec![resource("status"), resource("policy")],
        )],
    )
    .unwrap();
    assert_eq!(
        status(&core, "assess", "credit").artifact,
        ArtifactId::from("credit-1")
    );
    assert_eq!(status(&core, "assess", "credit").action, PlanAction::Reuse);
    assert!(matches!(
        status(&core, "recommend", "default").causes[0].reason,
        InvalidationReason::ArtifactSuperseded { .. }
    ));
}

#[test]
fn llm_and_missing_declarations_use_full_context_and_preserve_declared_provenance() {
    let core = Coherence::new();
    register(&core, "a", "1");
    register(&core, "b", "1");
    start(
        &core,
        "m",
        "model",
        &["a", "b"],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    core.context(&"m".into())
        .unwrap()
        .resource(&"b".into())
        .unwrap();
    let result = core
        .complete_outputs(
            &"m".into(),
            vec![
                output(
                    "llm",
                    "llm-1",
                    Some(DeclarationSource::Llm),
                    vec![resource("a")],
                ),
                output("missing", "missing-1", None, vec![]),
            ],
        )
        .unwrap();
    assert_eq!(
        result[0].provenance.assurance,
        DependencyAssurance::LlmFallback
    );
    assert_eq!(
        result[0]
            .provenance
            .declaration
            .as_ref()
            .unwrap()
            .dependencies,
        vec![resource("a")]
    );
    assert_eq!(result[0].provenance.observed, vec![resource("b")]);
    assert_eq!(result[0].provenance.effective.len(), 2);
    assert_eq!(
        result[1].provenance.assurance,
        DependencyAssurance::MissingDeclarationFallback
    );
    register(&core, "b", "2");
    assert_eq!(status(&core, "model", "llm").action, PlanAction::Recompute);
    assert_eq!(
        status(&core, "model", "missing").action,
        PlanAction::Recompute
    );
}

#[test]
fn observed_omissions_override_a_developer_declaration_with_full_fallback() {
    let core = Coherence::new();
    register(&core, "a", "1");
    register(&core, "b", "1");
    start(
        &core,
        "a",
        "x",
        &["a", "b"],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    core.context(&"a".into())
        .unwrap()
        .resource(&"b".into())
        .unwrap();
    let records = core
        .complete_outputs(
            &"a".into(),
            vec![output(
                "o",
                "out",
                Some(DeclarationSource::Developer),
                vec![resource("a")],
            )],
        )
        .unwrap();
    assert_eq!(
        records[0].provenance.assurance,
        DependencyAssurance::ObservedOmissionFallback
    );
    assert_eq!(records[0].provenance.effective.len(), 2);
    register(&core, "b", "2");
    assert_eq!(status(&core, "x", "o").action, PlanAction::Recompute);
}

#[test]
fn malformed_unknown_and_out_of_scope_declarations_reject_whole_batch() {
    let core = Coherence::new();
    register(&core, "a", "1");
    register(&core, "other", "1");
    start(
        &core,
        "a",
        "x",
        &["a"],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    for bad in [
        resource("unknown"),
        resource("other"),
        artifact("no-artifact"),
    ] {
        let outputs = vec![
            output(
                "ok",
                "ok",
                Some(DeclarationSource::Developer),
                vec![resource("a")],
            ),
            output(
                "bad",
                "bad",
                Some(DeclarationSource::Llm),
                vec![bad.clone()],
            ),
        ];
        assert_eq!(
            core.complete_outputs(&"a".into(), outputs),
            Err(Error::DependencyNotAccessible(bad))
        );
        assert!(core.plan().unwrap().steps.is_empty());
    }
    assert_eq!(
        core.complete_outputs(
            &"a".into(),
            vec![output(
                "o",
                "x",
                Some(DeclarationSource::Developer),
                vec![resource("")]
            )]
        ),
        Err(Error::EmptyIdentifier)
    );
    assert_eq!(
        core.complete_outputs(
            &"a".into(),
            vec![output(
                "o",
                "x",
                Some(DeclarationSource::Developer),
                vec![resource("a"), resource("a")]
            )]
        ),
        Err(Error::DuplicateDependency)
    );
    let outputs = vec![
        output(
            "ok",
            "ok",
            Some(DeclarationSource::Developer),
            vec![resource("a")],
        ),
        output(
            "bad",
            "bad",
            Some(DeclarationSource::Developer),
            vec![resource("a")],
        ),
    ];
    assert_eq!(
        core.complete_outputs(&"a".into(), outputs).unwrap().len(),
        2
    );
}

#[test]
fn runtime_context_controls_grants_but_observation_alone_does_not_prove_isolation() {
    let core = Coherence::new();
    register(&core, "a", "1");
    register(&core, "b", "1");
    register(&core, "secret", "1");
    start(
        &core,
        "source",
        "source",
        &["a"],
        &[],
        DependencyStrategy::InvocationLevel,
    );
    core.complete(&"source".into(), "source-art".into(), b"payload".to_vec())
        .unwrap();
    start(
        &core,
        "run",
        "runtime",
        &["a", "b"],
        &["source-art"],
        DependencyStrategy::RuntimeEnforced,
    );
    let ctx = core.context(&"run".into()).unwrap();
    assert_eq!(
        ctx.resource(&"a".into()).unwrap().version,
        ResourceVersion::from("1")
    );
    assert_eq!(
        ctx.artifact(&"source-art".into()).unwrap().value,
        b"payload"
    );
    assert_eq!(
        ctx.resource(&"secret".into()),
        Err(Error::DependencyNotAccessible(resource("secret")))
    );
    assert_eq!(
        ctx.artifact(&"missing".into()),
        Err(Error::DependencyNotAccessible(artifact("missing")))
    );
    // Ambient Coherence::record is still available to host code, so no claim
    // of complete mediation may be inferred from successful scoped calls.
    assert_eq!(
        core.record(&"source-art".into()).unwrap().artifact.value,
        b"payload"
    );
    let record = core
        .complete(&"run".into(), "run-art".into(), vec![])
        .unwrap();
    assert_eq!(
        record.provenance.assurance,
        DependencyAssurance::RuntimeObservedFallback
    );
    assert_eq!(
        record.provenance.observed,
        vec![resource("a"), artifact("source-art")]
    );
    assert_eq!(record.provenance.effective.len(), 3);
    assert!(matches!(
        ctx.resource(&"a".into()),
        Err(Error::DuplicateAttempt(_))
    ));
    register(&core, "b", "2");
    assert_eq!(
        status(&core, "runtime", "default").action,
        PlanAction::Recompute
    );
}

#[test]
fn controlled_access_fails_after_source_changes() {
    let core = Coherence::new();
    register(&core, "r", "1");
    start(
        &core,
        "a",
        "x",
        &["r"],
        &[],
        DependencyStrategy::RuntimeEnforced,
    );
    register(&core, "r", "2");
    assert_eq!(
        core.context(&"a".into()).unwrap().resource(&"r".into()),
        Err(Error::StaleDependency)
    );
    assert_eq!(
        core.complete(&"a".into(), "o".into(), vec![]),
        Err(Error::StaleDependency)
    );
}

#[test]
fn transitive_invalidation_crosses_all_strategies() {
    let core = Coherence::new();
    register(&core, "r", "1");
    register(&core, "other", "1");
    start(
        &core,
        "a",
        "structured",
        &["r", "other"],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    core.complete_outputs(
        &"a".into(),
        vec![output(
            "one",
            "a-art",
            Some(DeclarationSource::Developer),
            vec![resource("r")],
        )],
    )
    .unwrap();
    start(
        &core,
        "b",
        "runtime",
        &[],
        &["a-art"],
        DependencyStrategy::RuntimeEnforced,
    );
    core.context(&"b".into())
        .unwrap()
        .artifact(&"a-art".into())
        .unwrap();
    core.complete(&"b".into(), "b-art".into(), vec![]).unwrap();
    start(
        &core,
        "c",
        "invocation",
        &[],
        &["b-art"],
        DependencyStrategy::InvocationLevel,
    );
    core.complete(&"c".into(), "c-art".into(), vec![]).unwrap();
    register(&core, "r", "2");
    for (c, o) in [
        ("structured", "one"),
        ("runtime", "default"),
        ("invocation", "default"),
    ] {
        assert_eq!(status(&core, c, o).action, PlanAction::Recompute);
    }
    assert_eq!(
        status(&core, "invocation", "default").causes[0].path,
        vec![
            ComputationId::from("invocation"),
            ComputationId::from("runtime"),
            ComputationId::from("structured")
        ]
    );
}

#[test]
fn concurrent_update_and_batch_commit_are_atomic_for_all_outputs() {
    for _ in 0..100 {
        let core = Arc::new(Coherence::new());
        register(&core, "r", "1");
        start(
            &core,
            "a",
            "c",
            &["r"],
            &[],
            DependencyStrategy::ExplicitStructured,
        );
        let gate = Arc::new(Barrier::new(3));
        let updater = {
            let (core, gate) = (Arc::clone(&core), Arc::clone(&gate));
            thread::spawn(move || {
                gate.wait();
                register(&core, "r", "2");
            })
        };
        let writer = {
            let (core, gate) = (Arc::clone(&core), Arc::clone(&gate));
            thread::spawn(move || {
                gate.wait();
                core.complete_outputs(
                    &"a".into(),
                    vec![
                        output(
                            "x",
                            "x",
                            Some(DeclarationSource::Developer),
                            vec![resource("r")],
                        ),
                        output("y", "y", Some(DeclarationSource::Llm), vec![]),
                    ],
                )
            })
        };
        gate.wait();
        updater.join().unwrap();
        match writer.join().unwrap() {
            Ok(records) => {
                assert_eq!(records.len(), 2);
                assert!(
                    core.plan()
                        .unwrap()
                        .steps
                        .iter()
                        .all(|s| s.action == PlanAction::Recompute)
                );
            }
            Err(Error::StaleDependency) => assert!(core.plan().unwrap().steps.is_empty()),
            result => panic!("unexpected result: {result:?}"),
        }
    }
}

#[test]
fn entire_accessible_context_is_checked_before_narrowed_result_is_registered() {
    let core = Coherence::new();
    register(&core, "a", "1");
    register(&core, "b", "1");
    start(
        &core,
        "a",
        "x",
        &["a", "b"],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    register(&core, "b", "2");
    assert_eq!(
        core.complete_outputs(
            &"a".into(),
            vec![output(
                "out",
                "out",
                Some(DeclarationSource::Developer),
                vec![resource("a")]
            )]
        ),
        Err(Error::StaleDependency)
    );
    assert!(core.plan().unwrap().steps.is_empty());
}

#[test]
fn dynamic_output_dependency_replacement_keeps_sibling_artifacts() {
    let core = Coherence::new();
    register(&core, "a", "1");
    register(&core, "b", "1");
    start(
        &core,
        "one",
        "x",
        &["a", "b"],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    core.complete_outputs(
        &"one".into(),
        vec![
            output(
                "moving",
                "old",
                Some(DeclarationSource::Developer),
                vec![resource("a")],
            ),
            output(
                "fixed",
                "fixed",
                Some(DeclarationSource::Developer),
                vec![resource("b")],
            ),
        ],
    )
    .unwrap();
    start(
        &core,
        "two",
        "x",
        &["a", "b"],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    let next = core
        .complete_outputs(
            &"two".into(),
            vec![output(
                "moving",
                "new",
                Some(DeclarationSource::Developer),
                vec![resource("b")],
            )],
        )
        .unwrap();
    assert_eq!(
        next[0].artifact.value,
        core.record(&"old".into()).unwrap().artifact.value
    );
    register(&core, "a", "2");
    assert_eq!(status(&core, "x", "moving").action, PlanAction::Reuse);
    assert_eq!(status(&core, "x", "fixed").action, PlanAction::Reuse);
    register(&core, "b", "2");
    assert_eq!(status(&core, "x", "moving").action, PlanAction::Recompute);
    assert_eq!(status(&core, "x", "fixed").action, PlanAction::Recompute);
}

#[test]
fn multi_output_batch_rejects_combined_cycle_without_partial_commit() {
    let core = Coherence::new();
    start(
        &core,
        "a1",
        "a",
        &[],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    core.complete_outputs(
        &"a1".into(),
        vec![
            output("x", "ax1", None, vec![]),
            output("y", "ay1", None, vec![]),
        ],
    )
    .unwrap();
    start(
        &core,
        "x1",
        "x",
        &[],
        &["ay1"],
        DependencyStrategy::InvocationLevel,
    );
    core.complete(&"x1".into(), "x1-art".into(), vec![])
        .unwrap();
    start(
        &core,
        "y1",
        "y",
        &[],
        &["ax1"],
        DependencyStrategy::InvocationLevel,
    );
    core.complete(&"y1".into(), "y1-art".into(), vec![])
        .unwrap();
    start(
        &core,
        "a2",
        "a",
        &[],
        &["x1-art", "y1-art"],
        DependencyStrategy::ExplicitStructured,
    );
    let result = core.complete_outputs(
        &"a2".into(),
        vec![
            output(
                "x",
                "ax2",
                Some(DeclarationSource::Developer),
                vec![artifact("x1-art")],
            ),
            output(
                "y",
                "ay2",
                Some(DeclarationSource::Developer),
                vec![artifact("y1-art")],
            ),
        ],
    );
    assert_eq!(result, Err(Error::Cycle));
    assert_eq!(status(&core, "a", "x").artifact, ArtifactId::from("ax1"));
    assert_eq!(status(&core, "a", "y").artifact, ArtifactId::from("ay1"));
    assert!(
        core.plan()
            .unwrap()
            .steps
            .iter()
            .all(|step| step.action == PlanAction::Reuse)
    );
}

#[test]
fn batch_cannot_invalidate_an_input_through_a_sibling_replacement() {
    let core = Coherence::new();
    start(
        &core,
        "a1",
        "a",
        &[],
        &[],
        DependencyStrategy::ExplicitStructured,
    );
    core.complete_outputs(&"a1".into(), vec![output("y", "ay1", None, vec![])])
        .unwrap();
    start(
        &core,
        "x1",
        "x",
        &[],
        &["ay1"],
        DependencyStrategy::InvocationLevel,
    );
    core.complete(&"x1".into(), "x1-art".into(), vec![])
        .unwrap();
    start(
        &core,
        "a2",
        "a",
        &[],
        &["x1-art"],
        DependencyStrategy::ExplicitStructured,
    );
    let result = core.complete_outputs(
        &"a2".into(),
        vec![
            output(
                "x",
                "ax2",
                Some(DeclarationSource::Developer),
                vec![artifact("x1-art")],
            ),
            output("y", "ay2", Some(DeclarationSource::Developer), vec![]),
        ],
    );
    assert_eq!(result, Err(Error::StaleDependency));
    assert_eq!(status(&core, "a", "y").artifact, ArtifactId::from("ay1"));
    assert!(
        core.plan()
            .unwrap()
            .steps
            .iter()
            .all(|step| step.action == PlanAction::Reuse)
    );
}

#[test]
fn invalidation_causes_identify_artifact_paths_for_sibling_outputs() {
    let core = Coherence::new();
    register(&core, "r", "1");
    start(
        &core,
        "p",
        "parent",
        &["r"],
        &[],
        DependencyStrategy::InvocationLevel,
    );
    core.complete_outputs(
        &"p".into(),
        vec![
            output("a", "parent-a", None, vec![]),
            output("b", "parent-b", None, vec![]),
        ],
    )
    .unwrap();
    start(
        &core,
        "c",
        "child",
        &[],
        &["parent-a", "parent-b"],
        DependencyStrategy::InvocationLevel,
    );
    core.complete(&"c".into(), "child-out".into(), vec![])
        .unwrap();
    register(&core, "r", "2");
    let causes = status(&core, "child", "default").causes;
    let paths: Vec<_> = causes.iter().map(|c| c.artifact_path.clone()).collect();
    assert_eq!(
        paths,
        vec![
            vec![ArtifactId::from("child-out"), ArtifactId::from("parent-a")],
            vec![ArtifactId::from("child-out"), ArtifactId::from("parent-b")]
        ]
    );
}

#[test]
fn strategy_mismatch_and_duplicate_outputs_are_rejected() {
    let core = Coherence::new();
    register(&core, "a", "1");
    start(
        &core,
        "a",
        "x",
        &["a"],
        &[],
        DependencyStrategy::InvocationLevel,
    );
    assert_eq!(
        core.complete_outputs(
            &"a".into(),
            vec![output(
                "o",
                "o",
                Some(DeclarationSource::Developer),
                vec![resource("a")]
            )]
        ),
        Err(Error::UnexpectedDeclaration)
    );
    assert_eq!(
        core.complete_outputs(
            &"a".into(),
            vec![
                output("o", "o1", None, vec![]),
                output("o", "o2", None, vec![])
            ]
        ),
        Err(Error::DuplicateOutput("o".into()))
    );
    assert_eq!(
        core.complete_outputs(&"a".into(), vec![]),
        Err(Error::NoOutputs)
    );
    assert_eq!(
        core.complete(&"a".into(), "o".into(), vec![])
            .unwrap()
            .provenance
            .assurance,
        DependencyAssurance::InvocationLevel
    );
}
