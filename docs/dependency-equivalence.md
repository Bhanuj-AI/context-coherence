# Configure Dependency Equivalence

Dependency equivalence is  for v0.2.0: supported opt-in native/Python in-memory contracts and experimental fresh durable authorities. It is not available in published v0.1.1. Build Core with
`--features dependency-equivalence` and create a fresh authority using
`Coherence::with_dependency_equivalence`. It is disabled for ordinary constructors and ordinary durable authorities. Existing dependency strategies,
assurance classifications and strict defaults remain unchanged.

## Availability

| Distribution | Dependency Equivalence |
|---|---|
| Published Python SDK v0.1.1 | Not available |
| v0.2.0 Rust/Python memory | Supported opt-in contracts; release candidate not published |
| v0.2.0 Python SDK | Explicit memory and experimental durable entrypoints |
| Durable authorities | Fresh experimental stores only; optional persistence build |
| Source framework integration | LangGraph deterministic contract forwarding; model adapters use host SDK consumers |

Enable Rust feature `dependency-equivalence` and create a fresh in-memory authority
with `Coherence::with_dependency_equivalence(LifecycleConfig::default(), EquivalenceLimits::default())`.
Ordinary constructors preserve strict defaults. The source SDK uses explicit factories; the optional persistence native build enables its durable path. This is not a provider SPI capability.  release version is 0.2.0; publication remains separately gated. See [typed Python API](python-sdk.md#configure-dependency-equivalence).

## Dependency Semantics

Semantics identify which dependency changes matter; strategies select each output’s
inputs. Execution classifications constrain replay, while assurance describes capture
strength. These dimensions are independent. Byte equivalence does not strengthen
assurance or establish isolation.

`ArtifactVersion` is the default: replacing an artifact or advancing its current
supporting provenance makes its consumers stale. `ExactBytes` explicitly permits a
trusted **deterministic consumer** to reuse its result after an upstream artifact
has successfully published identical bytes. It does not compare meaning, JSON
structure, floating-point approximations or embeddings.

Use `TrustedOutputContract` through `begin_contracted` before computation starts.
Contracts identify output slots, captured artifact inputs and mandatory resource
controls that version consumer implementation, decoding and configuration. The
host asserts byte-only dependence; Core cannot prove the program ignored artifact
IDs, timestamps or other metadata. Register these application controls with
`register_mandatory_resource` before their first registration. Later ordinary
version updates preserve their mandatory role. Provider-injected controls remain
mandatory automatically; applications cannot register reserved provider controls.

Contracts do not narrow dependencies. Invocation and fallback strategies retain
all accessible inputs. Developer-structured subsets retain their existing trust
requirements. LLM declarations cannot choose equivalence, and ordinary runtime
observation retains `RuntimeObservedFallback`.

## Register Outputs & Reconcile Reuse

Complete contracted invocations with existing `complete` or `complete_outputs`.
Registration still validates the **entire captured invocation**, including inputs
omitted from a trusted output declaration. Artifact replacement, resource ABA or
continuity changes during computation reject late results even when bytes match.
Batches validate every output before publishing any output or revision metadata.

Each output tracks:

| Coordinate | Advancement |
|---|---|
| G — Artifact generation | Every successful replacement execution |
| V — Value revision | Every byte change versus the previous successful output |
| C — Continuity epoch | Every publication or changed supporting continuity witness |
| M — Mandatory guard revision | Mandatory closure changes or inherited guard-history changes through any previous effective artifact edge |

A→B→A values advance value revision twice. Mandatory-control add/remove transitions
remain fenced even if an intermediate strict consumer skips both transitions:
when it next publishes, it compares previously captured producer guard revisions
with current producer revisions. This rule follows dependency paths; independent
branches do not receive a global invalidation epoch.

`assess_reuse` returns **context validity**, the authoritative planner **action**,
and **reuse eligibility** separately. A context-valid output with an unknown or
blocked prerequisite is ineligible. Superseded artifacts are ineligible and never
inherit the current output's reuse action. Assessments reserve nothing.

`reconcile_reuse` rechecks support under the authority mutex. Eligible reconciliation
appends an immutable `ContinuityWitness`, advances continuity and updates the
existing private engine projection atomically. It executes no computation or
provider. Unchanged current reusable support is a no-op. Planning never reconciles
automatically; stale upstream work must actually finish before equivalence can be
assessed. Exact-value producers initially support deterministic and successfully
published probabilistic data outputs; other producer kinds remain restricted.
Probabilistic recomputation still requires the existing explicit planning policy.

Original `ComputationRecord` values, invocation snapshots, attempts, artifact IDs
and runtime evidence remain unchanged. `current_validity` exposes current revision
coordinates, frozen contracts/captured artifact bindings, original-snapshot freshness
and `ValidityBasis`; a witness-backed current context does not mean the original execution ran again. Witnesses can be
inspected using `continuity_witness(artifact, epoch)`. Returned witnesses are
snapshots, not externally admissible proofs or permissions.

## Execution Restrictions

Human decisions, effects, irreversible operations, observations, unknown work and
probabilistic consumers cannot opt into byte contracts. A strict descendant of a
reused artifact sees its changed continuity epoch and stays stale. Human approval
requires revalidation; side-effect replay remains blocked and irreversible work
requires escalation. Mandatory history behind deterministic proxies also remains
fenced. Reusing a context-valid historical effect record never authorises an action.

One native validity checker serves full plans and operation-local prerequisite
closures, and cross-checks Salsa for every node it visits. Full plans and collection
audit every current output. Capture/publication validate the complete invocation's
artifact closure, including inputs omitted from effective output declarations; targeted
status/assessment validate the requested output and its complete prerequisite closure.
No validity view survives its locked operation. Scoped operations do not implicitly
audit disconnected branches; use full plans/collection for a complete audit. A same-ID continuity change has a typed
`ContextContinuityChanged` cause, subject to existing complete-explanation budgets.
Opt-in Rust clients using exhaustive matches on `InvalidationReason` must handle
this feature-gated variant. Default builds retain their existing enum variants.

## Bound Supported Operation

Equivalence requires a fresh memory authority so mandatory history is tracked from
its first publication. There is no retrofit switch for existing authorities.
`EquivalenceLimits` caps retained witnesses and per-output guard entries. Existing
`LifecycleConfig` resource, record, attempt, identity and payload limits still apply.
Counters use checked unsigned arithmetic; exhaustion fails before publication.

Collection uses the existing `LifecycleConfig.retention` and `collect()` authority.
Current artifacts, immutable full invocation history and pending captured artifact
bindings are roots. Current and captured historical witnesses pin their complete
effective artifact support. A witness does not strongly retain `previous_epoch`;
unreferenced intermediate witnesses and their unreachable metadata may be reclaimed.

With no retention policy, all records and attempts remain retained while explicit
collection can still reclaim unreachable witnesses. With a policy, existing historical
record and terminal-attempt targets apply in addition to required support. These are
retention targets, not permission to discard pinned history.

`collect_with_witness_budget(maximum)` additionally requests a maximum live witness
count. It rejects atomically if required support exceeds that target. Collection
preflights all support, reconstructs the existing Salsa projection using captured C
coordinates and cross-checks native validity before reclamation. G/V/C/M slot floors,
mandatory roles and replay fences are never reclaimed. No collection occurs inside
publication, planning or reconciliation; reaching capacity requires explicit host
collection or a different workload/limit.

`equivalence_statistics()` reports retained witnesses, metadata records, bindings,
guards, logical metadata bytes and reclaimed witness count. Existing lifecycle
statistics include witness and per-record guard capacity usage; their logical bytes
include equivalence metadata. Logical bytes exclude tree/allocator overhead and are
not process RSS. `max_value_bytes` is a per-artifact payload cap; record and witness
counts must also be capped for a bounded workload.

`record()` remains immutable for retained artifacts. Current explanations use current
support, with the same budgets before and after collection. Superseded artifacts
still reject current explanations with `StaleDependency`; collected records return
`UnknownArtifact`. A reclaimed witness query returns `None`. Missing required support
rejects collection with an invariant error. Owned returned copies do not pin authority
history; applications needing a separate audit archive must keep their copies.

Dropping the last owner releases the authority. `close()` prevents further access;
its state remains allocated until owners are dropped. Defaults do not promise bounded
total memory, and resources/output slots retain their floors for the authority lifetime.

Experimental native SQLite encoding and recovery are separately gated behind
`experimental-durable-equivalence` and explicit fresh/open constructors. Ordinary durable
authorities remain strict, and there is no strict-to-equivalence conversion. Comprehensive
crash/fault qualification remains incomplete. See [durable equivalence](durable-equivalence.md)
for codec compatibility, atomic admission and boot-local reconciliation requirements.
The source Python bridge exposes these native contracts. Source LangGraph forwards optional deterministic contracts; model adapters and provider SPI types remain unchanged.

Exact byte comparison and native cross-checking add CPU and mutex work. Long
chains and large equal payloads require workload-specific measurement; no new
throughput or production capacity guarantee is claimed. Source truth, complete
accessible context, correct execution classification and byte-only contracts
remain trusted host responsibilities.

## Demonstration

```sh
cargo run --locked --features dependency-equivalence --example dependency_equivalence
cargo test --locked --features dependency-equivalence
```

The demonstration uses synthetic deterministic byte values, an immutable consumer,
a strict descendant, a human record and an irreversible-operation record. It performs
no external financial operation, model call or automatic recomputation.

The accepted macOS and Linux ARM64 qualification and previous x86_64 strict persistence evidence support source SDK integration. The equivalence-specific native x86_64 fault campaign remains unexecuted and is not a blocker for this integration. Framework integration is complete. Final release/platform qualification remains separately gated; no new provider contract is introduced.

## Reconcile Without Preview

`assess_reuse()` is an optional point-in-time preview. If the host already intends to
attempt reconciliation for a permitted deterministic consumer, call `reconcile_reuse()`
directly. It independently validates current support and eligibility under the mutex;
an earlier successful assessment is never required or trusted as a reservation.

Handle `Ineligible` using a fresh execution-aware plan and invocation capture. It is
not permission to replay work. Capacity, invariant and other errors must not be treated
as successful reuse. `Unchanged` means current history is reusable under the planner;
it never authorises a new external action. Plans perform no reconciliation themselves.

The test-only `native-bench-instrumentation` feature exposes no production capability,
SDK flag or distribution variant. The production-library performance workload in
`examples/native_performance.rs` uses the same synthetic scenario as native tests
without their profiling hooks or reference oracles. See [performance guidance](performance.md)
for measured costs and remaining limits.

## Lending Continuity

A synthetic employment-status change makes eligibility stale. The host reruns that
assessment and publishes identical `eligible` bytes in a new artifact. A deterministic
fee calculation with a valid ExactBytes contract can explicitly reconcile support
without executing again. Its artifact ID, original attempt and invocation remain
immutable. A new witness identifies the current eligibility artifact as support.

A strict descendant sees the fee's changed C and remains stale. Human approval
requires **REVALIDATE**; irreversible funding requires **ESCALATE**. Reusing a
historical action record never authorises a new action. ExactBytes is unavailable
to human, probabilistic, side-effecting, irreversible, observation and unknown consumers.
Successfully published probabilistic data can be an upstream value producer, but
its recomputation still requires explicit planning policy.

| Upstream transition | ArtifactVersion consumer | ExactBytes deterministic consumer |
|---|---|---|
| No context change | Reusable if execution prerequisites permit | Reusable if execution prerequisites permit |
| Stale, awaiting recomputation | Stale | Ineligible until upstream successfully completes |
| Recomputed, identical bytes, unchanged mandatory history | Stale | Explicit reconciliation eligible |
| Recomputed, changed bytes | Stale | Ineligible; value revision changed |
| Mandatory control add/remove or version ABA | Stale | Ineligible; mandatory guard history changed |
| Supporting witness changes | Strict descendant stale | Reassess current complete support; no automatic reconciliation |
| Captured context changes during execution | Late publication rejected | Late publication rejected even if bytes match |

Context validity and execution-aware reuse eligibility remain separate. A valid
context with blocked or unknown prerequisites does not imply reusable work.
Mandatory control changes propagate through strict and exact edges across multiple
intermediate computations, even when those computations skip both sides of an ABA
transition. This follows affected dependency paths, without global invalidation.

See [interactive native benchmarks](https://co2.bhanuj.ai/benchmarks#dependency-equivalence) and the [Rust-backed browser simulation](https://co2.bhanuj.ai/playground) for measured examples.

See [framework integration](framework-equivalence.md) for explicit host reconciliation and checkpoint boundaries.
