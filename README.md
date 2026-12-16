<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/wordmark-light.png">
    <img src="assets/wordmark-dark.png" alt="Co2 — Context Coherence" width="220">
  </picture>
  <br>
  <img src="assets/mascot.png" alt="Python snake and Rust crab mascot for Co2" width="130">
</p>

# Co2 — Context Coherence

**Dependency-aware context validity and selective recomputation for AI agents and long-running computational workflows.**

An agent may finish an assessment after the information behind it has changed. Repeating the whole workflow wastes unaffected work; continuing with old results can lead to a stale decision. Repeating an approval or payment introduces a different risk.

Co2 tracks which results depend on changing information and produces an explainable plan for what can be reused, refreshed, recomputed or reviewed. Your application keeps control of execution and external actions. Co2 is a framework-independent embedded library, with a Python SDK and Rust API; it needs no separate service. Co2 tracks dependencies between computational artifacts, identifies stale context and produces explainable selective recomputation plans. Built with an authoritative Rust core and a typed Python SDK, Co2 enables applications to determine what remains valid, what needs recomputation and what must be blocked or reviewed before execution. Co2 does not orchestrate agents, execute plans or replace existing agent frameworks. The host retains execution ownership.

## Why Co2?

AI agents and computational workflows increasingly operate over shared, mutable and interconnected context.

When an underlying resource changes, applications often face three choices:

- Recompute everything, including unaffected results.
- Reuse existing results and risk operating on stale context.
- Implement custom dependency tracking and invalidation logic.

Co2 provides new approach:
- explicit dependency tracking,
- selective invalidation and
- execution-aware recomputation planning.

## Core Capabilities

| Capability | Description |
|---|---|
| Context Validity | Determine whether computational artifacts remain valid against captured dependency versions. |
| Selective Invalidation | Identify affected computations without unnecessarily invalidating independent artifacts. |
| Dependency Provenance | Preserve immutable invocation snapshots, dependency relationships and publication history. |
| Dependency Strategies | Support invocation-level tracking, structured per-output declarations and scoped runtime enforcement. |
| Recomputation Planning | Produce dependency-ordered plans with explicit dispositions and explainable causes. |
| Concurrent Execution Safety | Reject stale results, competing superseded attempts, duplicate identities and cyclic dependencies. |
| Runtime Enforcement | Admit verified runtime evidence through reviewed native providers and a shared broker. |
| Lifecycle Management | Support abandonment, safe collection, bounded retention and capacity controls. |
| Durable Recovery | Optionally persist authoritative state and recover behind explicit reconciliation gates. |
| Framework Agnostic | Integrate with existing agent frameworks without transferring execution ownership to Co2. |

## Architecture

```mermaid
flowchart TD
    A[Host Applications and Agent Frameworks]
    B[Python SDK]
    C[Native Python-Rust Bindings]
    D[Rust Core]
    E[Private Dependency Engine]
    F[Optional SQLite Persistence]
    G[Provider Host]
    H[Runtime Enforcement Provider SPI]
    I[Wasmtime Provider]
    J[Bounded Expression Provider]

    A --> B
    B --> C
    C --> D
    A -->|Native Rust API| D

    D --> E
    D --> F

    A --> G
    G <-->|Broker and Evidence Admission| D
    G --> H
    I -.->|Implements| H
    J -.->|Implements| H
```

- The Rust core is the authoritative implementation of dependency validity, artifact publication, execution semantics, lifecycle management and evidence admission.
- The Python SDK delegates to the native Rust implementation through PyO3 bindings. It does not maintain an independent coherence engine.
- The **Provider Host** is a trusted execution intermediary between the Coherence Core and runtime enforcement providers. Its responsibility is to coordinate controlled execution, establish which context inputs were actually consumed and submit the resulting output and evidence to the Co2 Core for validation and admission. It is not a separate infrastructure service, an agent orchestrator or an LLM provider.
- Salsa is used internally as a deterministic incremental dependency engine. Public Co2 contracts remain engine-neutral, and immutable artifact records and dependency provenance are maintained independently of Salsa.

Optional persistence stores authoritative domain state rather than the internal dependency engine representation.

See [Architecture and Guarantees](ARCHITECTURE.md) for the detailed architectural contracts.

## Dependency Strategies

Co2 supports three approaches to dependency tracking.

| Strategy | Behaviour | Trust boundary |
|---|---|---|
| Invocation-level | Retains the complete captured context as the dependency set. | Complete context supplied by the host. |
| Structured declarations | Supports independent output-level dependencies through trusted developer declarations. | Explicit host assertions with conservative fallback. |
| Runtime enforcement | Uses verified scoped runtime accesses and mandatory control dependencies when admitted through a reviewed provider. | Trusted provider installation, broker and native evidence admission. |

Invocation-level tracking is the conservative default.

Structured declarations allow independent outputs from the same invocation to retain different dependency sets. Missing, untrusted or inconsistent declarations fall back to the complete captured context.

Ordinary runtime observation through `ScopedContext` cannot establish the absence of ambient host access. Without admitted runtime enforcement evidence, Co2 conservatively retains the complete captured context.

All existing framework adapters retain this conservative runtime observation behaviour.

Regardless of the effective dependency strategy, publication validates the complete captured invocation snapshot before accepting a result.

## Execution-Aware Planning

Context validity and execution permission are separate concerns. An artifact becoming stale does not necessarily mean that its computation should be repeated. Co2 produces explicit planning dispositions:

| Disposition | Meaning |
|---|---|
| `Reuse` | The existing artifact remains valid and eligible for reuse. |
| `Refresh` | Refresh stale read-only work. |
| `Recompute` | Recompute stale work according to its execution classification and applicable policy. |
| `Block` | Automatic continuation is not permitted by the planning semantics. |
| `Revalidate` | Obtain renewed human validation or approval. |
| `Escalate` | Escalate irreversible work for explicit review. |

Deterministic computations may be recomputed when their context becomes stale.

Probabilistic recomputation requires explicit policy permission. Side-effecting operations are blocked when stale, irreversible operations require escalation, and human decisions require revalidation.

Unknown execution classifications are conservatively blocked.

A plan is a point-in-time classification. It is not an execution authorization, transaction protocol or guarantee of external consistency.

## 01 — Discover

When an underlying resource changes, applications often face three choices:

- Recompute everything, including unaffected results.
- Reuse existing results and risk operating on stale context.
- Implement custom dependency tracking and invalidation logic.

Co2 provides new approach:

- explicit dependency tracking,
- selective invalidation and
- execution-aware recomputation planning.

Consider a lending workflow in which customer eligibility depends on employment status, credit assessment depends on credit history, and a recommendation depends on both assessments.

```mermaid
flowchart LR
    A[Employment Status] --> C[Eligibility Assessment]
    B[Credit History] --> D[Credit Assessment]
    C --> E[Recommendation]
    D --> E
    E --> F[Human Approval]
    F --> G[Funding]
```

When employment status changes, the eligibility assessment and its downstream dependents may become stale, while the independent credit assessment remains valid. Co2 identifies these relationships and produces a dependency-ordered plan that respects the execution semantics of each computation. Not every stale computation should be automatically executed again.

This example uses synthetic data and simulated historical decisions. It makes no real lending decision or transfer. Selective credit reuse requires an accurate dependency contract.

[Explore business value and fit](docs/discover.md), including when a simple application does not need Co2.

## 02 — Get Started

[Co2 v0.2.0 release on PyPI](https://pypi.org/project/context-coherence/0.2.0/).

Install the **base in-memory SDK** with standard GIL-enabled CPython 3.11–3.14:

```sh
python -m venv .venv
. .venv/bin/activate
python -m pip install context-coherence
```

The distribution is named `context-coherence`; Python code uses `import co2`. Compatible wheels need no Rust compiler. See the [standalone Python example](docs/package-description.md#track-changing-context) or the [supported platform matrix](docs/capabilities.md).

From a source checkout, the installed SDK can run the synthetic lending example:

```sh
python examples/quickstart.py
```

The example asserts eligibility **2**, credit **1**, recommendation **2**, and rejection of a late result. No model provider or framework is required. Building from source requires Rust/Cargo 1.95+ and a native C toolchain; [development and native-feature builds](docs/installation.md) remain separate from installing a wheel.

[Choose an installation](docs/installation.md) → [Follow the lending quickstart](docs/quickstart.md).

## 03 — Understand

Learn how source versions, immutable results and execution attempts fit together. An artifact can be stale while its computation remains ineligible for replay. Model reasoning needs explicit recomputation policy; stale human decisions require revalidation, side effects block, and irreversible operations escalate.

[Build the mental model](docs/concepts.md). Plans classify work; they neither execute it nor grant authorization.

### Dependency Equivalence — 0.2.0

Dependency Equivalence adds trusted deterministic ExactBytes contracts alongside
strict ArtifactVersion semantics. Provenance Continuity records current support in
immutable witnesses without rewriting execution history. Mandatory Guard Protection
preserves control transitions across identical bytes and intermediate computations.

Published Python SDK v0.1.1 and its framework integrations do not expose
this capability.  v0.2.0 adds supported opt-in in-memory equivalence and
experimental fresh-store durable equivalence, with [framework integration](docs/framework-equivalence.md)
and LangGraph deterministic contract forwarding. It is not published yet. Native source requires feature `dependency-equivalence` and a fresh
`Coherence::with_dependency_equivalence` authority; ordinary constructors remain strict.
See [native contracts and lifecycle](docs/dependency-equivalence.md),
[performance evidence](docs/performance.md) and [interactive native charts](https://co2.bhanuj.ai/benchmarks#dependency-equivalence).

## 04 — Build

[Build a dependency-aware workflow](docs/examples.md), then choose an optional integration:

- [LangGraph](docs/langgraph-integration.md)
- [OpenAI Agents SDK](docs/openai-agents-integration.md)
- [Google ADK](docs/google-adk-integration.md)
- [Claude Agent SDK](docs/claude-agents-integration.md)

Frameworks keep orchestration. Co2 uses the same dependency authority across integrations. [Model comparison](docs/llm-experiment.md) and [reviewed runtime providers](docs/provider-development.md) are optional advanced paths.

## 05 — Operate

[Manage a long-running application](docs/operations.md): choose retention, handle stale results and capacity errors, budget explanations, and decide whether supported local persistence is needed. Recovery requires source and provider reconciliation; it does not restore framework sessions or prove external execution outcomes.

## 06 — Reference

[Browse technical references](docs/reference.md): [Python API](docs/api-reference.md), [Rust API](docs/rust-api.md), [architecture](ARCHITECTURE.md), [provider SPI](docs/provider-development.md), [supported configurations](docs/capabilities.md) and [known limitations](docs/known-limitations.md).

[Documentation index](docs/README.md) · [Contribute](CONTRIBUTING.md) · [Report security issues](SECURITY.md)

**Maintainer:** [Bhanuj.AI](https://bhanuj.ai) · contact@bhanuj.ai. **License:** [Apache-2.0](LICENSE), with [project attribution](NOTICE) and [third-party notices](THIRD_PARTY_NOTICES.md).

### Durable Dependency Equivalence

Durable dependency equivalence extends Co2's dependency tracking and provenance continuity capabilities to persistent authorities using SQLite.

Available through explicit opt-in constructors and the optional persistence build, it preserves immutable execution records, continuity witnesses, revision coordinates and recovery guarantees across process restarts.

In v0.2.0, durable dependency equivalence remains an experimental capability. Existing strict durable authorities retain their established compatibility guarantees.

See [storage compatibility and recovery requirements](docs/durable-equivalence.md) and the [typed Python API](docs/python-sdk.md#configure-dependency-equivalence).
