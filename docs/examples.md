# 04 - Build

[Explore documentation](README.md) · Previous: [03 - Understand](concepts.md) · Next: [05 - Operate](operations.md)

Use the base SDK for direct application code, an optional adapter for an existing agent framework, or reviewed native providers for bounded enforced dependencies. Every example uses synthetic inputs. Default framework/model examples use mocks; no tutorial performs an external financial operation.

The runnable Python files include setup, expected results and comments explaining the host and Co2 responsibilities. Start with `quickstart.py`, then compare the strategy cases. In a checkout, see [`examples/README.md`](../examples/README.md) for prerequisites and a map of the examples.

## Build dependency-aware workflow

**Problem:** status can change between an assessment and a recommendation. Without Co2, keeping both results can preserve stale reasoning; refreshing everything repeats independent credit work.

**Approach:** register source versions, capture each invocation, publish immutable artifacts, obtain a plan after a change, and explicitly run eligible work with fresh identities. Start with the [guided lending example](quickstart.md):

```sh
python examples/quickstart.py
```

**Outcome:** eligibility and recommendation each execute twice, credit once; the original credit artifact is reused and a concurrent late result is rejected. `plan_actions()` supplies dispositions; `explain_artifact()` supplies selected causes. The host owns all actual execution and source bytes.

## Publish outputs with separate dependencies

A single assessment invocation may produce eligibility and credit. Without distinct output slots, both would be invalidated together. With trusted structured dependencies, the two artifacts can retain independent contracts.

This standalone SDK example publishes both outputs atomically and shows the resulting granularity:

```python
from co2 import (
    Coherence, Declaration, DeclarationSource, DependencyStrategy,
    ExecutionKind, OutputSubmission, PlanAction, ResourceRef,
)

with Coherence() as core:
    # Register versions for all inputs this invocation can access.
    core.register_resource("status", "active-v1")
    core.register_resource("credit-history", "good-v1")
    core.begin("assessment-1", "assess", resources=["status", "credit-history"],
               strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
               execution=ExecutionKind.DETERMINISTIC)
    # Trusted declarations assert complete per-output dependencies.
    # Co2 cannot discover host reads it was never told about.
    core.complete_outputs("assessment-1", [
        OutputSubmission("eligibility", "eligibility-1", b"active",
            Declaration(DeclarationSource.DEVELOPER, (ResourceRef("status"),))),
        OutputSubmission("credit", "credit-1", b"good",
            Declaration(DeclarationSource.DEVELOPER, (ResourceRef("credit-history"),))),
    ])
    # Report a source change and inspect the plan; the host runs any work.
    core.register_resource("status", "inactive-v2")
    actions = {step.output: step.action for step in core.plan_actions().steps}
    assert actions == {"eligibility": PlanAction.RECOMPUTE, "credit": PlanAction.REUSE}
```

The fixed synthetic values stand for host-owned bytes matching the registered versions. Developer declarations are completeness assertions about the actual producer code; do not mark model-generated dependency lists as trusted. LLM declarations, absent declarations and observed omissions fall back conservatively. Malformed/inaccessible references or any stale captured input reject the batch without publishing one output early. See [strategy semantics](concepts.md#choose-dependency-confidence) and [output contracts](api-reference.md#outputsubmission).

To add a shared dependency, include its resource in the invocation and in both trusted declarations. To add a recommendation, capture both assessment artifact IDs. The [complete quickstart](../examples/quickstart.py) implements that derived output and replaces only the affected slot after a change.

## Comparison: Dependency Strategies

The same synthetic lending assessment captures `status` and `credit-history` and publishes deterministic eligibility and credit outputs. The host uses synthetic values `1` and `7`; the example copies those values as placeholders rather than making lending decisions. **After both outputs are published**, the host changes only `status` from `v1` to `v2`; credit history and provider controls remain unchanged. 

The table describes the expected plan under these conditions. It is an illustration of behavior post update.

| Strategy | Eligibility | Credit | Reasoning |
| --- | --- | --- | --- |
| Invocation Level | Recompute | Recompute | Each output retains the complete captured context. |
| Structured: trusted developer | Recompute | Reuse | Accurate per-output declarations identify independent inputs. |
| Structured: model declaration | Recompute | Recompute | Model declarations cannot establish dependency completeness. |
| Structured: missing declaration | Recompute | Recompute | An absent declaration retains the full captured context. |
| Structured: observed omission | Recompute | Recompute | Credit omits an observed status read, so its declaration falls back. |
| Runtime: ordinary observation | Recompute | Recompute | Observed reads alone do not establish isolation or completeness. |
| Reviewed Local Provider | Recompute | Reuse | Verified independent consumption narrows data dependencies, with mandatory controls retained. |

These outcomes assume a complete captured context, correct version reporting and—where used—accurate trusted declarations. Reuse does not establish output quality, authorize a decision or prove that source bytes match their reported version. Co2 produces a plan; the host owns execution and external effects. With probabilistic reasoning, default policy may block recomputation. See [strategy semantics](concepts.md#choose-dependency-confidence) and [assurance boundaries](architecture.md#strategies-and-assurance).

### Assurance Variance

The trusted developer and reviewed local provider both preserve credit in this scenario. Their assurances describe different grounds for trusting the retained dependencies.

```text
# co2-assurance-comparison
```

The comparison illustrates these boundaries:

- **Conservative fallback:** model declarations, missing declarations and observed omissions retain the captured context instead of assuming completeness.
- **Selective reuse:** independently tracked outputs can remain reusable when their dependency contract is valid.
- **Runtime boundaries:** ordinary observed reads do not establish isolation; reviewed provider evidence applies within its bounded execution profile.
- **Host ownership:** Co2 determines validity and plans dispositions. The application owns execution, source versions and external effects.

### Choose Strategy

Start with invocation-level tracking when you cannot assert complete dependencies. Use structured declarations only when trusted producer code can make and maintain an accurate per-output assertion. Model-supplied lists and missing or contradicted declarations fall back to the captured snapshot. Use a reviewed native provider when its bounded execution profile fits the workload and you require admitted evidence of consumed inputs; ordinary Python observation does not supply that guarantee.

### Run Comparison

From a Co2 checkout, install the [base SDK](installation.md). Each snippet below is executable Python from the checkout root; `ordinary` prints the recorded assurance, effective resource identities and the disposition for **each** output. The complete implementation appears below and is also in [`examples/strategy_comparison.py`](../examples/strategy_comparison.py). The examples make no model calls or financial decisions.

**Invocation Level:** both outputs retain `status` and `credit-history`; both have `invocation_level` assurance.

```python
from examples.strategy_comparison import ordinary
print(ordinary("invocation"))
```

**Trusted Developer:** eligibility retains `status`; credit retains `credit-history`. Both have `developer_declared` assurance.

```python
from examples.strategy_comparison import ordinary
print(ordinary("developer"))
```

**Model Declaration:** even syntactically valid declarations naming the intended individual inputs receive `llm_fallback`. Both outputs retain `status` and `credit-history`; no model call is made.

```python
from examples.strategy_comparison import ordinary
print(ordinary("model"))
```

**Missing Declaration:** both outputs receive `missing_declaration_fallback` and retain both captured inputs.

```python
from examples.strategy_comparison import ordinary
print(ordinary("missing"))
```

**Observed Omission:** the invocation observes `status`, which the credit declaration omits. Eligibility remains `developer_declared` with `status`; credit receives `observed_omission_fallback` and retains both inputs.

```python
from examples.strategy_comparison import ordinary
print(ordinary("omission"))
```

**Ordinary Runtime Observation:** both outputs receive `runtime_observed_fallback` and retain both inputs, even though the invocation observed a status read.

```python
from examples.strategy_comparison import ordinary
print(ordinary("ordinary-runtime"))
```

**Reviewed Local Provider:** the base PyPI wheel does not include the native expression provider. From a Co2 checkout with an activated virtual environment and Rust toolchain, build and install the feature:

```sh
python -m pip install maturin==1.10.2
maturin develop --locked --features expression-provider
```

The provider executes two separate bounded expressions, each granted both inputs but consuming only one. Both records receive `scoped_runtime_enforced`; eligibility retains `status`, credit retains `credit-history`, and both retain mandatory provider, profile and workload controls. Changing a consumed input or a mandatory control invalidates the affected result. Installation and enrollment are authority-owner trust decisions, not proof that arbitrary host code is isolated. See [reviewed provider setup](provider-development.md).

```python
from examples.strategy_comparison import scoped
print(scoped())
```

To run all six base cases from a checkout without invoking a provider, use `python examples/strategy_comparison.py all`. For the reviewed case use `python examples/strategy_comparison.py scoped-runtime` with the required native build. To run the complete source below as a standalone file, save it as `strategy_comparison.py` and replace `examples/strategy_comparison.py` in those commands with that filename.

```python
# co2-strategy-comparison-source
```

## Concurrency & Late-arriving Work

Without a publication check, a slow assessment can overwrite newer reasoning. The host may execute work concurrently, but each result must pass Co2's atomic completion validation. The quickstart uses an actual worker thread and events to demonstrate the race; independent assessment agents in the framework examples overlap asynchronously.

If `StaleDependencyError` rejects a direct SDK result, do not relabel it with the new source version. Abandon that invocation if it will not complete; capture fresh context and new identities for eligible replacement work. Adapters perform their captured-attempt cleanup on failure. Cancellation of external inference remains separate. A plan does not reserve inputs or prevent updates after it was read. See [publication guarantees](../ARCHITECTURE.md#atomic-registration-and-validity) and [failure handling](operations.md#failures-handling).

## Reasoning

A model may produce a different response from identical inputs. Classify it as `ExecutionKind.PROBABILISTIC_REASONING`, validate the output before publication, and keep its prompt, schema, model configuration and every accessible semantic input in the dependency contract. An output schema is not a dependency-completeness or semantic-equivalence proof.

Stale reasoning is blocked by default. The application may explicitly request `PlanPolicy(allow_probabilistic_recomputation=True)` when asking for a plan and still decides whether to run it. Stale human decisions require revalidation; side effects block; irreversible operations escalate. A historical approval/funding record is a host assertion, not evidence of execution or authorization to repeat it.

```sh
python examples/lending.py
```

This synthetic example compares invocation-level, developer-declared and runtime-observed dependencies, plus execution-aware dispositions. It makes no LLM calls. For mock/live comparison mechanics, use the [model experiment tutorial](llm-experiment.md); live requests require a separate explicit opt-in and bounded usage.

## Integrate Agent Frameworks

Each guide explains the application problem, adapter mapping, executable example, expected outcome, host responsibilities and failure boundary. Install only the extra you need. Frameworks retain orchestration; Co2 does not introduce another scheduler.

| Framework | Tutorial | Default executable | Critical boundary |
| --- | --- | --- | --- |
| LangGraph | [Route graph nodes](langgraph-integration.md) | `python examples/langgraph_lending.py` | Graph checkpoints and Co2 publication are separate authorities. |
| OpenAI Agents SDK | [Run bounded agents](openai-agents-integration.md) | `python examples/openai_agents_lending.py` | Single-turn, tool-free runs; complete inputs remain host-supplied. |
| Google ADK | [Version accessible session context](google-adk-integration.md) | `python examples/google_adk_lending.py` | Fresh sessions, explicit versioned state and quiescent mapping checks. |
| Claude Agent SDK | [Bound fresh executions](claude-agents-integration.md) | `python examples/claude_agents_lending.py` | Mock execution differs from actual SDK/CLI and live-provider validation. |

Each default demonstration executes eligibility twice, credit once and recommendation twice; it does not execute funding. The three agent-SDK examples also run a separate late-result probe. The base quickstart demonstrates threaded late rejection; LangGraph late-node rejection is covered by its integration tests. Runtime-observed dependencies retain conservative fallback in all adapters. Do not infer completeness from graph edges, session state or callbacks. Recovery of Core records does not restore framework checkpoints.

## Reviewed Runtime Providers

When a bounded deterministic rule must prove which granted inputs were consumed within a reviewed local profile, use a [native provider](provider-development.md). Ordinary intercepted host reads cannot provide that guarantee. Installation/enrollment is an authority-owner trust decision; no arbitrary Python callback or manifest can establish scoped assurance.

```sh
python examples/provider_substitution.py
python examples/wasmtime_selective.py
```

Install the corresponding native variant and Wasmtime dependency first. The substitution example publishes eight artifacts across two independently mediated providers, each executing four times. Unread updates after admission permit reuse; consumed/control changes invalidate. Every captured input is still validated before publication. See the [admission tutorial and failure rules](atomic-evidence-admission.md).

## Explore operations and native APIs

| Task | Executable | Requirement and Outcome |
| --- | --- | --- |
| Native contracts | `cargo run --locked --example selective_plan` | Rust toolchain; deterministic strategy and disposition assertions. |
| Long-running state | `python examples/lifecycle_workload.py --help` | Expression native feature for execution; managed identities, collection and logical state versus process RSS. |
| Process restart | `python examples/durable_restart.py` | Persistence wheel and qualified default/temp storage; planning blocks until reconciliation. Choose `TMPDIR`/`SQLITE_TMPDIR` before startup if needed on Linux. |
| Model comparison | `python examples/llm_lending.py --help` | Optional dependencies; configurable trials and usage/latency reporting. No equivalence or billing guarantee. |

Continue with [05 — Operate](operations.md) for capacity, acknowledgement loss, recovery and safe retry decisions.
