from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import sys
from pathlib import Path
from threading import Barrier, Event, Lock, current_thread
from typing import Any, TypedDict
import unittest
from uuid import uuid4

from langchain_core.runnables import RunnableConfig
from langgraph.checkpoint.memory import InMemorySaver
from langgraph.graph import END, START, StateGraph
from langgraph.types import RetryPolicy

from co2 import (
    Coherence, Declaration, DeclarationSource, DependencyAssurance, DependencyStrategy,
    ExecutionKind, OutputSubmission, PlanAction, PlanPolicy, ResourceDependency, StaleDependencyError,
)
from co2.integrations.langgraph import (
    LangGraphAdapter, NodeNotEligibleError, NodeResult, ResourceVersionMismatchError,
    UnsafeExecutionError, UnsupportedRecoveryError,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "examples"))
from langgraph_lending import build_workflow  # noqa: E402


class GraphState(TypedDict, total=False):
    session_id: str
    left: str
    right: str
    artifact: str
    version: str


def config(thread: str) -> RunnableConfig:
    return {"configurable": {"thread_id": thread}}


def make_graph(name: str, node: Any, *, checkpointer: Any = None, retry: RetryPolicy | None = None) -> Any:
    builder = StateGraph(GraphState)
    builder.add_node(name, node, retry_policy=retry)
    builder.add_edge(START, name)
    builder.add_edge(name, END)
    return builder.compile(checkpointer=checkpointer)


class IntegrationTest(unittest.TestCase):
    def test_lending_graph_selectively_recomputes_and_holds_effects(self) -> None:
        flow = build_workflow()
        state = flow.run()
        self.assertEqual(flow.counts["eligibility"], 2)
        self.assertEqual(flow.counts["credit"], 1)
        self.assertEqual(flow.counts["recommendation"], 2)
        self.assertEqual(flow.counts["funding"], 0)
        self.assertEqual(state["final_dispositions"], {"approval": "revalidate", "funding": "escalate"})
        self.assertEqual(state["observed_plan"], {"eligibility": "recompute", "credit": "reuse", "recommendation": "recompute", "approval": "revalidate", "funding": "escalate"})
        prior = state["prior_artifacts"]
        self.assertEqual(state["invalidation_paths"]["eligibility"], [[prior["eligibility"]]])
        self.assertEqual(state["invalidation_paths"]["credit"], [])
        self.assertIn([prior["recommendation"], prior["eligibility"]], state["invalidation_paths"]["recommendation"])
        plan = flow.adapter.plan(state["session_id"], config(flow.thread_id))
        steps = {s.computation: s for s in plan.steps}
        self.assertEqual(steps[flow.adapter.computation_id("credit")].action, PlanAction.REUSE)
        self.assertEqual(steps[flow.adapter.computation_id("eligibility")].action, PlanAction.REUSE)
        self.assertEqual(steps[flow.adapter.computation_id("recommendation")].action, PlanAction.REUSE)
        self.assertEqual(steps[flow.adapter.computation_id("approval")].action, PlanAction.REVALIDATE)
        self.assertEqual(steps[flow.adapter.computation_id("funding")].action, PlanAction.ESCALATE)
        credit = flow.adapter.reuse(state["session_id"], config(flow.thread_id), node="credit", artifact=state["credit"])
        self.assertEqual(credit.provenance.assurance, DependencyAssurance.DEVELOPER_DECLARED)
        # A completed assessment and recommendation were replaced by distinct IDs.
        self.assertNotEqual(state["eligibility"], state["credit"])
        self.assertNotEqual(state["recommendation"], state["credit"])
        for node in ("eligibility", "recommendation"):
            executions = [event for event in flow.executions if event.node == node]
            self.assertEqual(len(executions), 2)
            self.assertNotEqual(executions[0].attempt, executions[1].attempt)
            self.assertNotEqual(executions[0].artifact, executions[1].artifact)
            self.assertEqual(executions[0].computation, executions[1].computation)
            self.assertEqual(executions[1].record.invocation.attempt, executions[1].attempt)

    def test_parallel_real_graph_nodes_register_distinct_attempts(self) -> None:
        thread_id = "parallel"
        adapter = LangGraphAdapter(thread_id)
        adapter.register_resource("left", "v1"); adapter.register_resource("right", "v1")
        barrier = Barrier(2)
        seen: list[tuple[NodeResult, str]] = []
        lock = Lock()
        def make_node(name: str) -> Any:
            def node(state: GraphState, config: RunnableConfig) -> dict[str, str]:
                def work(_context: Any, _invocation: Any) -> bytes:
                    barrier.wait(timeout=5)
                    return name.encode()
                result = adapter.run_node(state["session_id"], config, node=name, versions={name: "v1"},
                    execution=ExecutionKind.DETERMINISTIC, work=work)
                with lock: seen.append((result, current_thread().name))
                return {name: result.artifact}
            return node
        builder = StateGraph(GraphState)
        builder.add_node("left", make_node("left")); builder.add_node("right", make_node("right"))
        builder.add_edge(START, "left"); builder.add_edge(START, "right")
        builder.add_edge("left", END); builder.add_edge("right", END)
        initial: GraphState = {"session_id": adapter.session_id}
        compiled: Any = builder.compile()
        state = compiled.invoke(initial, config(thread_id))
        self.assertEqual(len(seen), 2)
        self.assertEqual(len({x.attempt for x, _ in seen}), 2)
        self.assertEqual(len({x.artifact for x, _ in seen}), 2)
        self.assertEqual(len({thread for _, thread in seen}), 2)
        for result, _ in seen:
            self.assertEqual(result.thread_id, thread_id)
            self.assertEqual(result.session_id, adapter.session_id)
            self.assertEqual(result.computation, adapter.computation_id(result.node))
            self.assertEqual(result.record.invocation.computation, result.computation)
            self.assertEqual(result.record.invocation.attempt, result.attempt)
            self.assertEqual(result.record.artifact.id, result.artifact)
            observation = result.record.invocation.dependencies[0]
            self.assertIsInstance(observation, ResourceDependency)
            assert isinstance(observation, ResourceDependency)
            self.assertEqual(observation.observation.version, "v1")
        self.assertEqual({s.action for s in adapter.plan(adapter.session_id, config(thread_id)).steps}, {PlanAction.REUSE})
        adapter.validate_snapshot(state["session_id"], config(thread_id), {"left": state["left"], "right": state["right"]})

    def test_resource_change_during_graph_node_rejects_late_result(self) -> None:
        adapter = LangGraphAdapter("late")
        adapter.register_resource("r", "v1")
        entered, release = Event(), Event()
        attempts: list[str] = []
        def node(state: GraphState, config: RunnableConfig) -> dict[str, str]:
            def work(_ctx: Any, invocation: Any) -> bytes:
                attempts.append(invocation.attempt)
                entered.set()
                if not release.wait(5): raise TimeoutError("test timed out")
                return b"result"
            result = adapter.run_node(state["session_id"], config, node="node", versions={"r": state["version"]},
                execution=ExecutionKind.DETERMINISTIC, work=work)
            return {"artifact": result.artifact}
        graph = make_graph("node", node)
        with ThreadPoolExecutor(max_workers=1) as pool:
            future = pool.submit(graph.invoke, {"session_id": adapter.session_id, "version": "v1"}, config("late"))
            self.assertTrue(entered.wait(5))
            adapter.register_resource("r", "v2")
            release.set()
            with self.assertRaises(StaleDependencyError): future.result(timeout=5)
        self.assertEqual(adapter.plan(adapter.session_id, config("late")).steps, ())
        state = graph.invoke({"session_id": adapter.session_id, "version": "v2"}, config("late"))
        self.assertEqual(len(attempts), 2)
        self.assertNotEqual(attempts[0], attempts[1])
        self.assertEqual(adapter.reuse(adapter.session_id, config("late"), node="node", artifact=state["artifact"]).artifact.value, b"result")

    def test_real_langgraph_retry_uses_new_attempt_after_failed_work(self) -> None:
        adapter = LangGraphAdapter("retry"); adapter.register_resource("r", "1")
        attempts: list[str] = []
        class TransientFailure(Exception): pass
        def node(state: GraphState, config: RunnableConfig) -> dict[str, str]:
            def work(_ctx: Any, invocation: Any) -> bytes:
                attempts.append(invocation.attempt)
                if len(attempts) == 1: raise TransientFailure("first attempt")
                return b"success"
            result = adapter.run_node(state["session_id"], config, node="node", versions={"r": "1"},
                execution=ExecutionKind.DETERMINISTIC, work=work)
            return {"artifact": result.artifact}
        retry = RetryPolicy(initial_interval=0.001, jitter=False, max_attempts=2, retry_on=TransientFailure)
        state = make_graph("node", node, retry=retry).invoke({"session_id": adapter.session_id}, config("retry"))
        self.assertEqual(len(attempts), 2)
        self.assertNotEqual(attempts[0], attempts[1])
        self.assertEqual(adapter.reuse(adapter.session_id, config("retry"), node="node", artifact=state["artifact"]).artifact.attempt, attempts[1])

    def test_default_langgraph_retry_does_not_repeat_boundary_error(self) -> None:
        adapter = LangGraphAdapter("boundary"); adapter.register_resource("r", "2")
        graph_calls: list[int] = []
        work_calls: list[int] = []
        def node(state: GraphState, config: RunnableConfig) -> dict[str, str]:
            graph_calls.append(1)
            def work(_ctx: Any, _inv: Any) -> bytes:
                work_calls.append(1)
                return b"result"
            result = adapter.run_node(state["session_id"], config, node="node", versions={"r": "1"},
                execution=ExecutionKind.DETERMINISTIC, work=work)
            return {"artifact": result.artifact}
        retry = RetryPolicy(initial_interval=0.001, jitter=False, max_attempts=3)
        with self.assertRaises(ResourceVersionMismatchError):
            make_graph("node", node, retry=retry).invoke({"session_id": adapter.session_id}, config("boundary"))
        self.assertEqual(graph_calls, [1])
        self.assertEqual(work_calls, [])

    def test_failure_after_commit_is_not_silently_retried(self) -> None:
        adapter = LangGraphAdapter("postcommit"); adapter.register_resource("r", "1")
        class AfterCommit(Exception): pass
        calls = 0
        def node(state: GraphState, config: RunnableConfig) -> dict[str, str]:
            nonlocal calls
            result = adapter.run_node(state["session_id"], config, node="node", versions={"r": "1"},
                execution=ExecutionKind.DETERMINISTIC, work=lambda _ctx, _inv: b"ok")
            calls += 1
            raise AfterCommit(result.artifact)
        retry = RetryPolicy(initial_interval=0.001, jitter=False, max_attempts=2, retry_on=AfterCommit)
        with self.assertRaises(NodeNotEligibleError):
            make_graph("node", node, retry=retry).invoke({"session_id": adapter.session_id}, config("postcommit"))
        self.assertEqual(calls, 1)
        with self.assertRaises(UnsupportedRecoveryError):
            adapter.validate_snapshot(adapter.session_id, config("postcommit"), {})

    def test_namespaces_and_uuid_identifiers_prevent_cross_thread_collisions(self) -> None:
        core = Coherence()
        adapters = [LangGraphAdapter("same-thread-label", coherence=core) for _ in range(16)]
        def run(adapter: LangGraphAdapter) -> NodeResult:
            adapter.register_resource("r", "1")
            captured: list[NodeResult] = []
            def node(state: GraphState, config: RunnableConfig) -> dict[str, str]:
                result = adapter.run_node(state["session_id"], config, node="same-node", versions={"r": "1"},
                    execution=ExecutionKind.DETERMINISTIC, work=lambda _ctx, _inv: b"ok")
                captured.append(result)
                return {"artifact": result.artifact}
            make_graph("node", node).invoke({"session_id": adapter.session_id}, config("same-thread-label"))
            return captured[0]
        with ThreadPoolExecutor(max_workers=8) as pool:
            results = list(pool.map(run, adapters))
        self.assertEqual(len({x.session_id for x in results}), 16)
        self.assertEqual(len({x.computation for x in results}), 16)
        self.assertEqual(len({x.attempt for x in results}), 16)
        self.assertEqual(len({x.artifact for x in results}), 16)
        self.assertTrue(all(len(a.plan(a.session_id, config("same-thread-label")).steps) == 1 for a in adapters))
        with self.assertRaises(UnsupportedRecoveryError):
            adapters[0].reuse(adapters[0].session_id, config("same-thread-label"), node="same-node", artifact=results[1].artifact)

    def test_runtime_observation_and_model_declarations_keep_full_context(self) -> None:
        adapter = LangGraphAdapter("fallback")
        adapter.register_resource("a", "1"); adapter.register_resource("b", "1")
        def model(state: GraphState, config: RunnableConfig) -> dict[str, str]:
            def work(ctx: Any, _inv: Any) -> bytes:
                ctx.resource(adapter.resource_id("b"))
                return b"ok"
            r = adapter.run_node(state["session_id"], config, node="model", versions={"a": "1", "b": "1"},
                execution=ExecutionKind.DETERMINISTIC, strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
                declaration=Declaration(DeclarationSource.LLM, (adapter.resource_ref("a"),)), work=work)
            self.assertEqual(r.record.provenance.assurance, DependencyAssurance.LLM_FALLBACK)
            self.assertEqual(len(r.record.provenance.effective), 2)
            return {"artifact": r.artifact}
        make_graph("model", model).invoke({"session_id": adapter.session_id}, config("fallback"))
        runtime = adapter.run_node(adapter.session_id, config("fallback"), node="runtime", versions={"a": "1", "b": "1"},
            execution=ExecutionKind.DETERMINISTIC, strategy=DependencyStrategy.RUNTIME_ENFORCED,
            work=lambda ctx, _inv: (ctx.resource(adapter.resource_id("a")), b"ok")[1])
        self.assertEqual(runtime.record.provenance.assurance, DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
        self.assertEqual(len(runtime.record.provenance.effective), 2)
        adapter.register_resource("b", "2")
        self.assertTrue(all(s.action is PlanAction.RECOMPUTE for s in adapter.plan(adapter.session_id, config("fallback")).steps))

    def test_developer_omission_of_observed_read_falls_back(self) -> None:
        adapter = LangGraphAdapter("observed")
        adapter.register_resource("a", "1"); adapter.register_resource("b", "1")
        result = adapter.run_node(adapter.session_id, config("observed"), node="node", versions={"a": "1", "b": "1"},
            execution=ExecutionKind.DETERMINISTIC, strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
            declaration=Declaration(DeclarationSource.DEVELOPER, (adapter.resource_ref("a"),)),
            work=lambda ctx, _inv: (ctx.resource(adapter.resource_id("b")), b"ok")[1])
        self.assertEqual(result.record.provenance.assurance, DependencyAssurance.OBSERVED_OMISSION_FALLBACK)
        self.assertEqual(len(result.record.provenance.effective), 2)
        adapter.register_resource("b", "2")
        self.assertEqual(adapter.plan(adapter.session_id, config("observed")).steps[0].action, PlanAction.RECOMPUTE)

    def test_snapshot_rejects_unsupported_multi_output_state(self) -> None:
        core = Coherence()
        adapter = LangGraphAdapter("outputs", coherence=core)
        core.begin("direct", adapter.computation_id("node"), execution=ExecutionKind.DETERMINISTIC)
        core.complete_outputs("direct", [OutputSubmission("other", "other", b"value")])
        with self.assertRaises(UnsupportedRecoveryError):
            adapter.validate_snapshot(adapter.session_id, config("outputs"), {})

    def test_host_versions_and_policy_reject_ineligible_or_unsafe_work(self) -> None:
        adapter = LangGraphAdapter("policy"); adapter.register_resource("r", "1")
        ran: list[bool] = []
        def mark(_ctx: Any, _inv: Any) -> bytes:
            ran.append(True)
            return b""
        with self.assertRaises(ResourceVersionMismatchError):
            adapter.run_node(adapter.session_id, config("policy"), node="bad-version", versions={"r": "0"},
                execution=ExecutionKind.DETERMINISTIC, work=mark)
        self.assertEqual(ran, [])
        for kind in (ExecutionKind.UNKNOWN, ExecutionKind.HUMAN_DECISION, ExecutionKind.SIDE_EFFECTING_OPERATION, ExecutionKind.IRREVERSIBLE_OPERATION):
            with self.subTest(kind=kind), self.assertRaises(UnsafeExecutionError):
                adapter.run_node(adapter.session_id, config("policy"), node=str(kind), versions={}, execution=kind,
                    work=mark)
        past = adapter.record_historical(adapter.session_id, config("policy"), node="funding", versions={"r": "1"}, execution=ExecutionKind.IRREVERSIBLE_OPERATION, value=b"reported past effect")
        adapter.register_resource("r", "2")
        self.assertEqual(adapter.plan(adapter.session_id, config("policy")).steps[0].action, PlanAction.ESCALATE)
        with self.assertRaises(UnsafeExecutionError):
            adapter.run_node(adapter.session_id, config("policy"), node="funding", versions={"r": "2"}, execution=ExecutionKind.IRREVERSIBLE_OPERATION, work=mark)
        with self.assertRaises(NodeNotEligibleError):
            adapter.run_node(adapter.session_id, config("policy"), node="funding", versions={"r": "2"}, execution=ExecutionKind.DETERMINISTIC, work=mark)
        with self.assertRaises(UnsafeExecutionError):
            adapter.record_historical(adapter.session_id, config("policy"), node="funding", versions={"r": "2"}, execution=ExecutionKind.IRREVERSIBLE_OPERATION, value=b"new")
        self.assertEqual(past.record.artifact.id, past.artifact)
        self.assertEqual(ran, [])

    def test_probabilistic_recomputation_requires_explicit_policy(self) -> None:
        adapter = LangGraphAdapter("prob"); adapter.register_resource("r", "1")
        calls: list[str] = []
        def work(_ctx: Any, inv: Any) -> bytes:
            calls.append(inv.attempt)
            return b"synthetic"
        adapter.run_node(adapter.session_id, config("prob"), node="reasoning", versions={"r": "1"},
            execution=ExecutionKind.PROBABILISTIC_REASONING, work=work)
        adapter.register_resource("r", "2")
        with self.assertRaises(NodeNotEligibleError):
            adapter.run_node(adapter.session_id, config("prob"), node="reasoning", versions={"r": "2"},
                execution=ExecutionKind.PROBABILISTIC_REASONING, work=work)
        self.assertEqual(len(calls), 1)
        adapter.run_node(adapter.session_id, config("prob"), node="reasoning", versions={"r": "2"},
            execution=ExecutionKind.PROBABILISTIC_REASONING, policy=PlanPolicy(True), work=work)
        self.assertEqual(len(calls), 2)
        self.assertNotEqual(calls[0], calls[1])

    def test_checkpoint_recovery_and_superseded_state_are_rejected(self) -> None:
        adapter = LangGraphAdapter("checkpoint"); adapter.register_resource("r", "1")
        def node(state: GraphState, config: RunnableConfig) -> dict[str, str]:
            result = adapter.run_node(state["session_id"], config, node="node", versions={"r": state["version"]},
                execution=ExecutionKind.DETERMINISTIC, work=lambda _ctx, _inv: b"ok")
            return {"artifact": result.artifact}
        graph = make_graph("node", node, checkpointer=InMemorySaver())
        cfg = config("checkpoint")
        graph.invoke({"session_id": adapter.session_id, "version": "1"}, cfg)
        checkpoint = graph.get_state(cfg).values
        adapter.validate_snapshot(checkpoint["session_id"], cfg, {"node": checkpoint["artifact"]})
        restarted = LangGraphAdapter("checkpoint")
        with self.assertRaises(UnsupportedRecoveryError):
            restarted.validate_snapshot(checkpoint["session_id"], cfg, {"node": checkpoint["artifact"]})
        with self.assertRaises(UnsupportedRecoveryError):
            adapter.validate_snapshot(adapter.session_id, config("other-thread"), {"node": checkpoint["artifact"]})
        with self.assertRaises(UnsupportedRecoveryError):
            adapter.validate_snapshot(adapter.session_id, cfg, {})
        adapter.register_resource("r", "2")
        # Same live authority and current (but stale) artifact may be inspected
        # for planning; this is not a restored checkpoint.
        adapter.validate_snapshot(adapter.session_id, cfg, {"node": checkpoint["artifact"]})
        self.assertEqual(adapter.plan(adapter.session_id, cfg).steps[0].action, PlanAction.RECOMPUTE)
        result = adapter.run_node(adapter.session_id, cfg, node="node", versions={"r": "2"},
            execution=ExecutionKind.DETERMINISTIC, work=lambda _ctx, _inv: b"new")
        with self.assertRaises(UnsupportedRecoveryError):
            adapter.validate_snapshot(checkpoint["session_id"], cfg, {"node": checkpoint["artifact"]})
        adapter.validate_snapshot(adapter.session_id, cfg, {"node": result.artifact})


if __name__ == "__main__":
    unittest.main()
