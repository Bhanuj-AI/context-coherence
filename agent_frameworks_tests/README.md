# Test framework boundaries

[06 — Reference](../docs/reference.md) · [Framework tutorials](../docs/examples.md#integrate-agent-frameworks)

Each suite validates one optional adapter's execution, session/attempt identity, dependency capture and result registration against the public Co2 SDK. Framework-specific fixtures stay with their suite; the parent package adds no shared fixtures or framework imports.

| Suite | Install Optional SDK | Run |
| --- | --- | --- |
| `claude_agents/` | `maturin develop --locked --extras claude-agents` | `python -m unittest discover -s agent_frameworks_tests/claude_agents -v` |
| `google_adk/` | `maturin develop --locked --extras google-adk` | `python -m unittest discover -s agent_frameworks_tests/google_adk -v` |
| `langgraph_tests/` | `maturin develop --locked --extras langgraph` | `python -m unittest discover -s agent_frameworks_tests/langgraph_tests -v` |
| `openai_agents/` | `maturin develop --locked --extras openai-agents` | `python -m unittest discover -s agent_frameworks_tests/openai_agents -v` |

Run commands from the repository root in the intended virtual environment. Each framework has a separate reusable [CI workflow](../.github/workflows/), selected through the common CI entry or run manually, and installs its own extra; running one suite does not require installing the other frameworks. These tests use the base native SDK and need no runtime enforcement providers.

With all required optional dependencies installed in a compatible environment, pytest can discover the entire boundary or a single suite:

```sh
python -m pip install pytest
python -m pytest --collect-only -q agent_frameworks_tests
python -m pytest -q agent_frameworks_tests
python -m pytest -q agent_frameworks_tests/google_adk
python -m unittest discover -s agent_frameworks_tests -t . -v
```

Default tests use reproducible synthetic execution. Existing opt-in environment flags remain unchanged: `CO2_LIVE_GOOGLE_ADK_TEST=1`, `CO2_LIVE_CLAUDE_TEST=1`, and `CO2_CLAUDE_RUNTIME_TEST=1` for Claude's actual SDK/CLI against a loopback fake provider. The OpenAI Agents suite uses mocked model execution by default; its separate [live lending example](../docs/openai-agents-integration.md) remains application-owned. Claude's `provider_fixture.py` and `probe_tools.py` remain local to its suite. See each framework's integration guide before enabling live execution.

Other boundaries retain their directories: `tests/` for Rust integration tests, `python_tests/` for SDK/binding parity, `llm_tests/` for model behavior, `provider_tests/` for provider contracts, and `wasmtime_tests/` for Wasm execution/admission. Unit tests alongside Rust implementation modules remain in place.


## Validate Dependency Equivalence

The source suites add 22 focused tests: 10 LangGraph contract/routing/lifecycle tests
and four compatibility checks per model framework (equal-output host consumer,
late result, failed/cancelled execution and live-durable/recovery boundary).
[Explicit integration guide](../docs/framework-equivalence.md) describes ownership.
All use existing synthetic models or mocked execution, with unchanged pinned extras.
Durable cases skip when the native persistence feature is absent. No new shared fixture
or cross-framework dependency is introduced. Full native performance/fault/provider
campaigns and release-platform matrices are reused or deferred rather than repeated.
