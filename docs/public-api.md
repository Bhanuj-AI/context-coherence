# Use public contracts

[06 — Reference](reference.md) · [Complete Python signatures and models](api-reference.md) · [Rust API](rust-api.md)

The Rust `co2-core` crate owns domain correctness. The typed `co2` Python package delegates to the same authority; returned values are independent snapshots. Rust value structs may be edited by their owner, but editing a returned clone never changes authority state. Python returned models are frozen dataclasses containing immutable tuples, bytes and read-only mappings. Authority/context/provider handles represent shared live state rather than immutable records.

## Capture and Publish

| Operation | Rust | Python |
| --- | --- | --- |
| Create memory authority | `Coherence::new`, `with_lifecycle` | `Coherence(config=None)` |
| Register supplied version | `register_resource` | `register_resource` |
| Capture invocation | `begin`, `begin_with_execution`, `begin_with_strategy`, `begin_with_strategy_and_execution` | `begin(..., strategy=..., execution=...)` |
| Observe scoped inputs | `context`, `ScopedContext::resource/artifact` | `context`, `ScopedContext.resource/artifact` |
| Publish default / output batch | `complete`, `complete_outputs` | `complete`, `complete_outputs` |
| Read history / validity | `record`, `artifact_status` | `record`, `artifact_status` |

Rust identity newtypes are `ResourceId`, `ResourceVersion`, `ComputationId`, `AttemptId`, `ArtifactId`, `OutputId`; Python uses strings at these positions. Empty identifiers reject. Resource generations are authority-owned unsigned counters, distinct from opaque host version strings. Byte-identical outputs still create distinct immutable execution records and replacement generations.

Domain contracts include `Observation`, `Invocation`, `Artifact`, `ComputationRecord`, `Dependency`, `DependencyRef`, `Declaration`, `DeclarationSource`, `OutputSubmission`, `DependencyProvenance`, `DependencyAssurance`, `ExecutionEvidenceProvenance`, `BrokerAccess`, `VersionChange`, `ContextValidity` and `ArtifactStatus`. Python represents tagged references and reasons as named frozen variants (`ResourceRef`, `ArtifactRef`, `ResourceDependency`, `ArtifactDependency`, `ResourceChanged`, `ArtifactSuperseded`, `CurrentArtifactStatus`, `SupersededArtifactStatus`). Source definitions and full annotations are in [Rust exports](../src/lib.rs), [Python exports](../python/co2/__init__.py) and [Python models](../python/co2/_models.py).

Default dependencies are invocation-level. Trusted developer structured declarations may narrow per-output effective dependencies; missing, LLM-declared or contradicted declarations fall back conservatively. Ordinary `RUNTIME_ENFORCED` requests remain `RUNTIME_OBSERVED_FALLBACK`. All publication paths validate the full invocation snapshot before publishing, including granted-but-unread inputs. Stronger assurance is authority-assigned only after native evidence admission.

## Inspect Execution Eligibility

| Purpose | Rust | Python |
| --- | --- | --- |
| Detailed plan | `plan`, `plan_with_policy`, `plan_with_budget` | `plan(policy=PlanPolicy(), budget=ExplanationBudget())` |
| Lightweight actions | `plan_actions`, `plan_actions_with_policy` | `plan_actions(policy=PlanPolicy())` |
| One current output | `explain_artifact`, `explain_artifact_with_policy`, `explain_artifact_with_budget` | `explain_artifact(id, policy=..., budget=...)` |

`Plan`, `PlanStep`, `ActionPlan`, `ActionPlanStep`, `PlanReason`, `PlanAction`, `InvalidationCause`, `InvalidationReason`, `PlanPolicy` and `ExplanationBudget` describe point-in-time decisions. Python adds `PlanReasonKind` and `Prerequisite` tagged values. Defaults are unknown execution, probabilistic recomputation disabled, and a 16 MiB detailed explanation budget. Unknown execution blocks even when context is valid. Stale side effects block, irreversible work escalates, and human decisions require revalidation. A downstream computation cannot automatically proceed past a blocked prerequisite. See [planning contracts](planning-and-identities.md).

## Manage Ownership and Recovery

`new_identity`, `new_identities`, `discard_identity`, `abandon`, `collect`, `lifecycle_statistics` and `close` are shared lifecycle contracts. Rust also exposes `is_closed`; Python reports closure through `authority_status().readiness`. `IdentityKind`, `ReservedIdentity`, `LifecycleConfig`, `RetentionPolicy`, `CapacityUsage`, `EngineStatistics` and `LifecycleStatistics` are their value types. Bounded configurations require authority-issued attempt/artifact/execution identities; unused reservations must be discarded. Identity serials are never recycled. Abandonment fences publication and does not cancel external execution.

Memory defaults retain unlimited history; collection is explicit. One authority serializes operations; source updates and publication race atomically. Python releases the GIL during native work. Context/provider references keep the authority alive; explicit close invalidates all of them. Inherited post-fork authorities reject use. See [lifecycle](lifecycle-management.md).

Feature-gated Rust durable methods and always-present Python methods include `create_durable`, `open_durable`, `authority_status`, `reconcile_source`, `revoke_provider`, `historical_artifact`, `historical_attempt`, `storage_statistics` and `compact`. `AuthorityReadiness`, `AuthorityStatus`, `HistoricalArtifact`, `HistoricalAttempt`, `HistoricalAttemptState`, `StorageStatistics` label status/history. Python supports context-manager closure; `persistence_available()` detects the compiled feature. Disabled Python persistence raises `PersistenceUnavailableError`. Source and provider reconciliation gates must be satisfied after every reopen. See [recovery contracts](durable-authorities.md).

## Integrate Reviewed Providers

`co2.runtime` exports `SPI_VERSION`, `ResourceSnapshot`, `ProviderAuthority`, `EnrolledProvider`, `ProviderInstallation`, `PreparedExecution`, `ExecutionEvidence` and `available_provider_implementations`. Enroll/revoke are authority-owner trust decisions. Opaque native installation/evidence handles cannot be manufactured by ordinary callers. Native provider authors use the versioned `co2-provider-spi` contracts; reviewed host integration uses `co2-provider-host`. See the [complete provider development surface](provider-development.md).

Framework-specific classes remain in `co2.integrations.langgraph`, `.openai_agents`, `.google_adk` and `.claude_agents`. Provider factories remain in `.wasmtime` and `.bounded_expression`. Import these optional integrations explicitly and follow their guides; the base module imports no agent framework.

## Handle Errors Explicitly

Rust operations return `Result<_, Error>`; Python translates domain variants into distinct `Co2Error` subclasses, with admission failures grouped under `EvidenceAdmissionError`. The error message carries contextual diagnostics; Python argument conversion can also raise `TypeError`, `ValueError` or overflow errors. Do not infer retry safety from an exception alone.

| Error family | Examples and response |
| --- | --- |
| Input/identity | Empty, unknown, duplicate, inaccessible dependency, invalid identity, cycle, unexpected declaration: fix input; never reuse burned identities. |
| Publication | Stale dependency, superseded/abandoned attempt, execution classification mismatch: capture fresh inputs and a new attempt when appropriate. |
| Explanation | `ExplanationBudgetExceeded` / `ExplanationBudgetExceededError`: use action planning, inspect a selected output, or explicitly raise the budget with memory headroom. No partial detail is returned. |
| Capacity | Capacity/generation exhaustion: collect or adjust configuration where supported; never wrap counters. |
| Lifecycle/engine | Closed/forked authority, poisoned lock, engine invariant: stop using the invalid instance; investigate invariant errors. |
| Evidence | Wrong binding, replay, revocation or unsupported profile: no downgrade to ordinary registration. |
| Storage/recovery | Unsupported storage, ownership conflict, reconciliation required, rollback/capacity/fault: follow the documented recovery path; unknown commit outcome is not retry permission. |

`Error` is an exhaustive public Rust enum: downstream exhaustive matches must cover the current variant set. Oversized detailed calls fail under the default budget. Consult the API catalogue for current exceptions, configuration defaults and model fields.

## Keep Internal Boundaries Private

`co2._native`, `_api` translation helpers and `_models` import paths are implementation details; import supported names from `co2`. Rust `__provider_admission`, compatibility `__local_admission`, `__durable_tests`, test-only features and native `check_runtime_access`/`check_runtime_admin_access` are implementation/privileged bridge surfaces, not supported ordinary-consumer extension points. They remain source-accessible where required by the fixed native bridge; this is not isolation against arbitrary native code. Salsa, storage codecs, engine state and proof construction are not public contracts.

Use [executable examples](examples.md) and the [supported configuration matrix](capabilities.md) when choosing deployment features.
