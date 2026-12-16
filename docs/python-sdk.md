# Python SDK

[06 — Reference](reference.md) · [Complete signatures, models and errors](api-reference.md)

Use the SDK to publish results safely against changing input versions. Start with [installation](installation.md) and the [lending quickstart](quickstart.md); this page describes ownership, threads and native interoperability.

The `co2` Python package wraps the Rust `co2-core` authority through PyO3. Python translates values to immutable dataclasses and enums; it does not implement tracking, invalidation, dependency selection or planning. There is no public package publication.

## Requirements & Local Installation

- Standard GIL-enabled **CPython 3.11–3.14**; macOS Apple Silicon, native Linux ARM64 and native Linux x86_64 were tested on the documented hosts; see the exact [matrix](capabilities.md). Other configurations and Python implementations, including free-threaded CPython and PyPy, have not been validated. No stable `abi3` wheel is claimed; build a wheel for each interpreter/architecture.
- Rust/Cargo 1.95 or newer, a working native toolchain, Python development headers/libraries and Maturin 1.10.2. First-time builds require access to the pinned Cargo crates and Maturin.

From the repository root:

```sh
python3 -m venv .venv
. .venv/bin/activate
python -m pip install maturin==1.10.2
maturin develop --locked
python -m unittest discover -s python_tests -v
python examples/lending.py
```

`maturin develop` installs into the active environment. Alternatively, `python tools/build_release.py --variant base --interpreter python --out wheels/base` produces a local wheel; install the exact compatible file printed by the builder. A source distribution can be built with `maturin sdist`. Native dependencies are exactly locked; the binding uses pinned PyO3 0.29.0; `bindings/python/Cargo.lock` independently locks the native bridge. The public distribution is installed with `python -m pip install context-coherence`; use `import co2`.

## Capture and publish result

```python
from co2 import Coherence, ExecutionKind, PlanAction

core = Coherence()
core.register_resource("customer-status", "v1")
core.begin("attempt-1", "eligibility", resources=["customer-status"],
           execution=ExecutionKind.DETERMINISTIC)
core.complete("attempt-1", "eligibility-1", b"eligible")
core.register_resource("customer-status", "v2")
step = core.plan().steps[0]
assert step.action is PlanAction.RECOMPUTE
print(step.validity, step.reasons, step.causes)
```

The host must supply all accessible inputs, source versions in authoritative order, and an accurate execution classification. Resource data is host-owned and must match the version it registered. Co2 cannot detect invisible changes or validate a trusted developer's declaration. Plans are point-in-time results, not authorization or execution.

`begin` defaults to `DependencyStrategy.INVOCATION_LEVEL` and `ExecutionKind.UNKNOWN`; unknown execution blocks even when current. `begin(..., strategy=..., execution=...)` supports all Rust strategy and execution kinds. For structured output, pass `OutputSubmission` values to `complete_outputs` with `Declaration(DeclarationSource.DEVELOPER, ...)` only when trusted host code can assert completeness; LLM declarations and missing or contradicted declarations retain conservative fallback.

`context(attempt)` provides scoped resource observations and artifact reads, but cannot isolate ambient host access. Ordinary runtime tracking reports `RUNTIME_OBSERVED_FALLBACK` and retains the full captured set.

`record` returns immutable historical `ComputationRecord` values, including the invocation, artifact bytes and provenance. `artifact_status` reports `CurrentArtifactStatus` or `SupersededArtifactStatus`; it is separate from plan eligibility. `plan(PlanPolicy(allow_probabilistic_recomputation=True))` may classify stale probabilistic work as `RECOMPUTE`; the default is `False`. Side-effect replay is blocked, stale irreversible operations escalate, and stale human decisions require revalidation. Each `PlanStep` carries `execution`, `validity`, `action`, `assurance`, ordered `reasons`, and `causes` with artifact and computation paths. See [architecture](../ARCHITECTURE.md).

The public module exports typed dataclasses, enum values and the `ResourceRef`/`ArtifactRef` and `ResourceDependency`/`ArtifactDependency` unions. Artifact contents are `bytes`; observations carry string identity and version plus the Rust authority's generation. Data returned by the SDK is a snapshot and is not linked to future state changes. `py.typed` marks the package as typed. Detailed method annotations and docstrings are in [the Python API](../python/co2/_api.py) and [models](../python/co2/_models.py).

## Errors, Ownership & Threads

Every Rust domain error maps to a distinct subclass of `Co2Error`, including `StaleDependencyError`, `DuplicateAttemptError`, `CycleError` and `DependencyNotAccessibleError`. The error message retains the Rust domain details; invalid Python argument types instead raise `TypeError` or `ValueError`. A rejected ordinary registration leaves the attempt reserved, as in Rust. The separate evidence-required path groups admission reasons in `EvidenceAdmissionError` and closes a correctly bound failed admission; it cannot downgrade to ordinary registration.

Every `Coherence()` owns an independent Rust authority. Assignment and `copy.copy()` share it; `copy.deepcopy()` is unsupported. Contexts/provider handles retain the same authority.

Explicit `close()` invalidates all such references and releases durable ownership even while they remain alive. Without close, lifetime follows the last reference. Instances are process-affine; inherited calls reject before authority locks.

Default instances remain in-memory; optional durable create/open, reconciliation, labelled history and typed storage/fault exceptions use the same Rust core. See the [durable guide](durable-authorities.md) for supported builds/platforms and storage ownership. External execution/cancellation and framework restoration remain host-owned.

For ordinary GIL-enabled CPython, PyO3 converts Python arguments under the GIL, releases it with `Python::detach` during each Rust authority operation, and reacquires it to construct Python values. Calls sharing an instance are still serialized by the Rust authority's mutex; separate instances can progress independently. Python object conversion and caller code still run under the GIL.

The extension does not opt into free-threaded CPython; forced GIL-disabled mode is unsupported and untested. No Python callback runs within a detached core operation. Thread tests exercise shared update/commit and duplicate-commit races but do not establish distributed, external-resource or scheduling guarantees.

## Development Installation

```sh
cargo test --locked
cargo build --locked --example python_sdk_parity
CO2_PARITY_BIN="$PWD/target/debug/examples/python_sdk_parity" python -m unittest discover -s python_tests -v
# Type-checking the optional adapter fixture in python_tests requires the LangGraph extra.
python -m pip install langgraph==1.2.24
python -m mypy --strict python/co2/__init__.py python/co2/_api.py python/co2/_models.py python/co2/integrations/wasmtime.py python_tests examples/lending.py  # mypy==1.19.1
```

Without `CO2_PARITY_BIN`, the cross-language fixture is reported as skipped; other Python tests still run. CI builds the fixture and sets the variable. A local CI-equivalent check also runs `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, and the corresponding commands with `--manifest-path bindings/python/Cargo.toml`.

## Use Local Provider

The [Wasmtime admission guide](atomic-evidence-admission.md) describes `co2.integrations.wasmtime`, installed with the separate `wasmtime-reference` extra. Successful native-broker evidence can produce `SCOPED_RUNTIME_ENFORCED` and immutable `provenance.evidence`; ordinary runtime observation remains unchanged. This narrow locally trusted profile is not arbitrary Python/agent isolation. The optional evidence metadata field defaults to `None` for records without admitted scoped evidence. Rebuild the native extension after updating source.

## Provider SPI 1.0

The [provider development guide](provider-development.md) documents `co2.runtime`, opaque native installation/evidence handles and SPI 1.0. Runtime providers require explicit native build features; the base SDK includes none. Wasmtime's existing consumer facade is retained through the SPI, while a separate expression provider works without Wasmtime. The `wasmtime-reference` extra installs the Python runtime only; use the guide's Maturin feature commands when rebuilding. Existing framework adapter behavior and ordinary runtime fallback are unchanged.

## Lifecycle Configuration

`Coherence(config: LifecycleConfig | None = None)`, `new_identity(kind)`, `discard_identity(kind, id)`, `abandon(attempt)`, `collect()` and `lifecycle_statistics()` are typed native-authority operations. See the [complete lifecycle guide](lifecycle-management.md) for identity requirements, capacity fields, state ownership and statistics. Default construction remains unlimited with collection disabled. A caller-held record/handle is an independent retained object; dropping Core history does not release it. Capacity/identity/abandonment errors include `CapacityExceededError`, `InvalidIdentityError` and `AbandonedAttemptError`.

## Reserve Bundles and Inspect Actions

Use `new_identities(kinds)` for atomic typed reservations, `plan_actions(policy)` for dispositions without eagerly expanded causal paths, and `explain_artifact(id, policy)` for a complete current-output explanation. Existing individual identities remain available. Detailed planning uses an explicit default explanation budget; oversized calls raise a typed error without returning partial causes. See [contracts and examples](planning-and-identities.md).

See [public contracts](public-api.md), [supported configurations](capabilities.md) and [executable examples](examples.md).

For distributable native-feature builds, use [distinct local-version variants](installation.md); editable development flags do not define release wheel identity.

## Configure Dependency Equivalence

v0.2.0 exposes supported opt-in memory and experimental durable equivalence.
Published v0.1.1 wheels do not contain these entrypoints. Use a matching candidate
wheel or rebuild from the reviewed Python/Rust sources; 0.2.0 is not published yet. Ordinary `Coherence()`, `create_durable()`
and `open_durable()` retain strict semantics.

The base bridge compiles memory equivalence without SQLite or a runtime provider.
The existing optional `persistence` build also forwards native experimental durable
support. No extra distribution identity or Python dependency is introduced. Existing
native feature wheels retain their distinct local versions. Memory SDK code targets
standard CPython 3.11–3.14; durable operations retain standard GIL-enabled CPython 3.14
and the existing qualified local-filesystem requirements.

```sh
# Base source SDK, without SQLite or runtime providers:
maturin develop --locked
# Optional durable source SDK:
maturin develop --locked --features persistence
```

```python
from co2 import (
    Coherence, DependencySemantics, ExecutionKind, LifecycleConfig,
    RetentionPolicy, TrustedOutputContract,
)

core = Coherence.with_dependency_equivalence(
    LifecycleConfig(retention=RetentionPolicy())
)
core.register_resource("customer", "v1")
core.register_mandatory_resource("decoder", "v1")
core.begin("a1", "assessment", resources=["customer"],
           execution=ExecutionKind.DETERMINISTIC)
core.complete("a1", "assessment-1", b"eligible")
core.begin_contracted(
    "b1", "recommendation", resources=["decoder"], artifacts=["assessment-1"],
    execution=ExecutionKind.DETERMINISTIC,
    contracts=[TrustedOutputContract(
        artifact_inputs=(("assessment-1", DependencySemantics.EXACT_BYTES),),
        mandatory_controls=("decoder",),
    )],
)
core.complete("b1", "recommendation-1", b"recommend")
core.register_resource("customer", "v2")
core.begin("a2", "assessment", resources=["customer"],
           execution=ExecutionKind.DETERMINISTIC)
core.complete("a2", "assessment-2", b"eligible")
outcome = core.reconcile_reuse("recommendation-1")
current = core.current_validity("recommendation-1")
core.close()
```

`begin_contracted` requires an explicit execution classification; Rust rejects
contracts for non-deterministic consumers. `ArtifactVersion` is represented by
`DependencySemantics.ARTIFACT_VERSION`; omitted artifact modes remain strict.
`EXACT_BYTES` is a trusted host assertion about the consumer's inputs. It does not
infer completeness, isolate Python code, extend human approvals or authorize effects.
Version the consumer implementation, decoder and configuration through mandatory
controls registered before capture. All accessible inputs still participate in atomic
publication validation, including inputs omitted by structured declarations.

| API | Result or purpose |
|---|---|
| `with_dependency_equivalence(config, limits=EquivalenceLimits())` | Fresh isolated memory authority |
| `register_mandatory_resource(id, version)` | Persistent mandatory control role |
| `begin_contracted(..., execution=..., contracts=...)` | Frozen per-output contracts and complete invocation capture |
| `assess_reuse(id)` | Context validity, execution action and eligibility; observational snapshot |
| `reconcile_reuse(id)` | Explicit atomic revalidation; unchanged or new immutable witness |
| `current_validity(id)` | G/V/C/M, basis, original bindings, effective support and current status |
| `continuity_witness(id, epoch)` | Retained witness or `None` for missing/collected optional history |
| `equivalence_statistics()` | Logical retained metadata, guard/binding and witness counts |
| `collect_with_witness_budget(maximum)` | Collect unreachable history; required support stays pinned |

All returned models are frozen dataclasses with immutable bytes/tuples. Snapshots
remain readable after collection or closure but do not pin native history. Contracts
normalize input sequences to tuples; Rust owns the captured copy. Coordinates and
witnesses are inspection values, not admission tokens. `CurrentValidity` separates
immutable original capture from current support. `ContextContinuityChanged` explains
strict descendants invalidated when the supporting context advances under an unchanged
artifact identity.

Direct reconciliation needs no prior assessment. An assessment can become stale at
any time; reconciliation always validates again in Rust. No planning or read API
reconciles automatically. `ReuseAssessment.context_validity` alone does not establish
execution-aware eligibility: inspect `.action` and `.eligibility` too.

`EquivalenceError` groups `EquivalenceDisabledError`, `InvalidContractError`,
`UnsupportedEquivalenceLifecycleError` and `ReuseIneligibleError`. The latter carries
`.reason: ReuseRejection`. Nested native failures retain their existing precise
exceptions, including stale inputs, unknown artifacts, capacity, ownership and storage
errors. Invalid Python types/ranges raise `TypeError`, `ValueError` or `OverflowError`.

Existing `Python::detach`, native mutex, process affinity and Arc ownership conventions
apply to every new operation. Python performs argument/snapshot/exception conversion;
Rust performs validation, revisions, planning, publication and collection. No Python
callback executes under a native authority lock. Provider evidence retains its original
assurance and metadata; a continuity witness does not become execution evidence.

Run the extended synthetic example with `python examples/lending.py --equivalence`.
For durable recovery, create an owner-controlled directory and pass a fresh database
path: `python examples/lending.py --durable ./owned-state/authority.db`. It prints actual
host execution counts, equal-byte reuse, a strict branch, mandatory-control rejection,
human revalidation, irreversible escalation, witness collection and explicit recovery.
See [durable operation and storage contracts](durable-equivalence.md).

Python snapshot conversion follows native commitment. If an unexpected Python
allocation/conversion failure prevents delivery after successful reconciliation or
publication, native state can already be committed. Inspect current validity, witnesses
or retained history before retrying; do not infer rollback or repeat external work
from a Python transport error. An explicit reconciliation retry still revalidates and
returns unchanged when the current artifact is already reusable.

## Integrate Framework Consumers

Use [explicit framework equivalence](framework-equivalence.md) for LangGraph contract forwarding and application-owned deterministic consumers of model SDK outputs. Inject the same authority; no adapter can override native readiness, execution restrictions or witness support.
