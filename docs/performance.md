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

## Measure Native Byte Reuse

Historical preliminary native in-memory trials compare strict authority, equivalence-enabled
strict dependencies and explicit ExactBytes contracts. These are Rust-only source
capabilities; Python and durable authorities retain strict defaults.

On one Apple M5 Pro/macOS ARM64 host with Rust 1.95.0 release builds, 198 fresh-process
trials covered 22 workloads, three configurations and three repetitions. These test-library timings include test-only structural reference
checks as well as profiling; they are not instrumentation-free production timings.
The follow-up below measures the production library separately. A 32-node
chain refreshed 24 times executed 768 computations in strict mode versus 24 executions
and 744 explicit reconciliations in ExactBytes mode. End-to-end cycle times include
actual synthetic computation, registration, planning, assessment, reconciliation and
scheduled collection. All three modes use test-only allocator and mutex-timing hooks,
which can perturb short-operation and contention costs. Work settings are minimum
busy-spin targets. Medians across three trials:

| Synthetic work per execution | Strict | Enabled strict | ExactBytes |
|---|---:|---:|---:|
| 0 µs | 21.4 ms | 121.3 ms | 87.6 ms |
| 25 µs | 40.2 ms | 133.6 ms | 90.7 ms |
| 100 µs | 97.4 ms | 190.1 ms | 94.7 ms |
| 500 µs | 404.8 ms | 496.6 ms | 99.4 ms |

Avoidance alone does not establish savings. The sign changes between the measured
25-µs and 100-µs cases; the 100-µs benefit is small. A linear zero-work overhead estimate
is about 89 µs per avoided execution for this chain, not a universal threshold.
High-fan-in and larger graphs still incur substantial native validation overhead.
At eight callers, acquisition wait dominates summed API latency for the measured
shared-authority workload; no linear throughput scaling is claimed. These preliminary
measurements do not establish production p99 or memory-capacity guarantees.

Witness-aware collection reclaims unreferenced intermediate epochs while protecting
original snapshots and current/pending support. In the no-periodic-collection chain
case, explicit collection reduced 744 retained witnesses to 31 current witnesses.
Logical retained bytes, requested allocator bytes and RSS are different measurements;
none alone describes all memory. See [native contracts](dependency-equivalence.md)
for retention, capacity and compatibility boundaries.

## Qualify Scoped Native Validation

A bounded follow-up preserves the original 22-case parameters and separately confirms
results against the production Rust library, excluding test-only oracles, allocator
tracing and core timing hooks. There were 639 fresh-process trials across the matched
before/after matrix, production confirmations and explicitly labelled direct-call cases.
Three repetitions per case/mode used Rust 1.95.0 on one Apple M5 Pro/macOS ARM64 host.

One independent checker now validates operation-local prerequisite closures. Full
plans and collection still audit all outputs; publication still validates every
accessible invocation input. No validity cache survives a lock or operation.

Production-library median end-to-end milliseconds, with preview behaviour unchanged:

| Workload | Enabled strict before → after | ExactBytes before → after | ExactBytes direct |
|---|---:|---:|---:|
| baseline | 95.32 → 43.11 | 87.97 → 45.92 | 27.44 |
| larger | 3662.48 → 1496.00 | 3454.15 → 1599.55 | 820.09 |
| high-fanin | 4613.18 → 259.45 | 4724.35 → 340.75 | 202.70 |

Baseline is a 32-node chain over 24 refresh cycles; larger is a 256-node chain over
12 cycles; high-fan-in is 128 nodes, depth two, 64 inputs per consumer, over 12 cycles.
Payloads are 64 bytes, all replacements are equal and collection runs every five
cycles. Actual execution/avoidance counts and retained logical state stay unchanged.

Direct reconciliation uses the existing atomic API without an optional preliminary
assessment. It revalidates eligibility and does not execute work. The baseline linear
break-even estimate falls from about 108 µs to 52 µs with preview, or 27 µs directly,
per avoided execution. At a measured workflow using a 100-µs minimum work target, direct
reuse is about 3.2× faster than strict recomputation; at 500 µs, about 11.1×. These
estimates and workload observations are not universal thresholds. Cheap work can still
be faster to recompute, especially on deep graphs.

Cumulative traversal allocations and absolute mutex-held/wait time decrease, while
retained logical memory and peak measured heap remain essentially unchanged. Eight
callers still spend a high fraction of summed API latency waiting for the mutex.
No linear scaling, production p99 or memory-capacity guarantee is established.

The [shared native workload](../examples/native_performance.rs) links the production
library. Its explicit configuration uses `CO2_BENCH_*` variables and requires an output
path. See [native contracts](dependency-equivalence.md) for direct-call handling and
scoped/full audit boundaries. Timed workloads are not automatically executed in CI.

## Preserve Benchmark Cohorts

These dependency-equivalence measurements concern their recorded native Rust builds,
not newly built v0.2.0 wheels. Published v0.1.1 lacks equivalence; v0.2.0 adds
opt-in memory SDK/framework support and experimental durable factories. Native and
durable performance cohorts remain separate.
[Interactive charts and curated downloads](https://co2.bhanuj.ai/benchmarks#dependency-equivalence)
preserve all 213 optimisation configuration aggregates (639 trials), including losses
against cheap ordinary recomputation. Production-library ratios use summed refresh-cycle
elapsed, while eight-worker comparisons use the separate concurrent phase. Instrumented
allocation/lock diagnostics are explicitly separated. Historical before/after worktrees
were uncommitted: recorded per-file hashes, not current main alone, identify measured inputs.

## Experimental Durable Equivalence Measurements

A separate native SQLite campaign measured 45 fresh-process trials across small/large
chains, high fan-in, 10 ms synthetic work and retained history. It compares ordinary
strict, equivalence-enabled strict and ExactBytes durable authorities using unchanged
DELETE/EXTRA/full-fsync durability. These results are not pooled with in-memory cohorts.

In the measured profiles, ExactBytes produced 1.19–2.32× end-to-end ratios against
ordinary Strict, including transaction and reconciliation costs. Enabled Strict was
approximately 1–8% slower. High-fan-in ExactBytes increased logical section writes despite
finishing sooner; immutable provenance and retained support add storage/memory cost.
Three trials on one macOS ARM64/APFS host establish neither a universal break-even nor
production capacity. The in-memory break-even estimate does not transfer to SQLite.

Transaction quantiles include commit and use bounded recent committed samples. Peak
process RSS includes SQLite, setup and recovery. Logical bytes are encoded payload
writes, not device traffic. See [experimental storage and qualification limits](durable-equivalence.md).
This is an opt-in Rust source experiment, not a supported Python or wheel capability.

## Inspect Accepted Measurement Inventory

[Machine-readable benchmark inventory](benchmark-inventory.json) separates published selective recomputation, preliminary native equivalence, native optimisation, experimental durable operation and witness lifecycle. It preserves aggregate values, workload parameters, hardware, baseline boundaries and source-summary hashes. None is a new 0.2.0 wheel benchmark. Publication review remains separate; derived estimates are labelled.
