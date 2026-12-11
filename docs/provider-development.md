# Develop reviewed runtime providers

[06 — Reference](reference.md) · [04 — Build](examples.md)

A deterministic business rule may be granted three inputs while reading only two. Without independently validated mediation, an ordinary runtime observation must conservatively depend on all three. Use a reviewed provider only when that narrower bounded execution contract is needed and the authority owner can trust and validate its implementation. Most applications can start with invocation-level or accurate developer-declared dependencies.

Co2 exposes **Runtime Enforcement Provider SPI 1.0**, a native Rust source-level extension interface, with a provider-neutral Python consumer facade. Wasmtime is an optional reference implementation. The independent reference is a separately implemented bounded expression language, not a dependency-manifest mock.

## Components and Boundaries

| Component | Responsibility |
| --- | --- |
| [provider-spi](../crates/provider-spi/src/lib.rs) | Versioned provider identity, profile, source snapshot, execution intent, broker and completion contracts. No Core, Python, WebAssembly or OS sandbox types/dependencies. |
| [provider-host](../crates/provider-host/src/lib.rs) | Privileged owner installation/review, enrollment, immutable intent construction, broker lifecycle, verification and handoff to admission. Execution is explicitly invoked by the application. No scheduler. |
| [Core admission](../src/provider_admission.rs) | Authority identity, generations, complete captured snapshots, mandatory controls, admission preflight, artifact/evidence/edge publication and replay fencing. No runtime execution or provider selection. |
| [generic native bridge](../bindings/python/src/provider_bridge.rs) | Typed Python/Rust transport of opaque installation, run and evidence handles. No provider-specific dispatch or runtime configuration. |
| [native installer catalog](../bindings/python/src/provider_catalog.rs) | Owner-reviewed, compiled native factories and profile whitelists. Deliberately outside generic admission. No Python callback or manifest installer. |
| [Wasmtime provider](../providers/wasmtime/src/lib.rs) | Optional runtime configuration, i64 codec and actual Wasm execution. Depends on SPI and pinned PyO3, not Core/host. |
| [Expression provider](../providers/bounded-expression/src/lib.rs) | Independent bounded parser/interpreter. Depends only on SPI; no Wasmtime, Python, Core or host dependency. |

Provider workload bytes and execution-stage labels are provider-defined bounded data. Runtime limits/codecs belong to implementations and exact owner-reviewed profile specifications.

## Version and Compatibility Contract

`SPI_VERSION` is **1.0**. Rust types and traits have `V1` suffixes; the Python facade exports `co2.runtime.SPI_VERSION == (1, 0)`. This initial host rejects other major **and minor** versions with `UnsupportedSpiVersion`; no implicit downgrade or forward compatibility is inferred. Future additive-version negotiation requires an explicit implementation change. Breaking semantics require a new major contract/type family; v1 is not silently reinterpreted.

These are matched Rust source contracts, not a stable Rust/C ABI, RPC format, serialized evidence or hot-loadable Python plugin protocol. The local crate package versions are `0.1.1`; these source contracts are not published Rust crates. Recompile native providers/SDK together. Provider implementation and profile versions must change when their behavior/boundary changes, and owner review must cover the deployed code. Re-enrollment advances the authority generation even for equal labels, invalidating old scoped outputs conservatively.

The Wasmtime facade uses opaque native implementation handles. `native-local-admission` remains a compatibility feature alias for Core's `provider-admission`; the hidden authority port is privileged implementation detail, not the provider SPI. Provider implementations import only `co2-provider-spi`, never the Core's hidden start/read/seal port.

## Building and Running

Base SDK builds include **no runtime providers by default**. A base wheel needs no Wasmtime installation. The existing `wasmtime-reference` Python extra installs the runtime package; extras do not turn on native Cargo features. Native features and optional Python runtime packages must both match.

```sh
# Existing Rust/Cargo, standard CPython and Maturin prerequisites still apply.
python -m pip install maturin==1.10.2
maturin develop --locked                         # base SDK, no runtime providers

# Independent provider only: no Wasmtime package needed.
maturin develop --locked --features expression-provider

# Both reference implementations and their contract tests.
python -m pip install wasmtime==51.0.0
maturin develop --locked --features reference-providers
python -m unittest discover -s provider_tests -v
python -m unittest discover -s wasmtime_tests -v
python examples/provider_substitution.py

cargo test --locked --features provider-admission
cargo test --locked --manifest-path crates/provider-host/Cargo.toml
cargo test --locked --manifest-path providers/bounded-expression/Cargo.toml
```

The narrower `wasmtime-provider` native feature enables only Wasmtime. `available_provider_implementations()` lists compiled factories, not successfully validated/enrolled runtimes. Wasmtime's factory additionally checks the installed runtime pin. Base imports and ordinary Coherence operations do not import it. See the [configuration matrix](capabilities.md) for exercised macOS ARM64 and native Linux ARM64/x86_64 configurations; package version declarations alone are not qualification. The Wasmtime Rust implementation uses an initialized Python runtime; the expression implementation does not.

## Execute a selective-dependency example

```python
from co2 import Coherence, PlanAction
from co2.runtime import ProviderAuthority, ResourceSnapshot
from co2.integrations.bounded_expression import expression_installation, PROFILE

core = Coherence()
for resource in ("a", "b", "unread"):
    core.register_resource(resource, "v1")
owner = ProviderAuthority(core)
provider = owner.enroll(expression_installation(), "expression",
    configuration_version="deployment1", profiles=[PROFILE])
run = provider.prepare("sum", b"(add (read 0) (mul (const 2) (read 1)))",
    profile=PROFILE, resources=(ResourceSnapshot("a", "v1", b"7"),
    ResourceSnapshot("b", "v1", b"4"), ResourceSnapshot("unread", "v1", b"90")))
evidence = provider.execute(run)
record = owner.admit(run, evidence)
assert record.artifact.value == b"15"
core.register_resource("unread", "v2")
assert core.plan().steps[0].action is PlanAction.REUSE
```

The same authority can enroll both implementations; each run uses its provider's opaque workload bytes and codecs. SPI substitution does not mean identical programs or encodings work across runtimes. Conversion between artifact codecs must be explicit host work with provenance. No semantic equivalence of arbitrary outputs is inferred.

## Implement a provider

1. Define and independently validate a narrow execution boundary before installation. Identify every semantic input, initialization/teardown path, ambient channel, limit and residual assumption. A Rust trait implementation, descriptor, signature or review-reference string does not prove complete mediation.
2. Implement `RuntimeEnforcementProviderV1`: `identity`, proposed `profiles`, `validate`, and `execute`. `ExecutionIntentV1` binds SPI/implementation/profile/enrollment, computation/attempt/execution/artifact, workload and grant identities. It contains no raw input values. Deliver semantic inputs to the untrusted workload only through `DependencyBrokerV1.read`. Do not expose attempt IDs, versions, metadata, retained buffers or ambient host state as untracked workload inputs. Workload and ordered grant mapping are mandatory inputs; the owner binds runtime configuration into the reviewed profile/version.
3. Return only `ExecutionOutputV1` bytes after successful bounded completion. There is no dependency-list, completeness, assurance or signature field. Fail on unsupported profiles/workload features, access denial, malformed input, limits or incomplete execution. Join all work before returning. Broker reads are captured by the authority before delivery; implementations cannot upload a replacement trace.
4. In **separate privileged installer code**, construct `ProfileReviewV1` for the exact profile ID/version/boundary/limits after reviewing executable mediation evidence. `ReviewedInstallationV1::install` checks these against the offered specifications and supported SPI version. Do not auto-approve advertised profiles or treat their claims as validation. The reference catalog whitelists independently specified boundaries and limits; it is tied to the reviewed compiled implementation, not a caller-selected Python module.
5. The authority owner enrolls this reviewed installation, deployment version and selected profile IDs. A third-party native implementation can use the same Rust host API without changing Core. For the Python SDK, add a reviewed native factory/build feature to the **installer catalog**, rebuild, and return the existing opaque installation type. Do not add provider-specific code to generic admission or accept arbitrary Python callables.
6. Add conformance and adversarial tests using actual execution: unknown access, ambient-channel denial, init/teardown, branches, limits, output/source binding, late/ABA updates, profile/enrollment changes, replay and failures. Never approve a mock that merely returns an invented manifest. If completeness is not independently established, leave the implementation unapproved and use ordinary full-context runtime observation.

Constructing a Rust `ReviewedInstallationV1` is explicitly a **trusted authority-owner/native installer operation**. It is not a safe authorization API for arbitrary code in the same process. The constructor's strings and type conformance do not supply independent assurance. Code review/validation establishes the mediation contract; runtime execution and broker capture supply the execution-bound observations. A malicious installer/provider can violate that contract. Ordinary Python consumers have no installation/evidence constructors, callback registration, finish/seal or manifest-verification methods. A dictionary, signature or `verified=True` cannot create native verified evidence.

## Verification and Atomic Admission

The generic host owns the versioned verification contract: a successful provider execution, immutable authority intent, authority-captured observations, output and closed broker become an opaque `VerifiedExecutionV1`. The provider cannot construct that type or choose an assurance. Provider errors/panics close the attempt. A denied/stale broker read poisons verification even if the provider suppresses its error. The broker gate closes and joins in-flight reads before sealing; retained brokers cannot deliver more input afterward. The same core lock still governs admission, not guest execution or Python callbacks.

Admission retains the [rules](atomic-evidence-admission.md): exact authority/provider/enrollment/profile/attempt/execution/artifact binding; full captured-snapshot validation including unread inputs; graph/generation checks; atomic artifact/evidence/edge publication and replay-fence consumption. Post-publication dependencies are consumed inputs plus mandatory workload/profile/provider controls. No provider-supplied assurance selector is accepted. `ScopedRuntimeEnforced` remains the authority's fixed classification for this approved local mediated boundary.

Workload identity includes implementation/profile specifications, **selected enrollment**, opaque workload bytes and ordered grant identities. Switching two enrollments of the same implementation invalidates the old selection. Core compares full framed identity bytes privately and allocates an opaque monotonic revision, avoiding hash-collision correctness assumptions and raw workload contents in public resource versions. It does not interpret or execute that identity.

Revocation/re-enrollment/profile changes invalidate prior assurance eligibility. Failed correctly bound admission closes the attempt; retry requires new identities. Mismatched evidence does not poison the legitimate target. New administrative facades do not reconstruct an execution registry from Core or guess a runtime; unsupported recovery is rejected. Ordinary runtime observations still record `RuntimeObservedFallback`. Unsupported/unverified SPI boundaries fail closed; an evidence-required attempt cannot silently downgrade to ordinary registration.

## Compare independent reference behavior

Wasmtime uses the broker-only scalar profile, pinned runtime and i64 encoding. Its configuration and Python adapter live in its provider crate. The expression provider parses a closed prefix grammar: `const`, `read`, `add`, `mul`, `if-positive`. It has no host `eval`/`exec`, filesystem, environment, network or arbitrary-call operations. Workloads are <=4096 bytes, ASTs <=256 nodes/depth32, arithmetic is checked i64, input/output decimal text is bounded to 32/20 bytes. Evaluation visits only the chosen branch and obtains each resource through the generic broker, labelled `evaluate`. That is a language-level mediated boundary, not arbitrary host-code isolation.

The [substitution example](../examples/provider_substitution.py) executes both providers through one Co2 authority: **8 actual executions and 8 published artifacts**. Each provider reads two of three grants, reuses after an unread update, recomputes after consumed/condition updates, and replaces its branch dependency set. The expression output is two bytes (`15`), while Wasmtime returns eight-byte i64 data. The example asserts actual Co2 dispositions and execution counts.

## Retain trust and compatibility limits

The host owner, installer, provider/runtime, broker/verifier, OS and source byte/version protocol remain trusted. The SPI does not make arbitrary native plugins safe or certify their complete mediation. Unreported source/provider/configuration changes remain invisible; notify the authority before relying on plans. External model-provider state remains excluded. Assurance concerns dependency completeness within the approved boundary, not task correctness or semantic equivalence.

Native providers currently use a compiled owner-reviewed installer catalog and require rebuilding that catalog/binding; there is no dynamic binary ABI or ordinary Python-provider implementation API. Removing Wasmtime requires only provider-specific build/catalog wiring changes or disabling its feature, not Core, SPI or generic host changes. The standalone Rust host/expression build demonstrates the latter directly. Wasmtime still depends on initialized Python/PyO3 and its pinned optional runtime inside its own crate.

The scoped lifecycle still publishes one default artifact per attempt. Default history retention is unlimited; use explicit bounded lifecycle configuration and safe collection (see [guide](lifecycle-management.md)). Fuel/language limits do not bound all host memory, compilation, blocking callbacks, scheduling or native runtime faults.

Default memory atomicity covers cooperative in-process calls. Optional [durable authorities](durable-authorities.md) add owned recovery and reconciliation. Stored enrollment metadata never restores live trust: owners must re-enroll through reviewed installations or explicitly revoke.

Inherited/closed authority access is rejected before runtime hooks. Remote attestation, distributed execution, infrastructure ownership and automatic execution remain excluded.
