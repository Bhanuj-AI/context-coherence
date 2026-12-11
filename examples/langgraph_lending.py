"""Route a synthetic lending graph with the Co2 LangGraph adapter.

Run: python examples/langgraph_lending.py after installing the langgraph extra.
The graph executes independent assessments, publishes a recommendation, changes
status and routes according to the Co2 plan. Expect eligibility/recommendation
twice and credit once; no funding runs. LangGraph owns routing and Co2 owns its
artifact validity records; graph checkpoints are not proof of Co2 validity.
"""
from __future__ import annotations

from collections import Counter
from dataclasses import dataclass
from threading import Lock
from typing import Any, TypedDict, cast
from uuid import uuid4

from langchain_core.runnables import RunnableConfig
from langgraph.graph import END, START, StateGraph

from co2 import (
    Declaration, DeclarationSource, DependencyStrategy, ExecutionKind,
    PlanAction, ResourceRef,
)
from co2.integrations.langgraph import LangGraphAdapter, NodeResult


class LendingState(TypedDict, total=False):
    session_id: str
    versions: dict[str, str]
    status: str
    policy: str
    credit_history: str
    eligibility: str
    credit: str
    recommendation: str
    approval: str
    funding: str
    route: str
    final_dispositions: dict[str, str]
    observed_plan: dict[str, str]
    invalidation_paths: dict[str, list[list[str]]]
    prior_artifacts: dict[str, str]


@dataclass
class LendingWorkflow:
    adapter: LangGraphAdapter
    graph: Any
    counts: Counter[str]
    executions: list[NodeResult]
    counts_lock: Lock
    thread_id: str

    def initial_state(self) -> LendingState:
        return {"session_id": self.adapter.session_id,
                "versions": {"status": "v1", "policy": "v1", "credit-history": "v1"},
                "status": "active", "policy": "active customers only", "credit_history": "good"}

    def run(self) -> LendingState:
        return cast(LendingState, self.graph.invoke(self.initial_state(), {"configurable": {"thread_id": self.thread_id}}))


def build_workflow(thread_id: str | None = None) -> LendingWorkflow:
    """Build a graph with explicit routing and an adapter bound to this run."""
    thread_id = thread_id or f"lending-{uuid4().hex}"
    adapter = LangGraphAdapter(thread_id)
    for resource in ("status", "policy", "credit-history"):
        adapter.register_resource(resource, "v1")
    counts: Counter[str] = Counter()
    executions: list[NodeResult] = []
    lock = Lock()

    def count(name: str) -> None:
        with lock:
            counts[name] += 1

    def assessment(state: LendingState, config: RunnableConfig, *, node: str) -> dict[str, str]:
        versions = state["versions"]
        # The host supplies the full accessible input snapshot. These trusted
        # output contracts are assertions; neither graph edges nor Co2 prove them.
        declared: tuple[ResourceRef, ...]
        if node == "eligibility":
            declared = (adapter.resource_ref("status"), adapter.resource_ref("policy"))
            status, policy = state["status"], state["policy"]
            def compute(_context: Any, _invocation: Any) -> bytes:
                count("eligibility")
                return f"eligible={status == 'active'} ({policy})".encode()
        else:
            declared = (adapter.resource_ref("credit-history"),)
            history = state["credit_history"]
            def compute(_context: Any, _invocation: Any) -> bytes:
                count("credit")
                return f"credit={history}".encode()
        result = adapter.run_node(state["session_id"], config, node=node, versions=versions,
            execution=ExecutionKind.DETERMINISTIC, strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
            declaration=Declaration(DeclarationSource.DEVELOPER, declared), work=compute)
        with lock:
            executions.append(result)
        return {node: result.artifact}

    def eligibility(state: LendingState, config: RunnableConfig) -> dict[str, str]:
        return assessment(state, config, node="eligibility")

    def credit(state: LendingState, config: RunnableConfig) -> dict[str, str]:
        return assessment(state, config, node="credit")

    # Resolve both input artifacts in the scoped context before producing bytes.
    def recommendation(state: LendingState, config: RunnableConfig) -> dict[str, str]:
        inputs = (("eligibility", state["eligibility"]), ("credit", state["credit"]))
        def compute(context: Any, _invocation: Any) -> bytes:
            count("recommendation")
            eligibility_data = context.artifact(state["eligibility"]).value
            credit_data = context.artifact(state["credit"]).value
            return b"recommend" if eligibility_data.startswith(b"eligible=True") and credit_data == b"credit=good" else b"review"
        result = adapter.run_node(state["session_id"], config, node="recommendation", versions={}, artifacts=inputs,
            execution=ExecutionKind.DETERMINISTIC, work=compute)
        with lock:
            executions.append(result)
        return {"recommendation": result.artifact}

    def seed_history(state: LendingState, config: RunnableConfig) -> dict[str, str]:
        # Host supplies synthetic historical records. No human is called and no
        # transfer is performed by the graph or adapter.
        count("seed_history")
        approval = adapter.record_historical(state["session_id"], config, node="approval", versions={},
            artifacts=(("recommendation", state["recommendation"]),), execution=ExecutionKind.HUMAN_DECISION, value=b"prior approval")
        funding = adapter.record_historical(state["session_id"], config, node="funding", versions={},
            artifacts=(("approval", approval.artifact),), execution=ExecutionKind.IRREVERSIBLE_OPERATION, value=b"synthetic past funding")
        with lock:
            executions.extend((approval, funding))
        return {"approval": approval.artifact, "funding": funding.artifact}

    # Update the Co2 resource token and the graph value together in this demo.
    def change_status(state: LendingState, config: RunnableConfig) -> dict[str, object]:
        count("status_change")
        adapter.register_resource("status", "v2")
        return {"status": "inactive", "versions": {**state["versions"], "status": "v2"}}

    # Validate graph state against Co2 before using the plan to choose a route.
    def plan_route(state: LendingState, config: RunnableConfig) -> dict[str, object]:
        count("plan")
        adapter.validate_snapshot(state["session_id"], config, {"eligibility": state["eligibility"], "credit": state["credit"],
            "recommendation": state["recommendation"], "approval": state["approval"], "funding": state["funding"]})
        # The snapshot check above catches graph/authority mismatches; planning
        # reports a point-in-time disposition and does not reserve the inputs.
        plan = adapter.plan(state["session_id"], config)
        actions = {s.computation: s.action for s in plan.steps}
        names = ("eligibility", "credit", "recommendation", "approval", "funding")
        observed = {name: actions[adapter.computation_id(name)].value for name in names}
        paths = {name: [list(cause.artifact_path) for step in plan.steps
                        if step.computation == adapter.computation_id(name) for cause in step.causes]
                 for name in names}
        graph_update: dict[str, object] = {"observed_plan": observed, "invalidation_paths": paths,
            "prior_artifacts": {"eligibility": state["eligibility"], "credit": state["credit"],
                                "recommendation": state["recommendation"], "approval": state["approval"], "funding": state["funding"]}}
        if (actions[adapter.computation_id("eligibility")] is PlanAction.RECOMPUTE
                and actions[adapter.computation_id("credit")] is PlanAction.REUSE
                and actions[adapter.computation_id("recommendation")] is PlanAction.RECOMPUTE
                and actions[adapter.computation_id("approval")] is PlanAction.REVALIDATE
                and actions[adapter.computation_id("funding")] is PlanAction.ESCALATE):
            # Explicitly reuse the unaffected artifact without running credit.
            adapter.reuse(state["session_id"], config, node="credit", artifact=state["credit"])
            graph_update["route"] = "recompute_eligibility"
        else:
            graph_update["route"] = "hold"
        return graph_update

    def route(state: LendingState) -> str:
        return state["route"]

    def review(state: LendingState, config: RunnableConfig) -> dict[str, object]:
        count("review")
        adapter.validate_snapshot(state["session_id"], config, {"eligibility": state["eligibility"], "credit": state["credit"],
            "recommendation": state["recommendation"], "approval": state["approval"], "funding": state["funding"]})
        plan = adapter.plan(state["session_id"], config)
        actions = {s.computation: s.action for s in plan.steps}
        approval = actions[adapter.computation_id("approval")]
        funding = actions[adapter.computation_id("funding")]
        return {"final_dispositions": {"approval": approval.value, "funding": funding.value}, "route": "hold"}

    # This node is a guard: no route should replay irreversible funding.
    def forbidden_funding(state: LendingState, config: RunnableConfig) -> dict[str, str]:
        count("funding")
        raise AssertionError("irreversible funding must not be automatically replayed")

    # LangGraph defines and runs the graph. Co2 never schedules these nodes.
    builder = StateGraph(LendingState)
    builder.add_node("eligibility", eligibility)
    builder.add_node("credit", credit)
    builder.add_node("recommendation", recommendation)
    builder.add_node("seed_history", seed_history)
    builder.add_node("change_status", change_status)
    builder.add_node("plan", plan_route)
    builder.add_node("eligibility_recompute", eligibility)
    builder.add_node("recommendation_recompute", recommendation)
    builder.add_node("review", review)
    builder.add_node("funding", forbidden_funding)
    builder.add_edge(START, "eligibility")
    builder.add_edge(START, "credit")
    builder.add_edge(["eligibility", "credit"], "recommendation")
    builder.add_edge("recommendation", "seed_history")
    builder.add_edge("seed_history", "change_status")
    builder.add_edge("change_status", "plan")
    builder.add_conditional_edges("plan", route, {"recompute_eligibility": "eligibility_recompute", "hold": END})
    builder.add_edge("eligibility_recompute", "recommendation_recompute")
    builder.add_edge("recommendation_recompute", "review")
    builder.add_conditional_edges("review", route, {"hold": END, "funding": "funding"})
    builder.add_edge("funding", END)
    return LendingWorkflow(adapter, builder.compile(), counts, executions, lock, thread_id)


def main() -> None:
    workflow = build_workflow()
    state = workflow.run()
    print("Graph node execution counts:", dict(workflow.counts))
    for event in workflow.executions:
        print(f"  {event.node}: computation={event.computation} attempt={event.attempt} artifact={event.artifact}")
    print("Human approval / irreversible funding:", state["final_dispositions"])
    assert workflow.counts["eligibility"] == 2
    assert workflow.counts["credit"] == 1
    assert workflow.counts["recommendation"] == 2
    assert workflow.counts["funding"] == 0


if __name__ == "__main__":
    main()
