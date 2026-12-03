# Assess performance and headroom

[06 — Reference](reference.md) · [Operational choices](operations.md)

Selective recomputation is useful when the work avoided exceeds the cost of tracking, validation, planning and retained state. A cheap calculation over frequently changing inputs can cost less to repeat than to track. Measure the full host workflow, not only planner latency. No universal throughput, memory, inference-cost reduction or adoption threshold is promised.

## Choose routing

`plan_actions()` returns dispositions and ordered reasons without expanded causal paths. `plan()` returns all paths; `explain_artifact()` targets one current output. Successful detailed results are complete and deterministically ordered. A stale chain can contain quadratic aggregate path entries, and branching can produce exponentially many paths. The default 16 MiB causal-model budget rejects oversized detail before path allocation. It does not cap process memory or make a huge requested budget safe.

Existing native safety regressions exercise a 10,000-node chain on a 512 KiB caller stack and durable reconstruction of 1,800 outputs. These are executed correctness cases, not arbitrary-depth or graph-capacity guarantees. See [supported workload limits](capabilities.md#size-workloads) and [budget accounting](planning-and-identities.md#budget-explanation-volume).

## Interpret retained measurements

The following selected observations come from existing deterministic native release-build trials on one Apple Silicon/macOS/APFS machine, with pinned dependencies and SQLite 3.54.1 using DELETE/EXTRA/requested fullfsync. They were not rerun for this documentation edit and are not measurements of every later binding/platform revision. Builds/tests were excluded from timing windows; one timed child ran at a time. The supervisor sampled RSS every 100 ms and stopped above 1.5 GiB. Those harness limits are not library limits. Trial medians below are not pooled percentiles or service-level objectives.

| Workload and conditions | Observed result | Practical qualification |
| --- | --- | --- |
| 10,000 repeated durable attempts on a fixed current output with periodic collection; three independent final trials | Median 375.445 seconds, 26.635 attempts/s, 30,417 writes; peak RSS median 18.0 MiB (16.5–18.7). | Not 10,000 simultaneous current nodes; includes source/collection mutations. Custom capacities differ from `LifecycleConfig.bounded()`. Synchronous storage dominates. |
| 1,000-current-node chain, full workflow action planning | Median cold plan 2.127 ms; peak process RSS 16.3 MiB. | Whole-process peak includes more than planner allocations. Machine/topology dependent. |
| Same chain size, detailed planning | Median cold plan 186.212 ms; peak process RSS 117.1 MiB. | Complete causal paths dominate. Measurements predate the default detail-budget guard; current calls can reject before returning detail. |
| 10,000 and 100,000 deep-chain action planning only | Median cold plans 21.150 ms and 245.627 ms; process peaks 62.9 MiB and 579.5 MiB. | Planning-only exploration is not complete execution validation. Historical full-chain failures remain in original evidence; later stack-safety regressions are separate correctness checks. |
| 32 durable publications of 1 MiB each; three final section-write trials | Median 19.289 seconds and 0.517 logical GiB written; peak RSS 736.1 MiB (735.9–740.9). | Logical writes are not device writes. Full image checks and records-section replacement remain; payload retention is not a process-memory cap. |

The original dataset retains failures, timeouts and supervisor-stopped cases. These selected observations do not replace that full dataset, establish statistical significance, or imply real-model savings. No historical results were regenerated or relabelled as current documentation validation.

## Budget mutation and recovery costs

Managed identity bundles reduce reservation transactions: attempt/artifact reservations can share one mutation. Invocation capture and publication remain separate. Provider preparation batches missing attempt/execution/artifact identities; first distinct broker reads still record durable observations. No asynchronous commit or weaker synchronization is implied.

Durable writes validate the complete candidate and the old stored image. Only changed complete sections are written, but changing a record still rewrites the records section. Recovery reads/validates full state and reconstructs the private engine. Retained payload, required historical closure, source/provider decisions and disk latency therefore remain important costs. Logical collection does not shrink files; explicit compaction needs additional disk and memory headroom.

## Measure application

Record current graph shape, changed fraction, source sizes, retained history, declaration trust, execution cost, native variant, storage, interpreter/compiler and process conditions. Separate initialization, steady-state work, planning, publication, collection and recovery. Distinguish logical payload from RSS, nested timings from additive totals, and missing provider usage from zero usage.

The [synthetic model comparison](llm-experiment.md) captures actual invocation counts, provider-reported token usage where available, latency and separate cost estimates. Mock counters demonstrate routing, not model quality, token savings or billing. No schema or text similarity establishes semantic equivalence. Evaluate your own dependency contract and failure cases before relying on any saving.
