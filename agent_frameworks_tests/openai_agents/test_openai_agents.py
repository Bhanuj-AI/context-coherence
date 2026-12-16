from __future__ import annotations

import asyncio
import json
import unittest
from collections import Counter

from agents import Agent, Model, ModelResponse, Usage, function_tool
from openai.types.responses import ResponseOutputMessage, ResponseOutputText

from co2 import (Coherence, Declaration, DeclarationSource, DependencyAssurance,
                 DependencyStrategy, ExecutionKind, PlanAction, PlanPolicy,
                 StaleDependencyError)
from co2.integrations.openai_agents import (AgentNotEligibleError, OpenAIAgentsAdapter,
    ResourceVersionMismatchError, SessionMismatchError, UnsafeAgentError)
from examples.openai_agents_lending import run_workflow


def output(value: str = "ok") -> ModelResponse:
    return ModelResponse(output=[ResponseOutputMessage(id="id", type="message", role="assistant", status="completed",
        content=[ResponseOutputText(type="output_text", text=value, annotations=[])])], usage=Usage(requests=1), response_id="mock")


class ControlledModel(Model):
    def __init__(self, *, started=None, release=None, fail=False, counts=None):
        self.started, self.release, self.fail, self.counts = started, release, fail, counts
    async def get_response(self, *args, **kwargs):
        if self.counts is not None: self.counts["calls"] += 1
        if self.started: self.started.set()
        if self.release: await self.release.wait()
        if self.fail: raise RuntimeError("synthetic failure")
        return output()
    def stream_response(self, *args, **kwargs): raise NotImplementedError


def agent(model=None): return Agent(name="test", instructions="synthetic", model=model or ControlledModel())
def data(context, invocation): return "synthetic input"
def encode(result): return result.encode()


class AgentIntegrationTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.adapter = OpenAIAgentsAdapter()
        self.sid = self.adapter.session_id
        self.adapter.register_resource("status", "v1")
        self.adapter.register_resource("other", "v1")

    async def call(self, name="a", *, model=None, versions=None, strategy=DependencyStrategy.INVOCATION_LEVEL,
                   declaration=None, execution=ExecutionKind.PROBABILISTIC_REASONING, policy=PlanPolicy(), artifacts=(), builder=data):
        return await self.adapter.run_agent(self.sid, agent=name, sdk_agent=agent(model), versions=versions or {"status": "v1"},
            input_builder=builder, output_encoder=encode, execution=execution, strategy=strategy,
            declaration=declaration, policy=policy, artifacts=artifacts)

    async def test_lending_selective_and_actual_counts(self):
        report = await run_workflow()
        self.assertEqual(report["main_model_calls"], {"eligibility": 2, "credit": 1, "recommendation": 2})
        self.assertEqual(report["all_model_calls"]["late"], 1)
        self.assertTrue(report["parallel_mock_gate_reached"])
        self.assertTrue(report["credit_reused"] and report["eligibility_replaced"] and report["recommendation_replaced"])
        self.assertTrue(report["late_update_while_pending"] and report["late_result_rejected"])
        self.assertEqual(report["default_plan"]["eligibility"], "block")
        self.assertEqual(report["permitted_plan"]["approval"], "revalidate")
        self.assertEqual(report["permitted_plan"]["funding"], "escalate")
        self.assertEqual(report["final_decisions"], {"eligibility": False, "credit": True, "recommendation": False})

    async def test_concurrent_independent_agent_execution(self):
        started_a, started_b, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        one = asyncio.create_task(self.call("a", model=ControlledModel(started=started_a, release=release)))
        two = asyncio.create_task(self.call("b", model=ControlledModel(started=started_b, release=release)))
        await asyncio.wait_for(asyncio.gather(started_a.wait(), started_b.wait()), 2)
        release.set()
        a, b = await asyncio.gather(one, two)
        self.assertNotEqual(a.attempt, b.attempt)
        self.assertNotEqual(a.artifact, b.artifact)
        self.assertEqual(a.record.artifact.value, b"ok")

    async def test_stale_result_during_await_is_rejected(self):
        started, release = asyncio.Event(), asyncio.Event()
        task = asyncio.create_task(self.call(model=ControlledModel(started=started, release=release)))
        await asyncio.wait_for(started.wait(), 2)
        self.adapter.register_resource("status", "v2")
        release.set()
        with self.assertRaises(StaleDependencyError): await task
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_upstream_becomes_stale_while_consumer_is_running(self):
        source = await self.call("source")
        started, release = asyncio.Event(), asyncio.Event()
        def read_upstream(context, invocation):
            context.artifact(source.artifact)
            return "synthetic"
        task = asyncio.create_task(self.call("consumer", model=ControlledModel(started=started, release=release),
            versions={"other": "v1"}, artifacts=(("source", source.artifact),), builder=read_upstream))
        await asyncio.wait_for(started.wait(), 2)
        self.adapter.register_resource("status", "v2")
        release.set()
        with self.assertRaises(StaleDependencyError): await task
        self.assertEqual(len(self.adapter.plan(self.sid).steps), 1)

    async def test_failed_encoder_does_not_publish(self):
        def fail_encoder(value):
            raise ValueError("synthetic encoding failure")
        with self.assertRaises(ValueError):
            await self.adapter.run_agent(self.sid, agent="a", sdk_agent=agent(), versions={"status": "v1"},
                execution=ExecutionKind.PROBABILISTIC_REASONING, input_builder=data, output_encoder=fail_encoder)
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_failed_and_cancelled_runs_publish_no_artifact(self):
        with self.assertRaises(RuntimeError): await self.call(model=ControlledModel(fail=True))
        self.assertEqual(self.adapter.plan(self.sid).steps, ())
        started, release = asyncio.Event(), asyncio.Event()
        task = asyncio.create_task(self.call(model=ControlledModel(started=started, release=release)))
        await asyncio.wait_for(started.wait(), 2)
        task.cancel()
        with self.assertRaises(asyncio.CancelledError): await task
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_version_mismatch_rejected_before_execution(self):
        counts = Counter()
        with self.assertRaises(ResourceVersionMismatchError):
            await self.call(model=ControlledModel(counts=counts), versions={"status": "incorrect"})
        self.assertEqual(counts["calls"], 0)
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_session_isolation_on_shared_authority(self):
        core = Coherence()
        a, b = OpenAIAgentsAdapter(coherence=core), OpenAIAgentsAdapter(coherence=core)
        for adapter in (a, b): adapter.register_resource("status", "v1")
        async def run(adapter):
            return await adapter.run_agent(adapter.session_id, agent="same", sdk_agent=agent(),
                versions={"status": "v1"}, execution=ExecutionKind.PROBABILISTIC_REASONING,
                input_builder=data, output_encoder=encode)
        first, second = await asyncio.gather(run(a), run(b))
        self.assertNotEqual(first.attempt, second.attempt)
        self.assertNotEqual(first.artifact, second.artifact)
        with self.assertRaises(SessionMismatchError): a.plan(b.session_id)
        with self.assertRaises(SessionMismatchError): b.reuse(b.session_id, agent="same", artifact=first.artifact)
        self.assertEqual(len(a.plan(a.session_id).steps), 1)
        self.assertEqual(len(b.plan(b.session_id).steps), 1)

    async def test_conservative_fallbacks_keep_full_context(self):
        versions = {"status": "v1", "other": "v1"}
        decl = Declaration(DeclarationSource.LLM, (self.adapter.resource_ref("other"),))
        llm = await self.call("llm", versions=versions, strategy=DependencyStrategy.EXPLICIT_STRUCTURED, declaration=decl)
        runtime = await self.call("runtime", versions=versions, strategy=DependencyStrategy.RUNTIME_ENFORCED)
        self.assertEqual(llm.record.provenance.assurance, DependencyAssurance.LLM_FALLBACK)
        self.assertEqual(runtime.record.provenance.assurance, DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
        self.assertEqual(len(llm.record.provenance.effective), 2)
        self.assertEqual(len(runtime.record.provenance.effective), 2)
        self.adapter.register_resource("status", "v2")
        self.assertTrue(all(s.action is PlanAction.BLOCK for s in self.adapter.plan(self.sid).steps))

    async def test_unselected_accessible_resource_change_rejects_narrowed_result(self):
        started, release = asyncio.Event(), asyncio.Event()
        declaration = Declaration(DeclarationSource.DEVELOPER, (self.adapter.resource_ref("other"),))
        task = asyncio.create_task(self.call(model=ControlledModel(started=started, release=release),
            versions={"status": "v1", "other": "v1"}, strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
            declaration=declaration))
        await asyncio.wait_for(started.wait(), 2)
        self.adapter.register_resource("status", "v2")
        release.set()
        with self.assertRaises(StaleDependencyError): await task
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_observed_declaration_omission_falls_back(self):
        declaration = Declaration(DeclarationSource.DEVELOPER, (self.adapter.resource_ref("other"),))
        def read_status(context, invocation):
            context.resource(self.adapter.resource_id("status"))
            return "synthetic"
        result = await self.call(versions={"status": "v1", "other": "v1"},
            strategy=DependencyStrategy.EXPLICIT_STRUCTURED, declaration=declaration, builder=read_status)
        self.assertEqual(result.record.provenance.assurance, DependencyAssurance.OBSERVED_OMISSION_FALLBACK)
        self.assertEqual(len(result.record.provenance.effective), 2)

    async def test_probabilistic_recompute_requires_explicit_policy(self):
        first = await self.call()
        self.adapter.register_resource("status", "v2")
        self.assertEqual(self.adapter.plan(self.sid).steps[0].action, PlanAction.BLOCK)
        with self.assertRaises(AgentNotEligibleError): await self.call(versions={"status": "v2"})
        second = await self.call(versions={"status": "v2"}, policy=PlanPolicy(True))
        self.assertNotEqual(first.attempt, second.attempt)
        self.assertNotEqual(first.artifact, second.artifact)

    async def test_upstream_dependencies_invalidate_transitively(self):
        upstream = await self.call("source")
        downstream = await self.call("consumer", versions={"other": "v1"}, artifacts=(("source", upstream.artifact),))
        self.adapter.register_resource("status", "v2")
        plan = {s.computation: s for s in self.adapter.plan(self.sid, policy=PlanPolicy(True)).steps}
        self.assertEqual(plan[self.adapter.computation_id("source")].action, PlanAction.RECOMPUTE)
        child = plan[self.adapter.computation_id("consumer")]
        self.assertEqual(child.action, PlanAction.RECOMPUTE)
        self.assertTrue(child.causes)
        self.assertEqual(downstream.record.invocation.dependencies[-1].id, upstream.artifact)

    async def test_effects_and_tools_cannot_be_automatically_replayed(self):
        for kind in (ExecutionKind.UNKNOWN, ExecutionKind.SIDE_EFFECTING_OPERATION,
                     ExecutionKind.IRREVERSIBLE_OPERATION, ExecutionKind.HUMAN_DECISION):
            with self.assertRaises(UnsafeAgentError): await self.call(execution=kind)
        self.adapter.record_historical(self.sid, agent="funding", versions={"status": "v1"},
            execution=ExecutionKind.IRREVERSIBLE_OPERATION, value=b"past")
        self.adapter.register_resource("status", "v2")
        self.assertEqual(self.adapter.plan(self.sid).steps[0].action, PlanAction.ESCALATE)
        with self.assertRaises(UnsafeAgentError):
            self.adapter.record_historical(self.sid, agent="funding", versions={"status": "v2"},
                execution=ExecutionKind.IRREVERSIBLE_OPERATION, value=b"again")
        @function_tool
        def pretend_effect() -> str:
            """Synthetic effect tool."""
            return "should not run"
        with self.assertRaises(UnsafeAgentError):
            await self.adapter.run_agent(self.sid, agent="tools", sdk_agent=Agent(name="tools", tools=[pretend_effect], model=ControlledModel()),
                versions={"status": "v2"}, execution=ExecutionKind.PROBABILISTIC_REASONING, input_builder=data, output_encoder=encode)



class EquivalenceCompatibilityTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.core = Coherence.with_dependency_equivalence()
        self.addCleanup(self.core.close)
        self.adapter = OpenAIAgentsAdapter(coherence=self.core)
        self.adapter.register_resource("status", "1")

    async def source(self, version="1", *, policy=PlanPolicy(), started=None, release=None, fail=False):
        return await self.adapter.run_agent(self.adapter.session_id, agent="source",
            sdk_agent=agent(ControlledModel(started=started, release=release, fail=fail)), versions={"status": version},
            execution=ExecutionKind.PROBABILISTIC_REASONING, strategy=DependencyStrategy.RUNTIME_ENFORCED,
            input_builder=data, output_encoder=encode, policy=policy)

    async def test_probabilistic_source_deterministic_consumer_and_strict_peer(self):
        import co2 as c
        core = self.core
        first = await self.source()
        self.assertIs(first.record.provenance.assurance, c.DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
        core.register_mandatory_resource("application/consumer-code", "1")
        contract = c.TrustedOutputContract(artifact_inputs=((first.artifact, c.DependencySemantics.EXACT_BYTES),),
            mandatory_controls=("application/consumer-code",))
        core.begin_contracted("consume", "application/consumer", resources=["application/consumer-code"],
            artifacts=[first.artifact], execution=c.ExecutionKind.DETERMINISTIC, contracts=[contract])
        original = core.complete("consume", "consumer-result", b"validated:" + first.record.artifact.value)
        core.begin("strict", "application/strict", artifacts=[first.artifact], execution=c.ExecutionKind.DETERMINISTIC)
        core.complete("strict", "strict-result", b"strict")
        with self.assertRaises(c.InvalidContractError):
            core.begin_contracted("invalid", "application/probabilistic", resources=["application/consumer-code"],
                artifacts=[first.artifact], execution=c.ExecutionKind.PROBABILISTIC_REASONING, contracts=[contract])
        self.adapter.register_resource("status", "2")
        with self.assertRaises(AgentNotEligibleError): await self.source("2")
        with self.assertRaises(c.ReuseIneligibleError): core.reconcile_reuse("consumer-result")
        replacement = await self.source("2", policy=c.PlanPolicy(allow_probabilistic_recomputation=True))
        self.assertNotEqual(first.artifact, replacement.artifact)
        self.assertEqual(first.record.artifact.value, replacement.record.artifact.value)
        # Preview is optional. Neither planning nor the adapter reconciles.
        self.assertEqual(core.equivalence_statistics().retained_witnesses, 0)
        core.reconcile_reuse("consumer-result")
        now = core.current_validity("consumer-result")
        self.assertEqual(core.record("consumer-result"), original)
        self.assertEqual(now.coordinates.continuity_epoch, 2)
        self.assertFalse(now.original_snapshot_current)
        self.assertEqual(core.continuity_witness("consumer-result", 2).artifact_bindings[0].artifact, replacement.artifact)
        actions = {step.computation: step.action for step in core.plan().steps}
        self.assertIs(actions["application/consumer"], c.PlanAction.REUSE)
        self.assertIs(actions["application/strict"], c.PlanAction.RECOMPUTE)
        self.adapter.reuse(self.adapter.session_id, agent="source", artifact=replacement.artifact)

    async def test_equivalence_authority_still_rejects_late_model_result(self):
        import co2 as c
        started, release = asyncio.Event(), asyncio.Event()
        task = asyncio.create_task(self.source(started=started, release=release))
        try:
            await asyncio.wait_for(started.wait(), 5)
            self.adapter.register_resource("status", "2")
        finally: release.set()
        with self.assertRaises(c.StaleDependencyError): await task
        self.assertEqual(self.core.lifecycle_statistics().current_artifacts, 0)
        self.assertEqual(self.core.lifecycle_statistics().active_attempts, 0)

    async def test_equivalence_authority_failed_and_cancelled_model_attempts(self):
        with self.assertRaises(RuntimeError): await self.source(fail=True)
        started, release = asyncio.Event(), asyncio.Event()
        task = asyncio.create_task(self.source(started=started, release=release))
        try:
            await asyncio.wait_for(started.wait(), 5)
        finally: task.cancel()
        with self.assertRaises(asyncio.CancelledError): await task
        self.assertEqual(self.core.lifecycle_statistics().current_artifacts, 0)
        self.assertEqual(self.core.lifecycle_statistics().active_attempts, 0)

    @unittest.skipUnless(__import__("co2").persistence_available(), "optional persistence native build")
    async def test_live_durable_injection_and_explicit_recovery_boundary(self):
        import co2 as c
        from pathlib import Path
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "framework.db"
            self.core = c.Coherence.create_durable_with_dependency_equivalence(path)
            self.adapter = OpenAIAgentsAdapter(coherence=self.core)
            self.adapter.register_resource("status", "1")
            try:
                first = await self.source()
                sid = self.adapter.session_id
                versions = {dep.observation.resource: dep.observation.version for dep in first.record.invocation.dependencies
                            if isinstance(dep, c.ResourceDependency)}
            finally: self.core.close()
            self.core = c.Coherence.open_durable_with_dependency_equivalence(path)
            try:
                self.adapter = OpenAIAgentsAdapter(coherence=self.core)
                with self.assertRaises(c.RecoveryRequiredError): self.adapter.plan(self.adapter.session_id)
                for resource in self.core.authority_status().pending_sources:
                    self.core.reconcile_source(resource, versions[resource])
                self.core.acknowledge_durable_equivalence_recovery()
                self.assertEqual(self.core.record(first.artifact), first.record)
                with self.assertRaises(SessionMismatchError): self.adapter.plan(sid)
                # The new adapter has no ownership of the prior framework session.
                self.assertEqual(self.adapter.plan(self.adapter.session_id).steps, ())
            finally: self.core.close()

if __name__ == "__main__": unittest.main()
