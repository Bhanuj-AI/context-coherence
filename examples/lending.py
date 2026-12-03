"""Synthetic host-owned lending scenario; no LLM or external operation is executed."""
from __future__ import annotations

from co2 import (
    ArtifactRef, Coherence, Declaration, DeclarationSource, DependencyRef, DependencyStrategy,
    ExecutionKind, OutputSubmission, PlanAction, PlanPolicy, ResourceRef,
)


def declared(strategy: DependencyStrategy, dependencies: tuple[DependencyRef, ...]) -> Declaration | None:
    if strategy is DependencyStrategy.EXPLICIT_STRUCTURED:
        # Trusted host code asserts completeness per output; not model-provided.
        return Declaration(DeclarationSource.DEVELOPER, dependencies)
    return None


def run(strategy: DependencyStrategy) -> None:
    core = Coherence()
    for resource in ("customer-status", "lending-policy", "credit-history"):
        core.register_resource(resource, "v1")
    accessible = ("customer-status", "lending-policy", "credit-history")
    core.begin("assess-1", "assessments", resources=accessible, strategy=strategy, execution=ExecutionKind.DETERMINISTIC)
    if strategy is DependencyStrategy.RUNTIME_ENFORCED:
        scope = core.context("assess-1")
        for resource in accessible:
            scope.resource(resource)
        # This host is not isolated. Observations therefore do not narrow context.
    # Synthetic resource values are controlled by this host and match the v1 tokens.
    status, policy, history = "active", "active customers only", "good"
    core.complete_outputs("assess-1", [
        OutputSubmission("eligibility", "eligibility-1", f"eligible={status == 'active'} ({policy})".encode(), declared(strategy, (ResourceRef("customer-status"), ResourceRef("lending-policy")))),
        OutputSubmission("credit", "credit-1", f"credit={history}".encode(), declared(strategy, (ResourceRef("credit-history"),))),
    ])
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
    core.register_resource("customer-status", "v2")
    policy_option = PlanPolicy(allow_probabilistic_recomputation=True)
    plan = core.plan(policy_option)
    print(f"\n{strategy.value}: customer status v1 -> v2")
    for item in plan.steps:
        print(f"  {item.computation}/{item.output}: {item.action.value}  validity={item.validity.value}  assurance={item.assurance.value}")
        print(f"    reasons: {item.reasons}")
        for cause in item.causes:
            print(f"    path: {cause.artifact_path}  cause: {cause.reason}")
    credit_action = next(s.action for s in plan.steps if s.output == "credit")
    assert credit_action is (PlanAction.REUSE if strategy is DependencyStrategy.EXPLICIT_STRUCTURED else PlanAction.RECOMPUTE)
    assert next(s.action for s in plan.steps if s.computation == "recommendation") is PlanAction.RECOMPUTE
    assert next(s.action for s in plan.steps if s.computation == "human-approval") is PlanAction.REVALIDATE
    assert next(s.action for s in plan.steps if s.computation == "funding") is PlanAction.ESCALATE


if __name__ == "__main__":
    for selected in DependencyStrategy:
        run(selected)
