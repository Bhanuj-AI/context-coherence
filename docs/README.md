<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../assets/wordmark-light.png">
  <img src="../assets/wordmark-dark.png" alt="Co2 — Context Coherence" width="150">
</picture>

# Explore Co2

Use these six categories in order when learning Co2, or go directly to the task you need. All lending examples are synthetic. The application owns execution, routing, source truth and external effects.

## 01 — Discover

[Decide whether Co2 fits](discover.md): understand changing context, avoid repeating unaffected work and separate stale reasoning from consequential actions.

## 02 — Get started

[Install the appropriate configuration](installation.md), then [run the lending quickstart](quickstart.md). Begin with memory mode; add frameworks, native providers or durable storage only when needed.

## 03 — Understand

[Connect resources, attempts and artifacts](concepts.md). Understand dependency strategies, trust, invalidation and execution eligibility through one workflow.

## 04 — Build

[Follow practical tutorials](examples.md) for selective reuse, multiple outputs, concurrency and optional [LangGraph](langgraph-integration.md), [OpenAI Agents SDK](openai-agents-integration.md), [Google ADK](google-adk-integration.md) and [Claude Agent SDK](claude-agents-integration.md) integrations. Explore [model comparisons](llm-experiment.md) or [reviewed providers](provider-development.md) separately.

## 05 — Operate

[Handle failures and long-running state](operations.md), with detailed [lifecycle](lifecycle-management.md), [durable recovery](durable-authorities.md) and [planning budgets](planning-and-identities.md).

## 06 — Reference

[Find precise contracts](reference.md): APIs, architecture, configuration defaults, errors, SPI, compatibility, performance characteristics, limitations, security and contribution guidance.

## Dependency Equivalence — Proposed 0.2.0

- [Dependency equivalence, provenance continuity and witness-aware lifecycle](dependency-equivalence.md)
- [Concepts and native availability](concepts.md#native-dependency-equivalence)
- [Performance evidence and limitations](performance.md)
- [Interactive native benchmark charts](https://co2.bhanuj.ai/benchmarks#dependency-equivalence)

Published Python SDK v0.1.1 remains strict. Durable authorities and framework adapters
have no dependency-equivalence exposure in published wheels. Source framework integration is described in [explicit equivalence](framework-equivalence.md). The v0.2.0 SDK provides [explicit memory and experimental durable APIs](python-sdk.md#configure-dependency-equivalence).

## Durable Dependency Equivalence

Durable dependency equivalence extends Co2's dependency tracking and provenance continuity capabilities to persistent authorities using SQLite.

Available through explicit opt-in constructors and the optional persistence build, it preserves immutable execution records, continuity witnesses, revision coordinates and recovery guarantees across process restarts.

In v0.2.0, durable dependency equivalence remains an experimental capability. Existing strict durable authorities retain their established compatibility guarantees.

[Storage compatibility and recovery](durable-equivalence.md) covers fresh stores, atomic mutations, witness-aware collection and explicit recovery readiness.
The local source SDK exposes explicit experimental factories through the existing persistence native build. Published wheels and provider SPI contracts are unchanged. The source LangGraph adapter forwards explicit deterministic contracts. Existing strict durable storage is unchanged.
