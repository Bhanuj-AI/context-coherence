# Compare model recomputation strategies

[04 — Build](examples.md) · [Performance interpretation](performance.md)

After a status update, an application can retain stale reasoning, refresh everything, or selectively replace affected outputs. This tutorial compares those choices on synthetic lending inputs. Without dependency-aware routing, the application must choose between stale results and repeating independent work.

This optional example sends **synthetic data only** to OpenAI. It performs no lending decision, human interaction, payment, or other external financial action. The Rust authority and the base SDK do not import a model provider. The application-level `Provider` protocol allows replacement; `MockProvider` is used for offline tests and `OpenAIProvider` uses Responses API structured outputs. LangGraph owns orchestration; Co2 owns version capture, provenance, validity and planning.

## Install and execute

Use CPython 3.11–3.14 and the existing Rust/Maturin build prerequisites described in [the Python SDK guide](python-sdk.md). From the repository root:

```sh
python -m venv .venv
source .venv/bin/activate
python -m pip install -e '.[llm-example]' pytest
python examples/llm_lending.py --provider mock --trials 2 --output /tmp/co2-mock.json
python -m pytest -q python_tests agent_frameworks_tests/langgraph_tests llm_tests
```

For a real request, place `OPENAI_API_KEY` in the environment or a local `.env`; the existing environment wins. The file is ignored by Git. Never commit credentials. No key is printed, included in results, or deliberately logged. Treat third-party HTTP/tracing configuration as a separate host responsibility and avoid enabling request/header logging. The CLI prints only the exception class on failure, because provider error details can include request data.

```sh
python examples/llm_lending.py --provider openai --model gpt-4.1-mini \
  --trials 2 --max-calls 18 --max-output-tokens 256 --timeout 30 \
  --env-file .env --output /tmp/co2-live.json
```

`--provider openai` is the explicit live opt-in; the default is mock. The CLI accepts 1–3 trials, at most 100 calls, 32–1024 output tokens per call and a timeout of at most 120 seconds. Each trial consumes at most nine attempts: three shared initial, two selective, three full and one deliberately late result. The call budget is checked before work starts and again under a lock at each call; retries in the OpenAI SDK are disabled. The real smoke test requires a separate explicit opt-in and makes one additional call:

```sh
export OPENAI_API_KEY='...'
CO2_LIVE_OPENAI_TEST=1 python -m pytest -q llm_tests/test_llm_lending.py::test_openai_live_smoke
```

Model availability and service pricing can change; the default model is configurable ; consult the [model page](https://developers.openai.com/api/docs/models/gpt-4.1-mini) for current availability and lifecycle status. The structured-output API and refusal/incomplete-response cases are documented by [OpenAI](https://developers.openai.com/api/docs/guides/structured-outputs). Structured validity is checked again locally before publishing an artifact.

## Interpret outcomes and measurements

The same initial artifacts are shared by all three scenarios. A synthetic `active` customer with `good` credit becomes `inactive`. The expected boolean results are eligibility `false`, credit `true`, and recommendation `false`.

These are deterministic expectations for this toy scenario, not a general accuracy measure. The first two assessments run in parallel in the initial LangGraph graph. After a status update, the host asks for default and explicitly permitted plans, reuses credit via the adapter, and explicitly routes eligibility and recommendation back through the graph.

A separate Co2 authority publishes all full-refresh outputs using the same model and inputs. The stale branch deliberately uses its original values without asking Co2 to authorize reuse. Historical approval/funding artifacts are assertions about simulated past work; the graph never repeats a human decision or external operation.

`model_invocations` and token totals per strategy **include the shared initial calls**. They are counterfactual branch totals and must not be summed. `reused_artifacts` and `recomputed_artifacts` count the three reasoning outputs after the change; they exclude the historical records and the late probe.

The full branch's `end_to_end_elapsed_seconds` adds measured shared initial graph time to measured full-branch time; the stale value is initial graph time and omits negligible post-change evaluation overhead. These are constructed comparisons, not independently run end-to-end workflows. Selective elapsed is the actual whole-graph wall time; all include Python/graph overhead where measured.

Two-plan overhead is measured with a monotonic clock and excludes the host's snapshot check. Differences at this scale are not benchmarks. The full branch runs after the selective branch, so time/order/provider effects are uncontrolled.

Input/output token counts come from successful provider responses; unavailable usage is `null`, never assumed zero. A failed or incomplete call can still incur unreported charges. Mock usage and price are always `null`. Cost is an estimate rather than a bill. Example rate constants can become outdated; verify current provider pricing before using cost output. Unknown usage must not be treated as zero.

Use the executable comparison to measure the selected configuration. The late probe starts inference, updates a registered source, and rejects the completed result when its captured version is stale. A successful mock run validates routing and publication, not real model quality or billing.

## Capture dependencies and control execution

The host supplies status/history versions and SHA-256 versions for the task prompt, generated schema and model configuration. The latter includes model, token limit, provider, SDK version, hashed endpoint, timeout, retry policy and storage option for OpenAI. Upstream model outputs are immutable Co2 artifacts and are captured as dependencies by recommendation.

The eligibility and credit developer declarations are trusted assertions over their separately constructed request inputs. Each callback performs corresponding scoped reads; recommendation uses the default invocation-level strategy. Accessible inputs must be reported completely, including any system instructions, tools, memory, provider routing or ambient state added by a host.

Correct source-version ordering and binding actual bytes to versions remain the host's responsibility. Reusing an opaque model alias can conceal provider changes; use a supported immutable model snapshot where available, and update its version when the real configuration changes.

The Python callback is not isolated from its process or the provider, and neither a schema nor a model assertion proves dependency completeness. Do not add model-declared dependencies as trusted developer declarations. Untrusted LLM declarations, observed omissions and ordinary runtime observation retain their conservative full-context fallbacks. All invocation inputs, including those outside a trusted subset, are validated again atomically at publication. Unreported upstream changes, source/provider updates outside the authority, and time between final validation and downstream use remain host risks.

Each LLM computation is `PROBABILISTIC_REASONING`. Stale work blocks under the default plan; the graph sets `allow_probabilistic_recomputation=True` only for this experiment and still consults the plan before each call. Human decisions require revalidation and irreversible work escalates. This policy authorizes neither effects nor human replay. Different outputs from equal inputs remain separate immutable records; schema conformance, equal booleans or similar prose do **not** establish semantic equivalence.

The adapter and graph retain single-process boundary. A LangGraph checkpoint is not the Co2 authority; no checkpoint restoration, cross-process recovery, transaction across sources, retry scheduler, persistence or runtime isolation is provided. A failure after Co2 commit but before graph state is accepted requires host reconciliation. The LangGraph adapter abandons failed/stale attempts and burns unused issued identities; retained immutable history follows the configured lifecycle policy. The experiment uses bounded calls and does not automatically retry failures.
