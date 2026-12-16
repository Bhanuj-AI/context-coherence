"""Contract forwarding and host reconciliation at the live LangGraph boundary."""
from __future__ import annotations

import asyncio
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import tempfile
from threading import Event
import unittest
from typing import Any

from langchain_core.runnables import RunnableConfig

import co2 as c
from co2.integrations.langgraph import LangGraphAdapter, NodeResult, UnsupportedRecoveryError
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "examples"))
from langgraph_lending import build_workflow

D = c.ExecutionKind.DETERMINISTIC
E = c.DependencySemantics.EXACT_BYTES
S = c.DependencySemantics.ARTIFACT_VERSION


class LangGraphEquivalenceTests(unittest.TestCase):
    def setUp(self) -> None:
        self.core = c.Coherence.with_dependency_equivalence(c.LifecycleConfig(retention=c.RetentionPolicy()))
        self.addCleanup(self.core.close)
        self.a = LangGraphAdapter("equivalence", coherence=self.core)
        self.sid = self.a.session_id
        self.config: RunnableConfig = {"configurable": {"thread_id": self.a.thread_id}}
        self.a.register_resource("source", "1")
        self.a.register_resource("unused", "1")
        self.core.register_mandatory_resource(self.a.resource_id("code"), "1")

    def source(self, version: str = "1", value: bytes = b"same", **kw: Any) -> NodeResult:
        return self.a.run_node(self.sid, self.config, node="source", versions={"source": version},
            execution=D, work=lambda ctx, inv: value, **kw)

    def consumer(self, source: NodeResult, name: str = "exact", mode: c.DependencySemantics = E, **kw: Any) -> NodeResult:
        contract = c.TrustedOutputContract(artifact_inputs=((source.artifact, mode),),
            mandatory_controls=(self.a.resource_id("code"),))
        return self.a.run_node(self.sid, self.config, node=name, versions={"code": "1"},
            artifacts=(("source", source.artifact),), contract=contract, execution=D,
            work=lambda ctx, inv: b"consumer:" + ctx.artifact(source.artifact).value, **kw)

    def replace(self) -> NodeResult:
        self.a.register_resource("source", "2")
        return self.source("2")

    def test_lending_actual_routing_and_history(self) -> None:
        flow = build_workflow(equivalence=True)
        self.addCleanup(flow.coherence.close)
        state = flow.run()
        self.assertEqual({n: flow.counts[n] for n in ("eligibility", "credit", "recommendation", "strict_report", "reconciliation", "funding")},
                         {"eligibility": 2, "credit": 1, "recommendation": 1, "strict_report": 2, "reconciliation": 1, "funding": 0})
        eligibility = [run for run in flow.executions if run.node == "eligibility"]
        self.assertEqual(eligibility[0].record.artifact.value, eligibility[1].record.artifact.value)
        self.assertNotEqual(eligibility[0].attempt, eligibility[1].attempt)
        self.assertNotEqual(eligibility[0].record.invocation.dependencies, eligibility[1].record.invocation.dependencies)
        self.assertEqual(state["final_dispositions"], {"approval": "revalidate", "funding": "escalate"})
        self.assertEqual(state["recommendation"], state["prior_artifacts"]["recommendation"])
        self.assertNotEqual(state["strict_report"], state["prior_artifacts"]["strict_report"])
        self.assertTrue(state["continuity"]["historical_record_unchanged"])
        self.assertFalse(state["continuity"]["original_snapshot_current"])
        self.assertEqual(state["continuity"]["epoch_after"], 2)

    def test_mixed_forwarding_plan_is_read_only_and_current_support(self) -> None:
        source = self.source()
        exact, strict = self.consumer(source), self.consumer(source, "strict", S)
        record = exact.record
        replacement = self.replace()
        self.assertIs(self.core.assess_reuse(exact.artifact).eligibility.kind, c.ReuseEligibilityKind.RECONCILIATION_ELIGIBLE)
        for _ in range(2): self.a.plan(self.sid, self.config)
        self.assertEqual(self.core.equivalence_statistics().retained_witnesses, 0)
        self.core.reconcile_reuse(exact.artifact)  # Direct admission needs no preview.
        self.assertEqual(self.a.reuse(self.sid, self.config, node="exact", artifact=exact.artifact), record)
        now = self.core.current_validity(exact.artifact)
        assert now.contract is not None
        self.assertEqual(now.contract.artifact_inputs, ((source.artifact, E),))
        self.assertEqual(now.captured_artifact_bindings[0].artifact, source.artifact)
        witness = self.core.continuity_witness(exact.artifact, 2)
        assert witness is not None
        self.assertEqual(witness.artifact_bindings[0].artifact, replacement.artifact)
        self.assertIs(self.core.assess_reuse(strict.artifact).eligibility.reason, c.ReuseRejection.STRICT_DEPENDENCY_CHANGED)
        self.core.register_resource(self.a.resource_id("code"), "2")
        self.assertEqual(now.contract.mandatory_controls, (self.a.resource_id("code"),))
        # A directly changed control is itself a strict resource dependency.
        with self.assertRaises(c.ReuseIneligibleError): self.core.reconcile_reuse(exact.artifact)
        self.assertIs(self.core.current_validity(exact.artifact).status.validity, c.ContextValidity.STALE)  # type: ignore[union-attr]
        self.assertEqual(self.core.equivalence_statistics().retained_witnesses, 1)

    def test_invalid_contracts_fail_before_host_execution(self) -> None:
        source = self.source()
        def forbidden(ctx: c.ScopedContext, inv: c.Invocation) -> bytes: self.fail("invalid contract executed")
        for contract, execution in [
            (c.TrustedOutputContract(artifact_inputs=((source.artifact, E),), mandatory_controls=(self.a.resource_id("code"),)), c.ExecutionKind.PROBABILISTIC_REASONING),
            (c.TrustedOutputContract(artifact_inputs=(("unknown", E),), mandatory_controls=(self.a.resource_id("code"),)), D),
            (c.TrustedOutputContract(), D),
        ]:
            with self.subTest(contract=contract, execution=execution), self.assertRaises(c.InvalidContractError):
                self.a.run_node(self.sid, self.config, node="bad", versions={}, artifacts=(("source", source.artifact),),
                    execution=execution, contract=contract, work=forbidden)
        with self.assertRaises(ValueError):
            self.a.run_node(self.sid, self.config, node="bad", versions={}, execution=D,
                contract=c.TrustedOutputContract(output="other"), work=forbidden)

    def test_strict_authority_requires_explicit_opt_in(self) -> None:
        core = c.Coherence()
        self.addCleanup(core.close)
        a = LangGraphAdapter("strict", coherence=core)
        config: RunnableConfig = {"configurable": {"thread_id": "strict"}}
        with self.assertRaises(c.EquivalenceDisabledError):
            a.run_node(a.session_id, config, node="bad", versions={}, execution=D,
                contract=c.TrustedOutputContract(), work=lambda ctx, inv: b"bad")

    def test_full_capture_rejects_late_result_even_for_unused_input(self) -> None:
        source = self.source()
        started, release = Event(), Event()
        def work(ctx: c.ScopedContext, inv: c.Invocation) -> bytes:
            started.set()
            if not release.wait(5): raise TimeoutError("test rendezvous")
            return b"result"
        contract = c.TrustedOutputContract(artifact_inputs=((source.artifact, E),), mandatory_controls=(self.a.resource_id("code"),))
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending = pool.submit(self.a.run_node, self.sid, self.config, node="late", versions={"code": "1", "unused": "1"},
                artifacts=(("source", source.artifact),), execution=D, strategy=c.DependencyStrategy.EXPLICIT_STRUCTURED,
                contract=contract, work=work)
            try:
                self.assertTrue(started.wait(5))
                self.a.register_resource("unused", "2")
            finally: release.set()
            with self.assertRaises(c.StaleDependencyError): pending.result(timeout=5)
        self.assertFalse(any(step.computation == self.a.computation_id("late") for step in self.core.plan().steps))
        self.assertEqual(self.core.lifecycle_statistics().active_attempts, 0)

    def test_failed_and_cancelled_work_abandons_without_publication(self) -> None:
        source = self.source()
        for name, failure in [("fail", RuntimeError("synthetic")), ("cancel", asyncio.CancelledError())]:
            def work(ctx: c.ScopedContext, inv: c.Invocation) -> bytes: raise failure
            with self.assertRaises(type(failure)):
                self.a.run_node(self.sid, self.config, node=name, versions={"code": "1"}, artifacts=(("source", source.artifact),),
                    execution=D, contract=c.TrustedOutputContract(artifact_inputs=((source.artifact, E),), mandatory_controls=(self.a.resource_id("code"),)), work=work)
        self.assertEqual(self.core.lifecycle_statistics().active_attempts, 0)
        self.assertEqual(len(self.core.plan().steps), 1)
        self.consumer(source, "retry")

    def test_pending_continuity_and_foreign_checkpoint_bindings(self) -> None:
        source = self.source()
        exact = self.consumer(source)
        self.core.begin("pending", "host-downstream", artifacts=[exact.artifact], execution=D)
        replacement = self.replace()
        self.core.reconcile_reuse(exact.artifact)
        with self.assertRaises(c.StaleDependencyError): self.core.complete("pending", "late", b"x")
        # Same artifact ID remains a live graph label. No checkpoint coordinate
        # is accepted as validity authority; reads come from Co2 after each check.
        self.a.validate_snapshot(self.sid, self.config, {"source": replacement.artifact, "exact": exact.artifact})
        self.assertEqual(self.core.current_validity(exact.artifact).coordinates.continuity_epoch, 2)
        with self.assertRaises(UnsupportedRecoveryError):
            self.a.validate_snapshot(self.sid, self.config, {"source": source.artifact, "exact": exact.artifact})
        other = LangGraphAdapter(self.a.thread_id, coherence=self.core)
        with self.assertRaises(UnsupportedRecoveryError): other.plan(self.sid, self.config)

    def test_runtime_fallback_is_not_strengthened_by_contract(self) -> None:
        source = self.source()
        result = self.consumer(source, strategy=c.DependencyStrategy.RUNTIME_ENFORCED)
        self.assertIs(result.record.provenance.assurance, c.DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
        self.replace()
        self.core.reconcile_reuse(result.artifact)
        self.assertIs(self.core.record(result.artifact).provenance.assurance, c.DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)

    def test_host_lifecycle_and_capacity_remain_authoritative(self) -> None:
        source = self.source()
        result = self.consumer(source)
        self.replace()
        witness = self.core.reconcile_reuse(result.artifact).witness
        with self.assertRaises(c.CapacityExceededError): self.core.collect_with_witness_budget(0)
        self.assertEqual(self.core.continuity_witness(result.artifact, 2), witness)
        self.core.collect()
        self.assertEqual(self.core.record(result.artifact), result.record)
        self.a.reuse(self.sid, self.config, node="exact", artifact=result.artifact)

    @unittest.skipUnless(c.persistence_available(), "optional persistence native build")
    def test_durable_graph_and_recovery_do_not_restore_graph_session(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "equivalence.db"
            core = c.Coherence.create_durable_with_dependency_equivalence(path)
            try:
                flow = build_workflow(equivalence=True, coherence=core)
                state = flow.run()
                artifact = state["recommendation"]
                original, witness = core.record(artifact), core.continuity_witness(artifact, 2)
            finally: core.close()
            reopened = c.Coherence.open_durable_with_dependency_equivalence(path)
            try:
                adapter = LangGraphAdapter(flow.thread_id, coherence=reopened)
                config: RunnableConfig = {"configurable": {"thread_id": flow.thread_id}}
                with self.assertRaises(c.RecoveryRequiredError): adapter.plan(adapter.session_id, config)
                for resource in reopened.authority_status().pending_sources:
                    reopened.reconcile_source(resource, "v2" if resource.endswith("/status") else "v1")
                reopened.acknowledge_durable_equivalence_recovery()
                self.assertEqual(reopened.record(artifact), original)
                self.assertEqual(reopened.continuity_witness(artifact, 2), witness)
                with self.assertRaises(UnsupportedRecoveryError): adapter.plan(state["session_id"], config)
            finally: reopened.close()


if __name__ == "__main__": unittest.main()
