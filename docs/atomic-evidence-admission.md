# Admit execution-bound evidence

[06 — Reference](reference.md) · [04 — Build](examples.md) · [Provider SPI 1.0](provider-development.md)

A deterministic rule may receive three versioned inputs but read only two. A host assertion can declare that subset; ordinary intercepted reads cannot prove that other channels were unavailable. Reviewed runtime providers establish a narrower mediated execution boundary, letting Co2 track consumed inputs without trusting a guest-generated dependency list.

Use this path only with an independently validated native installation and explicit authority-owner enrollment. Invocation-level and trusted structured workflows can use the ordinary SDK directly. Co2 owns final admission; it does not own runtime infrastructure or application scheduling.

## Install and execute

Follow the [native installation variants](installation.md) for a distributable Wasmtime or reference wheel. For local development in an active virtual environment:

```sh
python -m pip install maturin==1.10.2 wasmtime==51.0.0
maturin develop --locked --features wasmtime-provider
python examples/wasmtime_selective.py
```

This is an optional runtime, separate from the base SDK. See the [platform matrix](capabilities.md). The equivalent [provider-neutral expression example](provider-development.md#execute-a-selective-dependency-example) needs no Wasmtime package.

```python
import wasmtime
from co2 import Coherence, PlanAction
from co2.integrations.wasmtime import WasmtimeAuthority, VersionedInteger

core = Coherence()
for name in ("a", "b", "unread"):
    core.register_resource(name, "v1")
owner = WasmtimeAuthority(core)
provider = owner.enroll("local", configuration_version="deployment-v1")
module = bytes(wasmtime.wat2wasm('''(module
  (import "input" "read" (func $r (param i32) (result i64)))
  (func (export "run") (result i64)
    i32.const 0 call $r i32.const 1 call $r i64.add))'''))
run = provider.prepare("sum", module, resources=(
    VersionedInteger("a", "v1", 7), VersionedInteger("b", "v1", 4),
    VersionedInteger("unread", "v1", 90),
))
evidence = provider.execute(run)
record = owner.admit(run, evidence)
core.register_resource("unread", "v2")
assert core.plan().steps[0].action is PlanAction.REUSE
core.close()
```

Enrollment is an owner/admin operation. `prepare` fixes workload, profile, ordered grants and unique attempt/execution/artifact identities; missing identities are authority-issued reservations, not reusable UUID labels. The host supplies immutable bytes matching reported versions. The authority validates those versions against its observations, not an external source system. Wasmtime resources precede artifact handles; upstream artifacts must match the profile's eight-byte input codec.

The host explicitly invokes `execute` and then `admit`. The result stores full invocation provenance and scoped evidence. `configure` reports intended workload/profile/grant-mapping changes before consulting a plan; `prepare` also binds its actual selection. Unreported changes remain invisible.

## Verification boundary

1. Independently reviewed native installations enter through the [provider-neutral SPI and host](provider-development.md), with compiled owner-reviewed factory wiring for Python. Ordinary SDK callers cannot install arbitrary Python providers, verifier callbacks or manifests.
2. Preparation captures all immutable granted inputs and mandatory controls in the authority and marks the attempt evidence-required under the same lock as capture. The intent binds authority, provider/enrollment/profile, workload, computation, attempt, execution, artifact and ordered grant identities.
3. The Provider Host invokes the reviewed implementation outside the authority mutex. Wasmtime uses its compiled-in embedding; the expression provider uses a separate closed interpreter. Runtime-specific configuration stays outside Core.
4. The trusted broker authorizes handles, checks current dependency validity and records phase/reference before delivering captured bytes. Initialization/discarded/repeated reads are included. Guests cannot upload replacement traces. A denied/stale read latches failure even if provider code catches the error.
5. After successful bounded completion the host closes the broker, joins in-flight reads, validates the output and seals an opaque verified execution. Retained brokers cannot deliver inputs afterward. The provider returns bytes, not an assurance selector or dependency manifest.
6. Core atomically validates the stored bindings and complete snapshot, then publishes the artifact, immutable evidence/provenance, effective graph edges and replay fence. Python metadata objects are historical views, not verification credentials.

Opaque handles alone do not establish mediation. The independently reviewed implementation, trusted host/broker/verifier, runtime, OS, source byte/version protocol and authority owner remain trusted. Arbitrary malicious native/Python host code, monkeypatching of trusted runtime code, compromised installers/providers and administrator attacks are outside the cooperative local guarantee. No in-process tenant authentication, remote attestation or arbitrary host-code isolation is implied.

## Interpret scoped assurance

`DependencyAssurance.SCOPED_RUNTIME_ENFORCED` means complete resource-input mediation **within the approved local execution profile**. Effective dependencies after publication are consumed inputs **plus mandatory workload, profile and provider controls**. It does not cover surrounding host code, external model-provider state, source truth, task correctness or semantic equivalence.

Admission still checks the **entire captured grant set**, including unread inputs. A change to any captured input during execution rejects the result. After successful admission, an unread input change can permit reuse if every consumed dependency and mandatory control is unchanged. Under a trusted deterministic guest contract, unchanged consumed values and controls preserve the read path.

Enrollment/profile/configuration changes and revocation conservatively invalidate old outputs. Workload binding includes exact reviewed implementation/profile specifications, selected enrollment, workload bytes and ordered grant identities. Core compares framed identity bytes and allocates a monotonic revision rather than relying on hash equality as its correctness boundary. Reserved `\0co2-control:` resources cannot be overwritten by ordinary registration. Providers do not choose their own assurance.

Ordinary `RUNTIME_ENFORCED` requests through `ScopedContext` remain `RUNTIME_OBSERVED_FALLBACK` with the full captured set. Unsupported or unverified native boundaries fail closed. Evidence-required attempts cannot downgrade to `complete`, `complete_outputs` or ordinary scoped reads.

## Bound Wasmtime profile

`co2-local-broker-i64/2` and `/2-tight` permit only `input.read(i32)->i64` and `run()->i64`, with no WASI, linear memory, tables, host-reference grants, shared memory, components or ambient I/O. Input/output values are signed little-endian i64. Modules are at most 16 KiB, Wasm stack at most 64 KiB, with fuel limits 10,000/8,000. Each execution uses a fresh engine/store/instance. The [embedding](../providers/wasmtime/src/runner.py) specifies disabled proposals and NaN canonicalization; the profile version binds its implementation boundary and target.

Fuel/stack limits do not bound compilation, all host memory, blocking callbacks, scheduling or native vulnerabilities. Only the reviewed pinned runtime/profile configuration is accepted. This is neither a supply-chain attestation nor a general WebAssembly application platform. The [independent expression profile](provider-development.md#compare-independent-reference-behavior) uses different language limits and decimal codecs through the same generic admission boundary.

## Admission failures

| Outcome | State and retry rule |
| --- | --- |
| Ordinary SDK completion rejects | No artifact; pending ordinary attempt remains available to correct or abandon. |
| Evidence-required work uses ordinary completion/reads | Reject with evidence-required failure; no downgrade or fabricated assurance. Legitimate provider execution may still proceed. |
| Preparation rejects source/profile/identity | No executable run returned. A reported workload change can still invalidate older outputs before a later preparation check fails. |
| Duplicate execution start or pre-start revocation | No second execution; pre-start rejection does not poison a legitimate concurrent execution. |
| Execution traps/fails, broker failure, invalid output or caught provider unwind | Fence the failed run; no admissible evidence or artifact. Retry needs fresh attempt/execution identities. Native abort is outside recoverable handling. |
| Mismatched/fabricated/foreign evidence | Reject without poisoning the legitimate target. Exact native bindings are required. |
| Correctly bound admission fails snapshot/graph/generation preflight | No artifact, published evidence or edges. Attempt closes as failed; evidence cannot be replayed. |
| Concurrent duplicate admission | One success; later admission returns replay failure. |
| Source/control changes after success | Normal effective-dependency invalidation; historical record/evidence remains immutable. |

`EvidenceAdmissionError` carries deterministic reasons including `UnknownProvider`, `RevokedProvider`, `EnrollmentChanged`, `UnsupportedProfile`, `InvalidEvidence`, `EvidenceRequired`, `AttemptFailed` and `Replay`. Stale snapshots and duplicate artifacts retain their own typed domain exceptions. Profile/runtime/argument failures may originate before admission. Failure-fencing errors are surfaced, not hidden behind the execution error. Retain the original diagnostic; historical attempt labels do not prove an external outcome.

One authority mutex covers full preflight and publication. Execution/callbacks occur outside that lock; broker reads take individual locks. Rust operations detach from the Python GIL, but shared authority calls serialize. Recoverable preflight failures publish nothing; memory-mode atomicity is not process-crash rollback or recovery from allocation failure/native panic. Durable mode uses the same [transaction/fault driver](durable-authorities.md), not a separate provider persistence path.

## Example outcome

The executable Wasmtime example asserts actual Co2 artifacts and plans:

- Three grants/two reads: successful admission captures all inputs plus three controls; only consumed inputs plus controls remain effective.
- An unread update after publication reuses the sum without executing again; a consumed update requires a new attempt and increases its execution count.
- A changed branch condition invalidates and replaces the observed dependency set; changes to a previously read but no longer consumed branch can permit reuse.
- Workload, profile and provider changes invalidate outputs independently.
- Consumed, unread and A→B→A changes before publication reject stale admissions without publishing artifacts.

The substitution example executes both actual providers four times each and publishes eight artifacts. Tests cover broker/profile denial, replay, output/cross-attempt/cross-authority substitution, concurrent admission, revocation, equal-byte replacements and full-snapshot races. These are deterministic correctness observations, not throughput, general isolation or live-model measurements.

## Retain lifecycle and recovery limits

Scoped admission publishes one default artifact per execution; ordinary structured publication supports multiple outputs. Default history is unlimited; use [explicit collection and capacities](lifecycle-management.md). Caller-held handles and external runtime allocations are outside Core's retained-state bounds.

Durable reopen restores enrollment metadata and immutable historical evidence, never live installations, native proofs, buffers or provider trust. Owners must re-enroll reviewed installations or revoke providers before readiness completes; old-boot evidence rejects. Framework checkpoints are separate. There is no remote attestation, distributed execution, sandbox orchestration or model execution inside the reference providers.
