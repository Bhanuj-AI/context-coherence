# Rust API

[06 — Reference](reference.md) · [Cross-language contracts](public-api.md)

Use `co2_core` when the application is written in Rust or implements a reviewed native runtime. The crate owns the same coherence rules exposed by Python. The host supplies source truth, complete input sets and execution classifications; no plan runs work. Source is locally available; no crates.io publication is asserted.

## Build native documentation

From the repository root, Rust/Cargo 1.95+ can generate standard Rustdoc without a documentation framework:

```sh
cargo doc --locked --no-deps
cargo doc --locked --no-deps --features persistence-sqlite,provider-admission
cargo run --locked --example selective_plan
```

The generated crate index is `target/doc/co2_core/index.html`. Document provider crates independently with `--manifest-path crates/provider-spi/Cargo.toml` or `crates/provider-host/Cargo.toml`; they are separate manifests. `cargo doc` builds documentation, not platform qualification or execution tests.

## Capture and publish

The signatures below are the current public authority methods. Mutable state remains behind the authority mutex; source/host execution occurs outside it. `Result<_, Error>` reports checked domain failures. Public value structs are owned snapshots; editing a returned clone does not mutate the authority. `ScopedContext` is borrowed from its authority.

### Use the authority and scoped context

```rust
// ScopedContext
pub fn resource(&self, id: &ResourceId) -> Result<Observation, Error>;
pub fn artifact(&self, id: &ArtifactId) -> Result<Artifact, Error>;
```

```rust
// Coherence
pub fn new() -> Self;
pub fn is_closed(&self) -> Result<bool, Error>;
pub fn close(&self) -> Result<(), Error>;
pub fn register_resource(
        &self,
        resource: ResourceId,
        version: ResourceVersion,
    ) -> Result<VersionChange, Error>;
pub fn begin(
        &self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
    ) -> Result<Invocation, Error>;
pub fn begin_with_execution(
        &self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
        execution: ExecutionKind,
    ) -> Result<Invocation, Error>;
pub fn begin_with_strategy(
        &self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
        strategy: DependencyStrategy,
    ) -> Result<Invocation, Error>;
pub fn begin_with_strategy_and_execution(
        &self,
        attempt: AttemptId,
        computation: ComputationId,
        resources: &[ResourceId],
        artifacts: &[ArtifactId],
        strategy: DependencyStrategy,
        execution: ExecutionKind,
    ) -> Result<Invocation, Error>;
pub fn context(&self, attempt: &AttemptId) -> Result<ScopedContext<'_>, Error>;
pub fn complete(
        &self,
        attempt: &AttemptId,
        artifact: ArtifactId,
        value: Vec<u8>,
    ) -> Result<ComputationRecord, Error>;
pub fn complete_outputs(
        &self,
        attempt: &AttemptId,
        outputs: Vec<OutputSubmission>,
    ) -> Result<Vec<ComputationRecord>, Error>;
pub fn record(&self, artifact: &ArtifactId) -> Result<ComputationRecord, Error>;
pub fn artifact_status(&self, artifact: &ArtifactId) -> Result<ArtifactStatus, Error>;
pub fn plan(&self) -> Result<Plan, Error>;
pub fn plan_with_policy(&self, policy: PlanPolicy) -> Result<Plan, Error>;
pub fn plan_with_budget(
        &self,
        policy: PlanPolicy,
        budget: ExplanationBudget,
    ) -> Result<Plan, Error>;
pub fn plan_actions(&self) -> Result<ActionPlan, Error>;
pub fn plan_actions_with_policy(&self, policy: PlanPolicy) -> Result<ActionPlan, Error>;
pub fn explain_artifact(&self, artifact: &ArtifactId) -> Result<PlanStep, Error>;
pub fn explain_artifact_with_policy(
        &self,
        artifact: &ArtifactId,
        policy: PlanPolicy,
    ) -> Result<PlanStep, Error>;
pub fn explain_artifact_with_budget(
        &self,
        artifact: &ArtifactId,
        policy: PlanPolicy,
        budget: ExplanationBudget,
    ) -> Result<PlanStep, Error>;
```

### Manage identities and retained state

```rust
// Coherence
pub fn with_lifecycle(config: LifecycleConfig) -> Self;
pub fn new_identity(&self, kind: IdentityKind) -> Result<String, Error>;
pub fn new_identities(&self, kinds: &[IdentityKind]) -> Result<Vec<ReservedIdentity>, Error>;
pub fn discard_identity(&self, kind: IdentityKind, id: &str) -> Result<(), Error>;
pub fn abandon(&self, attempt: &AttemptId) -> Result<(), Error>;
pub fn collect(&self) -> Result<LifecycleStatistics, Error>;
pub fn lifecycle_statistics(&self) -> Result<LifecycleStatistics, Error>;
```

### Use durable methods

Requires the `persistence-sqlite` feature and the [supported storage boundary](durable-authorities.md).

```rust
// Coherence
pub fn revoke_provider(&self, provider: &str) -> Result<(), Error>;
pub fn create_durable(path: impl AsRef<Path>, config: LifecycleConfig) -> Result<Self, Error>;
pub fn open_durable(path: impl AsRef<Path>) -> Result<Self, Error>;
pub fn authority_status(&self) -> Result<AuthorityStatus, Error>;
pub fn reconcile_source(
        &self,
        resource: ResourceId,
        version: ResourceVersion,
    ) -> Result<Observation, Error>;
pub fn historical_artifact(&self, artifact: &ArtifactId) -> Result<HistoricalArtifact, Error>;
pub fn historical_attempt(&self, attempt: &AttemptId) -> Result<HistoricalAttempt, Error>;
pub fn storage_statistics(&self) -> Result<StorageStatistics, Error>;
pub fn compact(&self) -> Result<StorageStatistics, Error>;
```

## Select domain contracts

The complete supported exports are declared in [src/lib.rs](../src/lib.rs); detailed fields/variants and docstrings are in [domain.rs](../src/domain.rs) and [lifecycle.rs](../src/lifecycle.rs). Generated Rustdoc provides the compiler-checked type view. Python names map to the same semantics, with enum cases spelled in uppercase in the Python SDK.

**Domain exports:** `ActionPlan`, `ActionPlanStep`, `AdmissionFailure`, `Artifact`, `ArtifactId`, `ArtifactStatus`, `AttemptId`, `BrokerAccess`, `ComputationId`, `ComputationRecord`, `ContextValidity`, `Declaration`, `DeclarationSource`, `Dependency`, `DependencyAssurance`, `DependencyProvenance`, `DependencyRef`, `DependencyStrategy`, `Error`, `ExecutionEvidenceProvenance`, `ExecutionKind`, `ExplanationBudget`, `InvalidationCause`, `InvalidationReason`, `Invocation`, `Observation`, `OutputId`, `OutputSubmission`, `Plan`, `PlanAction`, `PlanPolicy`, `PlanReason`, `PlanStep`, `ResourceId`, `ResourceVersion`, `VersionChange`.

**Lifecycle exports:** `CapacityUsage`, `EngineStatistics`, `IdentityKind`, `LifecycleConfig`, `LifecycleStatistics`, `ReservedIdentity`, `RetentionPolicy`.

Durable exports are `AuthorityReadiness`, `AuthorityStatus`, `HistoricalArtifact`, `HistoricalAttempt`, `HistoricalAttemptState` and `StorageStatistics`, gated by `persistence-sqlite`. `Coherence` and `ScopedContext` are ordinary public authority types. Identity newtypes reject empty values. Resource/generation counters are checked `u64`; output payloads are opaque `Vec<u8>`. Ordinary `begin` defaults to unknown execution; use a classified constructor for eligible planning.

`Error` and the public domain enums are exhaustive Rust enums. Cover the current variant set in downstream matches; a future variant can require source updates. This is a source contract, not a stable binary ABI or serialized wire format. The Python [model catalogue](api-reference.md) explains corresponding data and the [architecture](../ARCHITECTURE.md) defines strategy, publication and planning semantics.

## Enable only required features

| Core feature | Purpose |
| --- | --- |
| Default | In-memory authority; no mandatory SQLite or runtime provider. |
| `persistence-sqlite` | Native owned durable transactions, recovery and reconciliation. |
| `provider-admission` | Privileged native provider-host admission bridge; not an arbitrary consumer proof API. |
| `native-local-admission` | Compatibility alias for provider admission; not the provider SPI. |

Test-only native features and doc-hidden `__provider_admission`, `__local_admission`, `__durable_tests`, `check_runtime_access` and `check_runtime_admin_access` are privileged implementation glue, not ordinary supported extension points. Provider authors use [SPI 1.0](provider-development.md) in its independent crate; they do not import Core's hidden start/read/seal port. Runtime implementations, infrastructure and scheduling stay outside the dependency engine.

The Python binding has its own native features and lockfile; see [native variant identities](installation.md#choose-native-features). Preserve feature, platform and storage distinctions when assessing a build. A successful documentation build does not establish runtime/provider compatibility.
