from __future__ import annotations

import asyncio
import unittest
from unittest.mock import patch
from typing import Any, AsyncGenerator

from google.adk.agents import LlmAgent
from google.adk.events import Event, EventActions
from google.adk.models import BaseLlm, LlmResponse
from google.genai import types
from pydantic import Field

from co2 import (Coherence, Declaration, DeclarationSource, DependencyAssurance, DependencyStrategy,
                 ExecutionKind, PlanAction, PlanPolicy, StaleDependencyError)
from co2.integrations.google_adk import (ADKIntegrationError, AgentNotEligibleError, GoogleADKAdapter,
    ResourceVersionMismatchError, SessionMismatchError, UnsafeAgentError, UnsupportedRecoveryError)
from examples.google_adk_lending import run_workflow


class ControlledModel(BaseLlm):
    model: str = 'mock'
    started: Any = Field(default=None, exclude=True)
    release: Any = Field(default=None, exclude=True)
    fail: bool = False
    seen: Any = Field(default=None, exclude=True)
    async def generate_content_async(self, llm_request: Any, stream: bool = False) -> AsyncGenerator[LlmResponse, None]:
        if self.seen is not None: self.seen.append(str(llm_request.config.system_instruction))
        if self.started: self.started.set()
        if self.release: await self.release.wait()
        if self.fail: raise RuntimeError('synthetic model failure')
        yield LlmResponse(content=types.Content(role='model', parts=[types.Part(text='ok')]), turn_complete=True)


def adk_agent(model=None):
    return LlmAgent(name='test', model=model or ControlledModel(), instruction='Status in ADK session: {status}')

def data(context, invocation): return 'synthetic input'
def encode(event): return event.content.parts[0].text.encode()


class GoogleADKIntegrationTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.adapter = GoogleADKAdapter()
        self.sid = self.adapter.session_id
        self.adapter.register_resource('status', 'v1')
        self.adapter.register_resource('other', 'v1')
        for name in ('a', 'b', 'source', 'consumer', 'llm', 'runtime'):
            self.adapter.register_session_state(name, 's1', {'status': 'active'})

    async def call(self, name='a', *, model=None, versions=None, strategy=DependencyStrategy.INVOCATION_LEVEL,
                   declaration=None, execution=ExecutionKind.PROBABILISTIC_REASONING, policy=PlanPolicy(), artifacts=(), builder=data, state_version='s1'):
        return await self.adapter.run_agent(self.sid, agent=name, adk_agent=adk_agent(model), versions=versions or {'status': 'v1'},
            session_state_version=state_version, input_builder=builder, output_encoder=encode, execution=execution,
            strategy=strategy, declaration=declaration, policy=policy, artifacts=artifacts)

    async def test_lending_selective_recomputation_and_counts(self):
        report = await run_workflow()
        self.assertEqual(report['main_model_calls'], {'eligibility': 2, 'credit': 1, 'recommendation': 2})
        self.assertEqual(report['all_model_calls']['late'], 1)
        self.assertTrue(report['parallel_mock_gate_reached'] and report['unique_adk_sessions'])
        self.assertTrue(report['credit_reused'] and report['eligibility_replaced'] and report['recommendation_replaced'])
        self.assertTrue(report['late_update_while_pending'] and report['late_result_rejected'])
        self.assertEqual(report['default_plan']['eligibility'], 'block')
        self.assertEqual(report['permitted_plan']['approval'], 'revalidate')
        self.assertEqual(report['permitted_plan']['funding'], 'escalate')
        self.assertEqual(report['final_decisions'], {'eligibility': False, 'credit': True, 'recommendation': False})

    async def test_concurrent_independent_execution_and_unique_sessions(self):
        first, second, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        a = asyncio.create_task(self.call('a', model=ControlledModel(started=first, release=release)))
        b = asyncio.create_task(self.call('b', model=ControlledModel(started=second, release=release)))
        await asyncio.wait_for(asyncio.gather(first.wait(), second.wait()), 3)
        release.set()
        x, y = await asyncio.gather(a, b)
        self.assertEqual(x.record.artifact.value, b'ok')
        self.assertNotEqual(x.attempt, y.attempt)
        self.assertNotEqual(x.adk_session_id, y.adk_session_id)
        self.assertNotEqual(x.adk_invocation_id, y.adk_invocation_id)

    async def test_adk_session_state_reaches_model_and_is_a_dependency(self):
        seen = []
        result = await self.call(model=ControlledModel(seen=seen))
        self.assertIn('active', seen[0])
        self.assertIn(self.adapter.session_resource_id('a'), [d.observation.resource for d in result.record.invocation.dependencies])
        self.adapter.register_session_state('a', 's2', {'status': 'inactive'})
        self.assertEqual(self.adapter.plan(self.sid).steps[0].action, PlanAction.BLOCK)

    async def test_same_session_state_version_with_changed_content_rejected(self):
        with self.assertRaises(SessionMismatchError): self.adapter.register_session_state('a', 's1', {'status': 'inactive'})
        self.adapter.register_session_state('a', 's2', {'status': 'inactive'})
        with self.assertRaises(SessionMismatchError): self.adapter.register_session_state('a', 's1', {'status': 'other'})
        self.adapter.register_session_state('a', 's1', {'status': 'active'})
        for bad in ({'user:status': 'x'}, {'status': object()}, {'status': float('nan')}):
            with self.assertRaises(ValueError): self.adapter.register_session_state('a', 's2', bad)
        with self.assertRaises(SessionMismatchError): await self.call(state_version='not-current')
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_concurrent_update_and_aba_reject_late_result(self):
        started, release = asyncio.Event(), asyncio.Event()
        task = asyncio.create_task(self.call(model=ControlledModel(started=started, release=release)))
        await asyncio.wait_for(started.wait(), 3)
        self.adapter.register_resource('status', 'v2')
        self.adapter.register_resource('status', 'v1')
        release.set()
        with self.assertRaises(StaleDependencyError): await task
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_concurrent_session_state_update_rejects_result(self):
        started, release = asyncio.Event(), asyncio.Event()
        task = asyncio.create_task(self.call(model=ControlledModel(started=started, release=release)))
        await asyncio.wait_for(started.wait(), 3)
        self.adapter.register_session_state('a', 's2', {'status': 'inactive'})
        release.set()
        with self.assertRaises(StaleDependencyError): await task
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_unexpected_session_mutation_during_execution_is_rejected(self):
        started, release = asyncio.Event(), asyncio.Event()
        created = []
        service = self.adapter.session_service
        create = service.create_session
        async def capture_session(**kwargs):
            session = await create(**kwargs)
            created.append(session)
            return session
        with patch.object(service, 'create_session', side_effect=capture_session):
            task = asyncio.create_task(self.call(model=ControlledModel(started=started, release=release)))
            await asyncio.wait_for(started.wait(), 3)
            await service.append_event(created[0], Event(invocation_id='external', author='test',
                actions=EventActions(state_delta={'status': 'tampered'})))
            release.set()
            with self.assertRaises(SessionMismatchError): await task
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_failed_output_encoder_does_not_publish(self):
        def fail_encoder(event):
            raise ValueError('synthetic encoding failure')
        with self.assertRaises(ValueError):
            await self.adapter.run_agent(self.sid, agent='a', adk_agent=adk_agent(), versions={'status': 'v1'},
                session_state_version='s1', execution=ExecutionKind.PROBABILISTIC_REASONING,
                input_builder=data, output_encoder=fail_encoder)
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_failed_and_cancelled_execution_do_not_publish(self):
        with self.assertRaises((RuntimeError, ADKIntegrationError)): await self.call(model=ControlledModel(fail=True))
        self.assertEqual(self.adapter.plan(self.sid).steps, ())
        started, release = asyncio.Event(), asyncio.Event()
        task = asyncio.create_task(self.call(model=ControlledModel(started=started, release=release)))
        await asyncio.wait_for(started.wait(), 3)
        task.cancel()
        with self.assertRaises(asyncio.CancelledError): await task
        self.assertEqual(self.adapter.plan(self.sid).steps, ())

    async def test_session_identity_and_unsupported_recovery(self):
        core = Coherence()
        a, b = GoogleADKAdapter(coherence=core), GoogleADKAdapter(coherence=core)
        for adapter in (a, b):
            adapter.register_resource('status', 'v1')
            adapter.register_session_state('a', 's1', {'status': 'active'})
        async def run(adapter):
            return await adapter.run_agent(adapter.session_id, agent='a', adk_agent=adk_agent(), versions={'status': 'v1'},
                session_state_version='s1', execution=ExecutionKind.PROBABILISTIC_REASONING, input_builder=data, output_encoder=encode)
        x, y = await asyncio.gather(run(a), run(b))
        self.assertNotEqual(x.artifact, y.artifact)
        self.assertNotEqual(x.adk_session_id, y.adk_session_id)
        with self.assertRaises(UnsupportedRecoveryError): await b.validate_snapshot(a.session_id, {'a': x.artifact})
        with self.assertRaises(UnsupportedRecoveryError): await a.validate_snapshot(a.session_id, {'a': y.artifact})
        await a.validate_snapshot(a.session_id, {'a': x.artifact})
        with self.assertRaises(UnsupportedRecoveryError): await a.validate_snapshot(a.session_id, {})

    async def test_inconsistent_adk_session_state_is_rejected(self):
        result = await self.call()
        service = self.adapter.session_service
        session = await service.get_session(app_name=result.adk_app_name, user_id=result.adk_user_id, session_id=result.adk_session_id)
        await service.append_event(session, Event(invocation_id='external', author='test', actions=EventActions(state_delta={'status': 'tampered'})))
        with self.assertRaises(SessionMismatchError): await self.adapter.validate_snapshot(self.sid, {'a': result.artifact})

    async def test_deleted_adk_session_cannot_be_recovered(self):
        result = await self.call()
        await self.adapter.session_service.delete_session(app_name=result.adk_app_name, user_id=result.adk_user_id, session_id=result.adk_session_id)
        with self.assertRaises(SessionMismatchError): await self.adapter.validate_snapshot(self.sid, {'a': result.artifact})

    async def test_conservative_fallbacks_keep_full_context(self):
        versions = {'status': 'v1', 'other': 'v1'}
        decl = Declaration(DeclarationSource.LLM, (self.adapter.resource_ref('other'),))
        llm = await self.call('llm', versions=versions, strategy=DependencyStrategy.EXPLICIT_STRUCTURED, declaration=decl)
        runtime = await self.call('runtime', versions=versions, strategy=DependencyStrategy.RUNTIME_ENFORCED)
        self.assertEqual(llm.record.provenance.assurance, DependencyAssurance.LLM_FALLBACK)
        self.assertEqual(runtime.record.provenance.assurance, DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
        self.assertEqual(len(llm.record.provenance.effective), 3)
        self.assertEqual(len(runtime.record.provenance.effective), 3)
        self.adapter.register_resource('status', 'v2')
        self.assertTrue(all(s.action is PlanAction.BLOCK for s in self.adapter.plan(self.sid).steps))

    async def test_declaration_omitting_session_snapshot_falls_back(self):
        declaration = Declaration(DeclarationSource.DEVELOPER, (self.adapter.resource_ref('other'),))
        result = await self.call(versions={'status': 'v1', 'other': 'v1'}, strategy=DependencyStrategy.EXPLICIT_STRUCTURED, declaration=declaration)
        self.assertEqual(result.record.provenance.assurance, DependencyAssurance.OBSERVED_OMISSION_FALLBACK)
        self.assertEqual(len(result.record.provenance.effective), 3)

    async def test_narrowed_full_snapshot_change_still_rejects(self):
        started, release = asyncio.Event(), asyncio.Event()
        declaration = Declaration(DeclarationSource.DEVELOPER, (self.adapter.resource_ref('other'), self.adapter.session_ref('a')))
        task = asyncio.create_task(self.call(model=ControlledModel(started=started, release=release), versions={'status': 'v1', 'other': 'v1'},
            strategy=DependencyStrategy.EXPLICIT_STRUCTURED, declaration=declaration))
        await asyncio.wait_for(started.wait(), 3)
        self.adapter.register_resource('status', 'v2')
        release.set()
        with self.assertRaises(StaleDependencyError): await task

    async def test_explicit_probabilistic_policy(self):
        first = await self.call()
        self.adapter.register_resource('status', 'v2')
        self.assertEqual(self.adapter.plan(self.sid).steps[0].action, PlanAction.BLOCK)
        with self.assertRaises(AgentNotEligibleError): await self.call(versions={'status': 'v2'})
        second = await self.call(versions={'status': 'v2'}, policy=PlanPolicy(True))
        self.assertNotEqual(first.attempt, second.attempt)
        self.assertNotEqual(first.adk_session_id, second.adk_session_id)

    async def test_direct_and_transitive_invalidation(self):
        first = await self.call('source')
        second = await self.call('consumer', versions={'other': 'v1'}, artifacts=(('source', first.artifact),))
        self.adapter.register_resource('status', 'v2')
        steps = {s.computation: s for s in self.adapter.plan(self.sid, policy=PlanPolicy(True)).steps}
        self.assertEqual(steps[self.adapter.computation_id('source')].action, PlanAction.RECOMPUTE)
        self.assertEqual(steps[self.adapter.computation_id('consumer')].action, PlanAction.RECOMPUTE)
        self.assertTrue(steps[self.adapter.computation_id('consumer')].causes)

    async def test_mismatched_versions_and_unsafe_agents(self):
        with self.assertRaises(ResourceVersionMismatchError): await self.call(versions={'status': 'v0'})
        for kind in (ExecutionKind.UNKNOWN, ExecutionKind.HUMAN_DECISION, ExecutionKind.IRREVERSIBLE_OPERATION, ExecutionKind.SIDE_EFFECTING_OPERATION):
            with self.assertRaises(UnsafeAgentError): await self.call(execution=kind)
        unsafe = LlmAgent(name='unsafe', model=ControlledModel(), instruction='x', tools=[lambda: 'effect'])
        with self.assertRaises(UnsafeAgentError):
            await self.adapter.run_agent(self.sid, agent='a', adk_agent=unsafe, versions={'status': 'v1'}, session_state_version='s1',
                execution=ExecutionKind.PROBABILISTIC_REASONING, input_builder=data, output_encoder=encode)



@unittest.skipUnless(__import__('os').environ.get('CO2_LIVE_GOOGLE_ADK_TEST') == '1', 'explicit Google live opt-in required')
class GoogleADKLiveSmoke(unittest.IsolatedAsyncioTestCase):
    async def test_bounded_live_workflow(self):
        report = await run_workflow(live=True)
        self.assertEqual(report['main_model_calls'], {'eligibility': 2, 'credit': 1, 'recommendation': 2})
        self.assertTrue(report['credit_reused'])
        if report['late_update_while_pending']:
            self.assertTrue(report['late_result_rejected'])



class EquivalenceCompatibilityTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.core = Coherence.with_dependency_equivalence()
        self.addCleanup(self.core.close)
        self.adapter = GoogleADKAdapter(coherence=self.core)
        self.adapter.register_resource("status", "1")
        self.adapter.register_session_state("source", "state-1", {"status": "active"})

    async def source(self, version="1", *, policy=PlanPolicy(), started=None, release=None, fail=False):
        return await self.adapter.run_agent(self.adapter.session_id, agent="source",
            adk_agent=adk_agent(ControlledModel(started=started, release=release, fail=fail)), versions={"status": version},
            session_state_version="state-1", execution=ExecutionKind.PROBABILISTIC_REASONING,
            strategy=DependencyStrategy.RUNTIME_ENFORCED, input_builder=data, output_encoder=encode, policy=policy)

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
            self.adapter = GoogleADKAdapter(coherence=self.core)
            self.adapter.register_resource("status", "1")
            self.adapter.register_session_state("source", "state-1", {"status": "active"})
            try:
                first = await self.source()
                sid = self.adapter.session_id
                versions = {dep.observation.resource: dep.observation.version for dep in first.record.invocation.dependencies
                            if isinstance(dep, c.ResourceDependency)}
            finally: self.core.close()
            self.core = c.Coherence.open_durable_with_dependency_equivalence(path)
            try:
                self.adapter = GoogleADKAdapter(coherence=self.core)
                with self.assertRaises(c.RecoveryRequiredError): self.adapter.plan(self.adapter.session_id)
                for resource in self.core.authority_status().pending_sources:
                    self.core.reconcile_source(resource, versions[resource])
                self.core.acknowledge_durable_equivalence_recovery()
                self.assertEqual(self.core.record(first.artifact), first.record)
                with self.assertRaises(SessionMismatchError): self.adapter.plan(sid)
                # The new adapter has no ownership of the prior framework session.
                self.assertEqual(self.adapter.plan(self.adapter.session_id).steps, ())
            finally: self.core.close()

if __name__ == '__main__': unittest.main()
