# Navigate Co2

[06 — Reference](reference.md) · [Explore documentation](README.md)

Co2 has one coherence authority: the Rust `Coherence` instance. The repository separates that authority from language interoperation, host framework integration and explicitly invoked runtime providers. Start with what a component owns, then use the tree and navigation tables to find the code for a change.


![Co2 component ownership: Python SDK and native bindings connect to the authoritative Rust core; runtime providers integrate through the provider host and SPI.](../assets/repo-structure.png)

*Conceptual component map: Rust owns coherence; Python and runtime providers connect through separate integration boundaries.*

## Locate authority

[`src/store.rs`](../src/store.rs) owns the shared authority state and serializes capture, validation and publication under one mutex. It selects effective dependencies, preserves immutable provenance and produces execution-aware plans. [`src/domain.rs`](../src/domain.rs) defines the public, engine-neutral contracts; [`src/lib.rs`](../src/lib.rs) selects their public exports.

The private [`src/engine.rs`](../src/engine.rs) implements deterministic dependency validity using Salsa. It does not decide whether stale work is safe to repeat. Those execution dispositions belong to the authority's planner. [`src/graph.rs`](../src/graph.rs) supplies the shared structural cycle check, not another validity engine. Artifact history and dependency provenance belong to the authority independently of Salsa's memoization or value equality.

Optional [`src/persistence/`](../src/persistence/) stores authoritative domain state and reconstructs the existing engine. Its transaction driver runs the same domain rules on a prepared candidate, commits the durable changes and then installs the candidate in memory. It neither serializes Salsa internals nor implements a second planner. Recovery requires explicit source reconciliation and provider-owner decisions; storage does not restore live runtime trust or framework sessions. See the [durable authority contract](durable-authorities.md).

The application owns source truth, complete accessible inputs, execution classification, orchestration and external effects. Co2 returns plans for the application to consume; it does not schedule or automatically execute them.

## Trace SDK and Provider Calls

An ordinary Python call follows this path:

1. [`python/co2/_api.py`](../python/co2/_api.py) accepts the typed developer-facing call and translates values.
2. The compiled `co2._native` extension, implemented in [`bindings/python/src/lib.rs`](../bindings/python/src/lib.rs), converts Python/Rust values and domain errors through PyO3. Maturin builds and packages it.
3. The binding calls its shared `Arc<Coherence>`. Rust performs dependency selection, validation, publication or planning. Native authority operations release the GIL, while the authority mutex still serializes shared-instance access.
4. Python returns immutable typed snapshots defined in [`_models.py`](../python/co2/_models.py). These snapshots are not independently authoritative state. Scoped contexts and native provider handles retain the same Rust authority; explicit close invalidates access through those references.

Framework adapters call this public SDK. Their session mappings, counters and framework-specific checks do not replace Co2's records or validity decisions.

Runtime enforcement providers follow a separate, explicit path. [`python/co2/runtime.py`](../python/co2/runtime.py) and the generic native [`provider_bridge.rs`](../bindings/python/src/provider_bridge.rs) forward owner enrollment and prepare/execute/admit calls to [`co2-provider-host`](../crates/provider-host/src/lib.rs). The host invokes the approved implementation through [`co2-provider-spi`](../crates/provider-spi/src/lib.rs). A trusted broker captures input access; providers return successful outputs rather than choosing dependency manifests or assurance levels.

Core admission in [`src/provider_admission.rs`](../src/provider_admission.rs) validates the full captured snapshot and atomically publishes the artifact, provenance and replay fence.

Reviewed native factories live in [`provider_catalog.rs`](../bindings/python/src/provider_catalog.rs), outside the generic bridge and Core. Adding a provider for Python requires explicit native build/catalog wiring and independent boundary validation. Implementing the Rust trait or supplying a Python callback is not evidence of complete mediation. Ordinary unverified runtime access retains `RuntimeObservedFallback`. See the [provider development guide](provider-development.md).

## Find Source

This tree selects architectural entry points. It omits generated binaries, caches, lockfiles and local research material.

```text
co2/
├── src/                              # Authoritative Rust library
│   ├── lib.rs                        # Public Rust exports
│   ├── domain.rs                     # Domain contracts and errors
│   ├── store.rs                      # Authority, publication and planner
│   ├── engine.rs                     # Private engine interface and Salsa adapter
│   ├── graph.rs                      # Structural cycle checking
│   ├── lifecycle.rs                  # Retention, identities, capacities and collection
│   ├── provider_admission.rs         # Authority-owned native evidence admission
│   └── persistence/                  # Optional durable authority implementation
│       ├── driver.rs                 # Shared transactional mutation driver
│       ├── model.rs / codec.rs       # Durable domain image and private codecs
│       ├── sqlite.rs                 # SQLite transactions and storage validation
│       ├── ownership.rs              # Local store ownership and process boundary
│       └── recovery.rs               # Recovery, reconciliation, history and compaction
├── crates/
│   ├── provider-spi/                 # Versioned provider-neutral native contracts
│   └── provider-host/                # Reviewed installations, invocation and broker
├── providers/
│   ├── wasmtime/                     # Restricted WebAssembly reference runtime
│   └── bounded-expression/           # Independent mediated expression interpreter
├── bindings/python/
│   ├── Cargo.toml                    # Native extension dependencies and feature flags
│   └── src/
│       ├── lib.rs                    # PyO3 authority binding and error translation
│       ├── provider_bridge.rs        # Provider-neutral handle transport
│       └── provider_catalog.rs       # Privileged reviewed native installer factories
├── python/co2/
│   ├── __init__.py                   # Public Python exports
│   ├── _api.py / _models.py          # Typed facade and immutable result models
│   ├── _native.pyi / py.typed        # Native signatures and typing marker
│   ├── runtime.py                    # Generic provider consumer/owner facade
│   └── integrations/                 # Optional framework adapters and provider facades
├── tests/                            # Rust public-contract regression tests
├── llm_tests/                        # Mock and opt-in live model experiment tests
├── agent_frameworks_tests/          # Multi agent frameworks integration tests
│   ├── langgraph_tests/             # LangGraph integration tests
│   ├── openai_agents/               # OpenAI Agents SDK integration tests
│   ├── google_adk/                  # Google ADK integration tests
│   └── claude_agents/               # Claude Agent SDK integration tests
├── python_tests/                     # SDK, lifecycle, durable and language-parity tests
├── provider_tests/ / wasmtime_tests/ # Native provider facade and admission tests
├── examples/                         # Host-owned executable demonstrations
├── docs/                             # Capability contracts and integration guides
├── assets/                           # Component and business illustrations
├── .github/workflows/                # Continuous integration checks
├── Cargo.toml                        # Core package and optional persistence feature
├── pyproject.toml                    # Python packaging, extras and Maturin configuration
├── LICENSE                           # Apache License 2.0 terms
├── NOTICE                            # Project attribution and contact information
├── ARCHITECTURE.md                   # Correctness, trust and ownership contracts
└── README.md                         # Introduction and usage entry points
```

Project licensing and attribution are recorded in [LICENSE](../LICENSE) and [NOTICE](../NOTICE); package metadata declares `Apache-2.0`.

The integrations directory contains two different kinds of integration: framework adapters (`langgraph.py`, `openai_agents.py`, `google_adk.py`, `claude_agents.py`) and runtime-provider facades (`wasmtime.py`, `bounded_expression.py`). Framework execution alone does not establish scoped runtime-enforced assurance. The Wasmtime provider also contains a Python runtime helper; the native provider/host/broker remain part of its reviewed trust boundary.

## Enforce ownership

| Component | Owns | Must not own |
| --- | --- | --- |
| Rust Core | Authoritative domain state, dependency provenance, validity decisions, execution-aware planning and atomic publication. | Agent orchestration, model calls or automatic plan execution. |
| Dependency engine | Private incremental validity evaluation against captured generations. | Business policies, execution eligibility or the authoritative provenance ledger. |
| Persistence | Durable domain storage, transactions, exclusive ownership, recovery and engine reconstruction. | Independent coherence rules, a second planner or automatic provider trust restoration. |
| Provider SPI | Versioned native execution, profile, input and broker contracts. | Provider implementations, infrastructure or assurance assignment. |
| Provider host | Reviewed native installations, explicit provider invocation, broker lifecycle and verification handoff. | Independent publication authority or scheduling recomputation. |
| Runtime providers | Bounded workload execution and input mediation within independently validated profiles. | Final evidence admission, self-selected assurance or application orchestration. |
| Python bindings | Language interoperability, opaque native handles, ownership transport and error translation. | Domain correctness rules or a parallel authority. |
| Python SDK | Typed developer interfaces and immutable translated snapshots. | Independent authoritative validity, dependency or planning state. |
| Framework adapters | Framework execution/session mappings, input capture and result registration through the SDK. | Ownership of orchestration, duplicate validity logic or inferred dependency completeness from callbacks/state access. |

Provider implementations and reviewed installers are privileged trusted code. Ordinary SDK consumers cannot manufacture verified evidence from arbitrary manifests, signatures or completeness flags. The authority controls assurance classification and checks every captured input before publication, even when subsequent validity uses a narrower verified consumed set.

## Extend components

| I want to… | Start here | Related contract or verification |
| --- | --- | --- |
| Understand the domain model | [`src/domain.rs`](../src/domain.rs), then [`src/lib.rs`](../src/lib.rs). | [Architecture](../ARCHITECTURE.md); [`tests/core.rs`](../tests/core.rs). |
| Change dependency selection or invalidation | [`src/store.rs`](../src/store.rs) for selection/provenance and [`src/engine.rs`](../src/engine.rs) for engine validity. Use [`src/graph.rs`](../src/graph.rs) for cycle checks. | [`tests/strategies.rs`](../tests/strategies.rs) and engine contract tests inside `engine.rs`. |
| Change execution dispositions or plan explanations | The planner in [`src/store.rs`](../src/store.rs) and contracts in [`src/domain.rs`](../src/domain.rs). | [`tests/execution_semantics.rs`](../tests/execution_semantics.rs). |
| Understand atomic ordinary/multi-output publication | [`src/store.rs`](../src/store.rs); for durable commits, [`src/persistence/driver.rs`](../src/persistence/driver.rs). | Core/strategy tests and native persistence unit tests. |
| Modify retention, collection or capacity rules | [`src/lifecycle.rs`](../src/lifecycle.rs). | [Lifecycle guide](lifecycle-management.md); [`tests/lifecycle.rs`](../tests/lifecycle.rs). |
| Extend durable storage or recovery | [`src/persistence/`](../src/persistence/), beginning with `driver.rs`, `model.rs` and `recovery.rs`. | [Durable guide](durable-authorities.md); native `tests.rs`, `authority_tests.rs` and `recovery_tests.rs` in that module. |
| Understand runtime evidence admission | [`src/provider_admission.rs`](../src/provider_admission.rs), then [`crates/provider-host/src/lib.rs`](../crates/provider-host/src/lib.rs). | [Admission guide](atomic-evidence-admission.md); [`provider_tests/`](../provider_tests/). |
| Develop another runtime enforcement provider | [`crates/provider-spi/`](../crates/provider-spi/), existing [`providers/`](../providers/) and the reviewed native catalog. | [Provider development](provider-development.md); [`crates/provider-host/tests/contracts.rs`](../crates/provider-host/tests/contracts.rs). Validate the actual mediation boundary, not only trait conformance. |
| Integrate another agent framework | [`python/co2/integrations/`](../python/co2/integrations/) and the public SDK. | Existing framework guides and their matching suites under [`agent_frameworks_tests/`](../agent_frameworks_tests/). Keep framework dependencies optional. |
| Extend the Python API | [`python/co2/_api.py`](../python/co2/_api.py), [`_models.py`](../python/co2/_models.py), [`__init__.py`](../python/co2/__init__.py), native binding and [`_native.pyi`](../python/co2/_native.pyi). | [SDK guide](python-sdk.md); [`python_tests/`](../python_tests/) and [`examples/python_sdk_parity.rs`](../examples/python_sdk_parity.rs). Add domain behavior in Rust first. |
| Learn through examples | [`examples/lending.py`](../examples/lending.py), [`selective_plan.rs`](../examples/selective_plan.rs), [`durable_restart.py`](../examples/durable_restart.py), [`provider_substitution.py`](../examples/provider_substitution.py). | Synthetic host execution demonstrates the public contracts without real lending decisions. |
| Change CI coverage | [`.github/workflows/`](../.github/workflows/). | [Current CI scope](../ARCHITECTURE.md#continuous-integration). |

Core admission, engine and persistence tests also live alongside their implementation modules; `tests/` is not the complete native test inventory. Framework/provider test directories exercise different optional boundaries. Mock execution and opt-in live/runtime tests must remain distinguishable.

## Separate build responsibilities

| Configuration | Owns |
| --- | --- |
| [`Cargo.toml`](../Cargo.toml) | Core dependencies and features. Default Core needs no SQLite or runtime provider; `persistence-sqlite` explicitly enables native durable storage. |
| Supporting crate/provider `Cargo.toml` files | Separate SPI, host and implementation dependency boundaries. Use the relevant `--manifest-path`; these are not automatically a root Cargo workspace. |
| [`bindings/python/Cargo.toml`](../bindings/python/Cargo.toml) | PyO3 native extension and explicit `persistence`, `wasmtime-provider`, `expression-provider` and `reference-providers` build features. |
| [`pyproject.toml`](../pyproject.toml) | Python metadata, optional framework/runtime packages and Maturin packaging of `co2._native`. A Python extra does not enable a native Cargo feature. |

A framework extension normally belongs in the Python integration layer and consumes public Co2 contracts. A new reviewed enforcement runtime belongs behind the provider SPI, host and installer boundary. A new domain rule belongs in Rust and must be shared by memory and durable operation. Keep Salsa, framework-specific types and provider-specific execution details out of public domain contracts.

For behavior and correctness guarantees, continue with [Architecture](../ARCHITECTURE.md). For installation and usage, use the [Python SDK](python-sdk.md), [provider development](provider-development.md), [lifecycle](lifecycle-management.md) and [durable authority](durable-authorities.md) guides.
