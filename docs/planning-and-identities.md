# Reserve work and inspect plans

[06 — Reference](reference.md) · [05 — Operate](operations.md)

A host routing hundreds of outputs usually needs dispositions before it needs every causal path. Use lightweight actions for routing, reserve fresh identities for replacement work and request detailed explanations only where diagnosis needs them.

The host owns execution. Co2 captures versioned context, validates completed results and reports which current outputs are reusable or eligible for new work. Every result still passes atomic validation when registered; a plan does not reserve inputs or authorize execution.

## Reserve Identities Together

```python
from co2 import Coherence, ExecutionKind, IdentityKind, LifecycleConfig

core = Coherence(LifecycleConfig.bounded())
core.register_resource("customer-status", "v1")
attempt, artifact = core.new_identities([
    IdentityKind.ATTEMPT, IdentityKind.ARTIFACT,
])
core.begin(attempt.value, "eligibility", resources=["customer-status"],
           execution=ExecutionKind.DETERMINISTIC)
core.complete(attempt.value, artifact.value, b"eligible")
```

`new_identities(kinds)` returns an ordered tuple of immutable `ReservedIdentity(kind, value)` snapshots. Rust returns `Vec<ReservedIdentity>` from `new_identities(&[IdentityKind])`. The authority preflights outstanding capacity, canonical identifier length and every requested per-kind counter before issuing any reservation. Repeated kinds use successive values. A failed bundle issues no identities; capacity diagnostics may advance, as for other rejected capacity operations. Each counter is unsigned 64-bit, monotonic and checked for exhaustion.

Durable authorities return identities only after their shared transaction commits. An empty request checks authority readiness and makes no durable change. The existing `new_identity` API remains available. Discard each unused reservation with `discard_identity(kind, value)`; serials are burned rather than recycled. Discarding several reservations remains separate mutations. Losing an acknowledgement does not make replay safe: uncertain commits fault the authority, and recovery burns outstanding reservations.

Native provider preparation batches only automatically allocated missing attempt, execution and artifact identities. Caller-supplied identities keep their existing validation. Reservation, invocation capture and publication remain distinct acknowledgement boundaries. Broker observations and evidence admission retain their own durable writes.

## Plan Actions Without Expanding Paths

```python
from co2 import PlanAction

core.register_resource("customer-status", "v2")
plan = core.plan_actions()
for step in plan.steps:
    print(step.computation, step.artifact, step.validity, step.action)
    if step.action is PlanAction.RECOMPUTE:
        detail = core.explain_artifact(step.artifact)
        print(detail.reasons, detail.causes)
```

`ActionPlan` contains `ActionPlanStep` values with the same execution classification, validity, disposition, current artifact identity, output slot, assurance and ordered reasons as `plan()`. It omits causal path vectors. Both interfaces share one native action planner, the same deterministic dependency order and the independent provenance/Salsa validity cross-check for every current output. Python only translates the native result.

Rust exposes `plan_actions()` and `plan_actions_with_policy(policy)`. Python accepts `plan_actions(policy=PlanPolicy())`. The default still blocks stale probabilistic reasoning; explicit `PlanPolicy(allow_probabilistic_recomputation=True)` changes eligibility through the existing policy. Human decisions, side effects, irreversible operations and blocked prerequisites retain their dispositions.

`explain_artifact(id, policy)` returns a complete `PlanStep` for one current artifact. Rust also provides `explain_artifact_with_policy`. Unknown IDs fail with the existing unknown-artifact error; superseded IDs fail with the existing stale-dependency error. Use `record(id)` or labelled durable history to inspect retained historical execution provenance. Detailed inspection computes a fresh point-in-time plan; results from separate calls need not describe the same authority revision.

## Budget Explanation Volume

`plan()` returns every causal path in deterministic order when the complete result fits its explanation budget. The default is `ExplanationBudget(max_bytes=16 * 1024 * 1024)`. An oversized call raises `ExplanationBudgetExceededError` before causal path allocation; it never returns a partial plan.

It does not truncate or summarise paths. A stale chain of N outputs can contain N(N+1)/2 total path entries across a detailed plan. Shared upstream branches can produce more paths.

Use `plan_actions()` when routing needs dispositions, then inspect selected artifacts explicitly. The same default budget applies to `explain_artifact`; only the selected output consumes its budget. `plan_actions` does not expand causes and is unaffected by this budget.

Python accepts `core.plan(policy, budget=ExplanationBudget(max_bytes=...))` and `core.explain_artifact(id, policy, budget=...)`. Rust offers `plan_with_budget(policy, budget)` and `explain_artifact_with_budget(id, policy, budget)`. A zero budget permits outputs with no causes. The conservative, portable accounting charges 1024 bytes per cause, 32 bytes plus UTF-8 length for each computation/artifact path identity, and UTF-8 lengths of owned reason strings. This is a causal-model limit, not an exact allocator, Python-object or process-memory quota; authority state, action headers and traversal scratch remain separate. Explicitly raising the limit requires corresponding host memory headroom.

The structural DAG certificate is private and reconstructable from current immutable provenance. It accelerates cycle checks and captured-input self-invalidation checks; it is neither a validity engine nor the public planning order. Recovery and collection rebuild it. Candidate publications install structural changes only after the entire output batch passes preflight.
