"""Compare dependency strategies and execution-aware dispositions.

Run: python examples/lending.py (base Co2 SDK). All data is synthetic.
For each strategy the host publishes assessments, a canned recommendation, and
historical approval/funding records, then reports a changed status. The plan shows
which artifacts can be reused, recomputed, revalidated, or escalated. No model,
human decision, transfer, or other external action is performed.
"""
from __future__ import annotations

from co2 import (
    ArtifactRef, Coherence, Declaration, DeclarationSource, DependencyRef, DependencyStrategy,
    ExecutionKind, OutputSubmission, PlanAction, PlanPolicy, ResourceRef,
)


def declared(strategy: DependencyStrategy, dependencies: tuple[DependencyRef, ...]) -> Declaration | None:
    """Build a trusted per-output declaration for the structured strategy only.

    The caller must ensure the listed inputs are complete for the producer.
    """
    if strategy is DependencyStrategy.EXPLICIT_STRUCTURED:
        # Trusted host code asserts completeness per output; not model-provided.
        return Declaration(DeclarationSource.DEVELOPER, dependencies)
    return None


def run(strategy: DependencyStrategy) -> None:
    """Publish a synthetic lending graph and print its plan after status changes.

    ``strategy`` controls dependency selection. Historical approval and funding
    are records of synthetic prior work; no external operation is performed.
    """
    core = Coherence()
    for resource in ("customer-status", "lending-policy", "credit-history"):
        core.register_resource(resource, "v1")
    accessible = ("customer-status", "lending-policy", "credit-history")
    # Capture every input this invocation can access before producing outputs.
    core.begin("assess-1", "assessments", resources=accessible, strategy=strategy, execution=ExecutionKind.DETERMINISTIC)
    if strategy is DependencyStrategy.RUNTIME_ENFORCED:
        scope = core.context("assess-1")
        for resource in accessible:
            scope.resource(resource)
        # This host is not isolated. Observations therefore do not narrow context.
    # Synthetic resource values are controlled by this host and match the v1 tokens.
    status, policy, history = "active", "active customers only", "good"
    # Eligibility depends on status and policy; credit uses only history.
    # The declarations apply per output only in the structured strategy.
    core.complete_outputs("assess-1", [
        OutputSubmission("eligibility", "eligibility-1", f"eligible={status == 'active'} ({policy})".encode(), declared(strategy, (ResourceRef("customer-status"), ResourceRef("lending-policy")))),
        OutputSubmission("credit", "credit-1", f"credit={history}".encode(), declared(strategy, (ResourceRef("credit-history"),))),
    ])
    # The downstream recommendation depends on both published artifacts.
    artifacts = ("eligibility-1", "credit-1")
    core.begin("recommend-1", "recommendation", artifacts=artifacts, strategy=strategy, execution=ExecutionKind.PROBABILISTIC_REASONING)
    if strategy is DependencyStrategy.RUNTIME_ENFORCED:
        scope = core.context("recommend-1")
        eligibility, credit = (scope.artifact(id).value for id in artifacts)
    else:
        eligibility, credit = (core.record(id).artifact.value for id in artifacts)
    # Canned synthetic result; this example makes no model call.
    recommendation = b"recommend" if eligibility.startswith(b"eligible=True") and credit == b"credit=good" else b"review"
    core.complete_outputs("recommend-1", [OutputSubmission("recommendation", "recommendation-1", recommendation, declared(strategy, (ArtifactRef("eligibility-1"), ArtifactRef("credit-1"))))])
    # These are synthetic records of previous host actions, not actions Co2 performs.
    core.begin("approval-1", "human-approval", artifacts=["recommendation-1"], execution=ExecutionKind.HUMAN_DECISION)
    core.complete("approval-1", "approval-1", b"approved")
    core.begin("funding-1", "funding", artifacts=["approval-1"], execution=ExecutionKind.IRREVERSIBLE_OPERATION)
    core.complete("funding-1", "funding-1", b"synthetic historical funding record")
    # Reporting this change invalidates every artifact whose effective
    # dependency path reaches the earlier customer-status observation.
    core.register_resource("customer-status", "v2")
    # Probabilistic work is blocked by default; this is an explicit plan policy.
    # It permits a disposition, but does not execute or authorize the work.
    policy_option = PlanPolicy(allow_probabilistic_recomputation=True)
    plan = core.plan(policy_option)
    print(f"\n{strategy.value}: customer status v1 -> v2")
    for item in plan.steps:
        print(f"  {item.computation}/{item.output}: {item.action.value}  validity={item.validity.value}  assurance={item.assurance.value}")
        print(f"    reasons: {item.reasons}")
        for cause in item.causes:
            print(f"    path: {cause.artifact_path}  cause: {cause.reason}")
    # Check the policy-aware result: a human must revalidate and an irreversible
    # operation escalates even though the recommendation may be recomputed.
    credit_action = next(s.action for s in plan.steps if s.output == "credit")
    assert credit_action is (PlanAction.REUSE if strategy is DependencyStrategy.EXPLICIT_STRUCTURED else PlanAction.RECOMPUTE)
    assert next(s.action for s in plan.steps if s.computation == "recommendation") is PlanAction.RECOMPUTE
    assert next(s.action for s in plan.steps if s.computation == "human-approval") is PlanAction.REVALIDATE
    assert next(s.action for s in plan.steps if s.computation == "funding") is PlanAction.ESCALATE



def run_equivalence(durable: str | None = None) -> dict[str, int]:
    """Synthetic deterministic byte reuse; no external decision or model calls."""
    from co2 import (AuthorityReadiness, Coherence, DependencySemantics, EquivalenceLimits,
                     LifecycleConfig, RetentionPolicy, TrustedOutputContract, ReuseIneligibleError,
                     ReconciliationKind, InvalidIdentityError, IdentityKind)
    config = LifecycleConfig(retention=RetentionPolicy())
    core = (Coherence.create_durable_with_dependency_equivalence(durable, config, limits=EquivalenceLimits())
            if durable else Coherence.with_dependency_equivalence(config))
    versions = {"customer-status": "v1", "credit-history": "v1", "decoder": "v1"}
    counters = {"eligibility": 0, "credit": 0, "recommendation": 0, "audit": 0}
    try:
        core.register_resource("customer-status", versions["customer-status"])
        core.register_resource("credit-history", versions["credit-history"])
        core.register_mandatory_resource("decoder", versions["decoder"])
        def eligibility(n: int) -> None:
            counters["eligibility"] += 1
            core.begin(f"eligible-{n}", "eligibility", resources=["customer-status"], execution=ExecutionKind.DETERMINISTIC)
            # active -> active-reviewed changes context, while the output stays eligible.
            status = "active" if n == 1 else "active-reviewed"
            value = b"eligible" if status in {"active", "active-reviewed"} else b"ineligible"
            core.complete(f"eligible-{n}", f"eligibility-{n}", value)
        def audit(n: int, source: str) -> None:
            counters["audit"] += 1
            core.begin_contracted(f"audit-{n}", "audit", resources=["decoder"], artifacts=[source], contracts=[TrustedOutputContract(artifact_inputs=((source, DependencySemantics.ARTIFACT_VERSION),), mandatory_controls=("decoder",))], execution=ExecutionKind.DETERMINISTIC)
            core.complete(f"audit-{n}", f"audit-{n}", b"audited")
        eligibility(1)
        counters["credit"] += 1
        core.begin("credit-1", "credit", resources=["credit-history"], execution=ExecutionKind.DETERMINISTIC)
        core.complete("credit-1", "credit-1", b"good")
        inputs = ("eligibility-1", "credit-1")
        core.begin_contracted("recommend-1", "recommendation", resources=["decoder"], artifacts=inputs, contracts=[TrustedOutputContract(artifact_inputs=tuple((a, DependencySemantics.EXACT_BYTES) for a in inputs), mandatory_controls=("decoder",))], execution=ExecutionKind.DETERMINISTIC)
        counters["recommendation"] += 1
        eligible = core.record("eligibility-1").artifact.value
        credit = core.record("credit-1").artifact.value
        recommendation = b"recommend" if eligible == b"eligible" and credit == b"good" else b"review"
        core.complete("recommend-1", "recommendation-1", recommendation)
        original = core.record("recommendation-1")
        audit(1, "eligibility-1")
        core.begin("approval-1", "approval", artifacts=["recommendation-1"], execution=ExecutionKind.HUMAN_DECISION)
        core.complete("approval-1", "approval-1", b"historical synthetic approval")
        core.begin("funding-1", "funding", artifacts=["approval-1"], execution=ExecutionKind.IRREVERSIBLE_OPERATION)
        core.complete("funding-1", "funding-1", b"historical synthetic funding")
        versions["customer-status"] = "v2"
        core.register_resource("customer-status", versions["customer-status"])
        eligibility(2)
        # Atomic reconciliation performs its own validation; no preview is required.
        outcome = core.reconcile_reuse("recommendation-1")
        assert outcome.kind is ReconciliationKind.RECONCILED
        assert core.record("recommendation-1") == original
        actions = {s.computation: s.action for s in core.plan_actions().steps}
        assert actions["credit"] is PlanAction.REUSE
        assert actions["recommendation"] is PlanAction.REUSE
        assert actions["audit"] is PlanAction.RECOMPUTE
        assert actions["approval"] is PlanAction.REVALIDATE
        assert actions["funding"] is PlanAction.ESCALATE
        audit(2, "eligibility-2")
        current = core.current_validity("recommendation-1")
        coordinates = current.coordinates
        print("Recommendation execution reused; G/V/C/M:", (coordinates.artifact_generation, coordinates.value_revision, coordinates.continuity_epoch, coordinates.mandatory_guard_revision))
        print("Original snapshot current:", current.original_snapshot_current, "current basis:", current.basis.kind.value)
        print("Human approval:", actions["approval"].value, "funding:", actions["funding"].value)
        # A second equal refresh creates another witness so optional history can collect.
        eligibility(3)
        core.reconcile_reuse("recommendation-1")
        before = core.equivalence_statistics()
        core.collect_with_witness_budget(1)
        print("Witness retention:", before.retained_witnesses, "->", core.equivalence_statistics().retained_witnesses)
        versions["decoder"] = "v2"
        core.register_resource("decoder", versions["decoder"])
        try:
            core.reconcile_reuse("recommendation-1")
        except ReuseIneligibleError as exc:
            print("Mandatory control prevents reuse:", exc.reason.value)
        else:
            raise AssertionError("changed decoder must prevent reuse")
        if durable:
            issued = core.new_identity(IdentityKind.ATTEMPT)
            core.close()
            core = Coherence.open_durable_with_dependency_equivalence(durable)
            assert core.authority_status().readiness is AuthorityReadiness.RECOVERY_REQUIRED
            assert core.historical_artifact("recommendation-1").record == original
            for resource in core.authority_status().pending_sources:
                core.reconcile_source(resource, versions[resource])
            # A real provider would also require owner re-enrollment or revocation.
            core.acknowledge_durable_equivalence_recovery()
            try:
                core.discard_identity(IdentityKind.ATTEMPT, issued)
            except InvalidIdentityError:
                pass
            else:
                raise AssertionError("old boot reservation survived")
            print("Recovered explicit readiness; no automatic execution or reconciliation:", core.authority_status().boot)
        print("Actual host execution counts:", counters)
        assert counters == {"eligibility": 3, "credit": 1, "recommendation": 1, "audit": 2}
        return counters
    finally:
        core.close()


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--equivalence", action="store_true", help="run trusted byte-equivalence example")
    parser.add_argument("--durable", help="create a fresh experimental equivalence database")
    args = parser.parse_args()
    if args.equivalence or args.durable:
        run_equivalence(args.durable)
    else:
        for selected in DependencyStrategy:
            run(selected)
