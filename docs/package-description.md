# Co2 — Context Coherence

**Dependency-aware context validity and selective recomputation for AI agents and long-running workflows.**

Install **`context-coherence`**, import **`co2`**.

Co2 tracks which computational results depend on changing inputs. When those inputs change, it identifies stale results and produces an explainable plan for what can be reused, refreshed, recomputed or reviewed. Your application keeps control of execution, agent orchestration and external actions.

The typed Python SDK delegates to an authoritative Rust core. The base package runs in memory and requires no database service, agent framework or model provider.

## Install

```sh
python -m pip install context-coherence
```

This description documents **Co2 0.2.0**. Use standard GIL-enabled CPython
**3.11–3.14**. Release wheels target the following platforms:

| Platform | Architecture | Wheel compatibility |
| --- | --- | --- |
| Linux | x86_64 | glibc 2.34 or later |
| Linux | ARM64 / aarch64 | glibc 2.34 or later |
| macOS | Apple Silicon / ARM64 | `macosx_11_0_arm64` deployment target |

The macOS deployment target is a binary compatibility tag, not a claim of testing every macOS release. Windows, Intel macOS, Alpine/musl, PyPy and free-threaded Python are outside this wheel matrix. Source builds require Rust/Cargo 1.95 or later, a native C toolchain and the pinned Maturin build backend.

## Track changing context

This standalone example uses synthetic values and no network services:

```python
from co2 import Coherence, ExecutionKind, IdentityKind, PlanAction

with Coherence() as coherence:
    coherence.register_resource("customer-status", "active-v1")
    attempt, artifact = coherence.new_identities(
        [IdentityKind.ATTEMPT, IdentityKind.ARTIFACT]
    )
    coherence.begin(
        attempt.value,
        "eligibility",
        resources=["customer-status"],
        execution=ExecutionKind.DETERMINISTIC,
    )
    coherence.complete(attempt.value, artifact.value, b"eligible")

    assert coherence.plan_actions().steps[0].action is PlanAction.REUSE

    coherence.register_resource("customer-status", "inactive-v2")
    step = coherence.plan_actions().steps[0]
    assert step.action is PlanAction.RECOMPUTE
    print(step.action.value)  # recompute
```

Co2 does not run that computation again. The host consumes the plan, obtains current source data, executes permitted work and registers a new result with new attempt and artifact identities. A result arriving after its captured inputs change is rejected atomically.

## Recompute only affected work

In a synthetic lending workflow:

- Eligibility depends on customer status.
- Credit assessment depends on credit history.
- A recommendation depends on both assessment artifacts.

Changing customer status invalidates eligibility and the derived recommendation. The credit assessment can remain reusable under an accurate dependency contract. The host can execute the affected work and retain the unaffected artifact.

Dependency provenance remains explicit even when two computations return equal bytes. The host supplies accurate resource versions and complete accessible context; Co2 cannot discover unreported external changes.

## Plan according to execution semantics

| Disposition | Host response |
| --- | --- |
| `REUSE` | Reuse an existing valid artifact. |
| `REFRESH` | Refresh eligible read-only observations. |
| `RECOMPUTE` | Execute eligible stale reasoning or deterministic work. |
| `REVALIDATE` | Obtain renewed human validation. |
| `BLOCK` | Stop automatic continuation. |
| `ESCALATE` | Obtain explicit review for irreversible work. |

Probabilistic reasoning requires an explicit recomputation policy. Stale side-effecting operations are blocked, irreversible operations require escalation, and human decisions require revalidation. Unknown execution classifications fail conservatively.

A plan is a point-in-time classification, not an execution authorization or a transaction over external systems.

## Choose dependency confidence

- **Invocation level:** the conservative default retains the complete context supplied by the host.
- **Explicit structured:** independently identifiable outputs can use distinct trusted developer-declared dependency sets. Missing, untrusted or incomplete declarations fall back conservatively.
- **Runtime observed:** controlled reads record access, but ordinary host observation does not prove isolation. `RuntimeObservedFallback` retains conservative dependencies.
- **Scoped runtime enforced:** reviewed native providers can submit broker-bound evidence for their approved execution profiles. These optional native builds are separate from the public base wheel.

Publication validates the complete captured invocation snapshot before accepting results, regardless of the effective dependency set used for later invalidation.

## Integrate with an existing framework

Install only the optional dependencies your application uses:

```sh
python -m pip install 'context-coherence[langgraph]'
python -m pip install 'context-coherence[openai-agents]'
python -m pip install 'context-coherence[google-adk]'
python -m pip install 'context-coherence[claude-agents]'
```

The adapters use the public SDK. Frameworks retain scheduling and execution; Co2 owns dependency validity and atomic artifact publication. Model credentials and live provider usage are application responsibilities. The Claude integration also has CLI/runtime prerequisites described in its integration guide.

The `llm-example` extra supports the optional synthetic comparison harness. Installing an extra does not change compiled native features.

## Understand the base package

The `0.2.0` base wheel includes in-memory coherence, resource/version tracking, immutable artifact provenance, selective invalidation, execution-aware planning, witness-aware lifecycle controls and the typed SDK. Dependency equivalence requires an explicit opt-in authority; ordinary constructors retain strict behavior.

SQLite durability and native runtime-enforcement providers require explicit feature builds with distinct private `+native.*` versions. They are not enabled by Python extras and are not included in the base wheel. Co2 owns neither sandbox infrastructure nor provider execution environments.

Coherence instances serialize authority mutations and atomically validate result registration. Computation executes outside that authority lock. The SDK supports concurrent callers sharing an instance within the documented single-process boundary; persistence, fork and recovery constraints depend on the chosen native build.

## Learn more

- [Documentation](https://github.com/Bhanuj-AI/context-coherence/blob/main/docs/README.md)
- [Installation and native variants](https://github.com/Bhanuj-AI/context-coherence/blob/main/docs/installation.md)
- [Synthetic lending quickstart](https://github.com/Bhanuj-AI/context-coherence/blob/main/docs/quickstart.md)
- [Architecture and trust boundaries](https://github.com/Bhanuj-AI/context-coherence/blob/main/ARCHITECTURE.md)
- [Supported configurations and limitations](https://github.com/Bhanuj-AI/context-coherence/blob/main/docs/capabilities.md)
- [Source and issue tracker](https://github.com/Bhanuj-AI/context-coherence)

Licensed under **Apache-2.0**. The package includes the project licence, notice and third-party attribution files.


## Reuse Equivalent Dependencies

An upstream assessment can be recomputed after context changes and return identical
bytes. A trusted deterministic consumer can explicitly depend on those bytes through
`ExactBytes`, then reconcile its existing result without executing again.
`ArtifactVersion` remains the conservative default, preserving sensitivity to changed
artifact generations and supporting provenance.

Co2 separates artifact generation, value revision, continuity epoch and mandatory
guard revision (G/V/C/M). Immutable continuity witnesses record current support
without rewriting original execution records. The host versions mandatory consumer
implementation/configuration controls and chooses when to assess or reconcile reuse.
Planning never reconciles or executes automatically.

Only trusted deterministic consumers can use ExactBytes contracts. Successfully
published probabilistic outputs may serve as inputs; probabilistic consumers, human
approvals and external actions do not gain reuse permission from equal bytes.
Full invocation-snapshot validation and late-result rejection remain mandatory.
Equivalence does not strengthen RuntimeObservedFallback or establish isolation.

LangGraph forwards explicit deterministic contracts. OpenAI Agents SDK, Google ADK
and Claude Agent SDK outputs can feed deterministic application consumers through
the same public SDK. The LangGraph extra retains LangGraph 1.2.24 and pins the
upstream LangSmith 0.16.11 / LangGraph SDK 0.4.16 security remediation, replacing
vulnerable orjson with meteorjson. Those dependencies remain outside the base SDK.

Durable equivalence remains **experimental**, in explicitly built private persistence
variants. It supports fresh equivalence stores, source/provider reconciliation and
explicit recovery readiness; it does not convert strict stores or restore framework
sessions. Bounded process-crash qualification is not a physical power-loss guarantee.
Historical benchmark cohorts retain their original workload, source and build context;
they are not performance guarantees for this package.

See [dependency equivalence](https://github.com/Bhanuj-AI/context-coherence/blob/main/docs/dependency-equivalence.md)
and [typed Python contracts](https://github.com/Bhanuj-AI/context-coherence/blob/main/docs/python-sdk.md).
