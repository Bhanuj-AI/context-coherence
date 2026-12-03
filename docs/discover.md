# 01 — Discover

[Explore documentation](README.md) · Next: [02 — Get started](installation.md)

## Recognize changing context

An agent investigating a loan may consult employment status, credit history and an earlier recommendation. The status can change while the agent is still working. The old result may look plausible but no longer reflect the inputs the application considers current.

Applications need to answer two questions: **Which results still match their context? Which affected steps may be performed again?** A fresh credit assessment should not need to run again just because an unrelated status changed. A payment should not run again simply because the reasoning that preceded it became stale.

Without dependency tracking, applications commonly refresh everything, accept stale results, or maintain their own invalidation logic. Full refreshes can add computation, inference charges and latency. The amount saved by selective reuse depends on dependency accuracy, the changed fraction and the cost of the work avoided; Co2 does not promise a fixed saving.

## Co2 in Application

Co2 is an embedded context-coherence library. The host registers versions of source information and captures the inputs available to each computation. Co2 records completed results, detects reported dependency changes and returns a plan. The host decides what to execute.

```mermaid
flowchart LR
    S[Source systems] -->|Versions and snapshots| H[Application or agent framework]
    H -->|Capture inputs and publish results| C[Co2]
    C -->|Validity and execution-aware plan| H
    H -->|Explicitly chosen work| W[Agents and business operations]
```

The diagram shows responsibility, not a distributed service: Co2 runs inside the application. Existing frameworks still handle graph routing, agent sessions, retries and model calls. Co2 adds dependency validity and atomic result registration through optional adapters or direct SDK calls.

## Business use cases

| Illustrative application | Coherence problem | What the application can do with Co2 |
| --- | --- | --- |
| Lending workflow | Status changes after assessments complete. | Reuse independent credit work under a valid contract; replace affected reasoning; ask for renewed approval. |
| Insurance claims | A policy amendment changes coverage but not extracted claim facts. | Identify coverage-dependent results and route the decision for review. |
| Enterprise research | A source document is replaced while a report is being assembled. | Mark affected summaries stale and reject late results captured against older registered versions. |
| Data processing | A ruleset changes while some input datasets remain stable. | Track the ruleset as a versioned input and selectively replace dependent artifacts. |
| Long-running operations | An external action may have completed before a process failed. | Preserve historical records and keep uncertain effects out of automatic replay. External outcome reconciliation remains host-owned. |

These are product-fit illustrations, not validated customer deployments or real financial outcomes. The executable lending examples validate narrower synthetic behavior.

## When to adopt

Use Co2 when reusable results outlive a single request, inputs change, dependencies cross workflow branches, or repeating expensive/consequential work needs explicit handling. Adoption requires stable source identities, honest ordered versions, complete accessible context and correct execution classifications.

A one-shot function over immutable inputs may need only ordinary function calls. A cheap workflow that always changes every input may spend more on tracking than it saves. A cache with a single known key may already be sufficient. Co2 is also not a substitute for a workflow engine, authorization system, transactional payment protocol or arbitrary-code sandbox.

Choose conservative invocation-level tracking first. Narrowing dependencies through developer declarations requires an accurate host assertion. Scoped runtime enforcement requires a reviewed provider boundary and additional native configuration. Compare the [strategies](concepts.md#choose-dependency-confidence) and [measured trade-offs](performance.md) before adding complexity.

## Plan evaluation

Start with the [base lending quickstart](quickstart.md). Observe actual execution counts and stale-result rejection, then map one of your application's source changes to the same pattern. Measure your own work cost, change frequency, state growth and Co2 overhead using synthetic or appropriately controlled data. Separate model quality, dependency validity and external execution correctness; none proves the others.
