# Integrate Dependency Equivalence

These APIs belong to  **v0.2.0**, not yet published. Use a matching reviewed
candidate wheel or source build. Published Python SDK v0.1.1 lacks equivalence. Ordinary authorities and adapter calls stay strict.
Rust alone validates dependencies, execution eligibility, reconciliation and lifecycle.

## Select Integration Boundaries

| Integration | Source change | Contracted consumer boundary |
| --- | --- | --- |
| LangGraph | Optional `run_node(contract=...)` forwarding | Host-supplied deterministic callback, one default output |
| OpenAI Agents SDK | None | Deterministic application post-processing through the public SDK |
| Google ADK | None | Deterministic application post-processing outside the ADK execution/session |
| Claude Agent SDK | None | Deterministic application post-processing outside the Claude subprocess |

All four adapters already accept `coherence=core`. Use
`Coherence.with_dependency_equivalence(...)` explicitly, or the matching experimental
durable factory. The host owns this instance and closes it after all live work ends.
Adapters neither create an equivalence authority implicitly nor restore a previous
adapter namespace after reopening storage.

A successfully published probabilistic output can be an ExactBytes **input**.
The contracted consumer must be trusted and deterministic. A model's schema,
repeatable fixture or similar text does not prove deterministic execution. Continue
to classify actual model reasoning as `PROBABILISTIC_REASONING`; explicitly enable
its recomputation with `PlanPolicy(allow_probabilistic_recomputation=True)` when intended.
Existing adapter execution classifications remain host assertions, not a sandbox.

## Forward LangGraph Contracts

```python
from co2 import Coherence, DependencySemantics, ExecutionKind, TrustedOutputContract
from co2.integrations.langgraph import LangGraphAdapter

core = Coherence.with_dependency_equivalence()
adapter = LangGraphAdapter("lending", coherence=core)
core.register_mandatory_resource(adapter.resource_id("recommendation-code"), "v1")
```

After assessments have successfully published, pass their **actual artifact IDs**
in both `artifacts` and the trusted contract. Mandatory controls use namespaced
resource IDs and must also appear in the supplied versions. For example, inside
an existing graph node, with its live `session_id`, `config` and assessment result:

```python
contract = TrustedOutputContract(
    artifact_inputs=((assessment.artifact, DependencySemantics.EXACT_BYTES),),
    mandatory_controls=(adapter.resource_id("recommendation-code"),),
)
result = adapter.run_node(
    session_id, config, node="recommendation", versions={"recommendation-code": "v1"},
    artifacts=(("eligibility", assessment.artifact),),
    execution=ExecutionKind.DETERMINISTIC, contract=contract,
    work=lambda context, invocation: b"recommend:" + context.artifact(assessment.artifact).value,
)
```

The adapter forwards the frozen contract to `begin_contracted`; native validation
rejects unsupported contracts before invoking work. Omit `contract` to preserve
strict behaviour. Artifact inputs can mix `ARTIFACT_VERSION` and `EXACT_BYTES`;
unlisted edges retain strict semantics. Equivalence semantics do not narrow accessible
inputs or change assurance. Existing strategy declarations and RuntimeObservedFallback
retain their meanings. Version every consumer implementation, decoder and configuration
that affects the byte-only contract with mandatory controls.

## Reconcile Explicitly

After a stale assessment has **successfully recomputed** identical bytes, the host
may inspect `core.assess_reuse(result.artifact)`. Context validity and execution-aware
eligibility are separate fields. Planning and assessment create no witness.
`core.reconcile_reuse(result.artifact)` is an explicit atomic mutation; a preliminary
assessment is optional. Handle native rejection if sources, prerequisites or controls
change between those operations. Never route human, unknown or effectful work through
this path.

Inspect `core.current_validity(artifact)` and
`core.continuity_witness(artifact, epoch)` after success. `core.record(artifact)` stays
the original immutable execution record. A witness describes current dependency
support; it is neither a new execution result nor runtime enforcement evidence.
After reconciliation, use the adapter's ordinary `reuse` check at the use boundary.
Strict descendants may still be stale because continuity advanced. They must follow
the current plan. No adapter performs automatic reconciliation.

## Consume Model Outputs

For OpenAI, ADK and Claude, inject the authority into the existing adapter:

```python
# Choose one existing adapter, not all three.
from co2.integrations.openai_agents import OpenAIAgentsAdapter
adapter = OpenAIAgentsAdapter(coherence=core)
# GoogleADKAdapter(coherence=core) and ClaudeAgentsAdapter(coherence=core)
# use the same existing injection point; their execution APIs remain distinct.
```

Keep the existing `run_agent` calls, structured validation and failure handling.
After their successful `result`, register deterministic application processing through
`core.begin_contracted`, using `result.artifact` in `artifacts` and `TrustedOutputContract`.
For example, after an existing agent call returns `result`, publish a deterministic
application consumer using only its captured output bytes:

```python
from contextlib import suppress
from co2 import Co2Error, IdentityKind

control = "application/consumer-code"
core.register_mandatory_resource(control, "v1")
attempt = core.new_identity(IdentityKind.ATTEMPT)
contract = TrustedOutputContract(
    artifact_inputs=((result.artifact, DependencySemantics.EXACT_BYTES),),
    mandatory_controls=(control,),
)
try:
    core.begin_contracted(attempt, "application/consumer", resources=(control,),
        artifacts=(result.artifact,), contracts=(contract,), execution=ExecutionKind.DETERMINISTIC)
    value = b"validated:" + core.context(attempt).artifact(result.artifact).value
    output = core.new_identity(IdentityKind.ARTIFACT)
    try:
        consumer = core.complete(attempt, output, value)
    except BaseException:
        with suppress(Co2Error): core.discard_identity(IdentityKind.ARTIFACT, output)
        raise
except BaseException:
    # Domain errors and ambiguous native failures require the SDK's typed
    # recovery handling; never assume that an exception means nonpublication.
    with suppress(Co2Error): core.abandon(attempt)
    with suppress(Co2Error): core.discard_identity(IdentityKind.ATTEMPT, attempt)
    raise
```

Abandon failed work and burn unused identities as described in the
[SDK guide](python-sdk.md). The same
public `assess_reuse`, direct `reconcile_reuse`, current validity and witness APIs apply.
Do not attach a deterministic contract to a probabilistic model invocation.

The framework adapter's plan contains its own namespaced agent computations.
Application-owned deterministic consumers appear in the **full** `core.plan()`;
the host must consume that plan separately. There is no synthetic framework node
for post-processing and no common adapter or extra scheduler.

ADK session context remains an explicitly versioned accessible input. Its session
ledger cannot restore Core or attest completeness. Claude configuration remains a
captured versioned resource; a new subprocess session is required per attempt.
OpenAI SDK runs retain their existing bounded tool-free execution profile.

## Preserve Recovery & Lifecycle

Use the existing lifecycle configuration, equivalence limits, statistics, collection
and witness budgets directly on the injected authority. Required current/original/
pending support remains native-owned; impossible collection budgets fail atomically.
Do not replace the authority merely to bypass a capacity error.

A fresh experimental durable authority works during its live adapter session. On
reopen, reconcile sources, make provider decisions and explicitly acknowledge durable
equivalence recovery before planning. No readiness acknowledgment reconciles artifacts.
Durable Core recovery does **not** restore LangGraph checkpoints, ADK sessions,
Claude sessions or adapter namespaces. Old session IDs and graph artifact mappings
cannot be rebound to a new adapter. Start a new workflow when consistent binding
cannot be established; retain historical records for inspection.

Graph state carries artifact labels, not authoritative G/V/C/M coordinates. Validate
complete bindings at a quiescent boundary and read current support from Core. An
old checkpoint cannot replace native coordinates or witness state. Co2 publication
and framework state updates are separate commits: a host failure after publication
can leave incomplete framework state. Do not blindly retry or claim exactly-once work.

## Run Lending Demonstration

Using an existing source SDK environment with the pinned LangGraph extra:

```sh
python examples/langgraph_lending.py
python examples/langgraph_lending.py --equivalence
```

The strict route runs eligibility **2**, credit **1**, recommendation **2** times.
The opt-in route changes status from active to active-reviewed: eligibility refreshes
but produces identical bytes. It runs eligibility **2**, credit **1**, recommendation
**1**, strict report **2**, explicit reconciliation **1** and funding **0** times.
The recommendation keeps its artifact and immutable record; its continuity epoch
advances from 1 to 2 and current support names the replacement eligibility artifact.
The strict report depends on that recommendation's provenance and must run again.
Human approval still requires `REVALIDATE`; funding still requires `ESCALATE`.

In plain terms: the refreshed assessment reached the same result. The trusted
byte-only recommendation can keep its answer with new supporting evidence. Work
that cares about execution provenance, human approval or irreversible effects does
not gain that permission. This synthetic fixture contains no model or financial calls.

## Validate Compatibility

Run the four independent [adapter suites](../agent_frameworks_tests/README.md).
New coverage exercises contracts, equal-output deterministic reuse, strict peers,
probabilistic restrictions, fallback assurance, failures/cancellation, concurrent source
changes, late results, witness-aware lifecycle and live-durable/recovery boundaries.
OpenAI and ADK fixtures execute their real SDK runners with synthetic models. Claude
fixtures replace its execution boundary; actual CLI and paid-provider tests stay opt-in.

Native/SDK algorithms, persistence codecs, provider SPI, pins and wheel identities
are unchanged by framework integration. Reuse their accepted qualification evidence.
Comprehensive release-platform/distribution qualification remains deferred to the
release phase. Successful local adapter tests do not certify package publication,
framework checkpoint recovery, runtime isolation or external model-state completeness.
