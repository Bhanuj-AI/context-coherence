from __future__ import annotations
import asyncio
from dataclasses import replace
import unittest
from unittest.mock import patch
from claude_agent_sdk import ClaudeAgentOptions,ResultMessage,SystemMessage,AssistantMessage,ToolUseBlock
from co2 import Coherence,Declaration,DeclarationSource,DependencyAssurance,DependencyStrategy,ExecutionKind,PlanAction,PlanPolicy,StaleDependencyError
from co2.integrations.claude_agents import ClaudeAgentsAdapter,ClaudeExecution,ClaudeIntegrationError,UnsafeAgentError,AgentNotEligibleError,SessionMismatchError,ResourceVersionMismatchError
from co2.integrations import _claude_worker as worker
from examples.claude_agents_lending import run_workflow,DemoAdapter,encode as encode_decision

class FakeAdapter(ClaudeAgentsAdapter):
    def __init__(self,**kwargs):
        super().__init__(**kwargs);self.started=asyncio.Event();self.release=None;self.failure=False;self.malformed=None;self.calls=0;self.ids=[]
    async def _execute(self,config,prompt,claude_session_id):
        self.calls+=1;self.ids.append(claude_session_id);self.started.set()
        if self.release:await self.release.wait()
        if self.failure:raise RuntimeError('synthetic failure')
        if self.malformed is not None:return self.malformed
        return {'session_id':claude_session_id,'result':'ok','num_turns':1,'total_cost_usd':0}

CONFIG=ClaudeExecution(instructions='synthetic')
def data(ctx,inv):return 'synthetic'
def encode(text):return text.encode()

class AdapterTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.a=FakeAdapter();self.sid=self.a.session_id
        self.a.register_resource('status','v1');self.a.register_resource('other','v1')
    async def call(self,name='a',**kwargs):
        args=dict(agent=name,config=CONFIG,versions={'status':'v1'},input_builder=data,output_encoder=encode,execution=ExecutionKind.PROBABILISTIC_REASONING)
        args.update(kwargs);return await self.a.run_agent(self.sid,**args)
    async def test_lending_counts_selective_routing(self):
        r=await run_workflow()
        self.assertEqual(r['main_execution_counts'],{'eligibility':2,'credit':1,'recommendation':2})
        self.assertEqual(r['all_execution_counts']['late'],1)
        self.assertTrue(r['parallel_mock_gate_reached'] and r['unique_claude_sessions'])
        self.assertTrue(r['credit_reused'] and r['eligibility_replaced'] and r['recommendation_replaced'])
        self.assertTrue(r['late_result_rejected'])
        self.assertEqual(r['permitted_plan']['approval'],'revalidate');self.assertEqual(r['permitted_plan']['funding'],'escalate')
    async def test_lending_failure_cancels_and_awaits_independent_sibling(self):
        started,cancelled=asyncio.Event(),asyncio.Event()
        async def fail_one(adapter,config,prompt,claude_session_id):
            import json
            if json.loads(prompt)['task']=='eligibility':
                started.set()
                try:await asyncio.Event().wait()
                finally:cancelled.set()
            await started.wait()
            raise RuntimeError('synthetic execution failure')
        with patch.object(DemoAdapter,'_execute',fail_one):
            with self.assertRaises(RuntimeError):await run_workflow()
        self.assertTrue(cancelled.is_set())
    async def test_concurrent_independent_executions(self):
        self.a.release=asyncio.Event()
        one=asyncio.create_task(self.call('a'));two=asyncio.create_task(self.call('b'))
        for _ in range(20):
            if self.a.calls==2:break
            await asyncio.sleep(0)
        self.assertEqual(self.a.calls,2);self.a.release.set();a,b=await asyncio.gather(one,two)
        self.assertNotEqual(a.attempt,b.attempt);self.assertNotEqual(a.claude_session_id,b.claude_session_id)
        self.assertEqual(a.record.artifact.value,b'ok')
    async def test_late_and_aba_rejection(self):
        self.a.release=asyncio.Event();task=asyncio.create_task(self.call());await self.a.started.wait()
        self.a.register_resource('status','v2');self.a.register_resource('status','v1');self.a.release.set()
        with self.assertRaises(StaleDependencyError):await task
        self.assertEqual(self.a.plan(self.sid).steps,())
    async def test_failed_cancelled_and_timeout_no_publication(self):
        self.a.failure=True
        with self.assertRaises(RuntimeError):await self.call()
        self.a.failure=False;self.a.release=asyncio.Event();self.a.started.clear()
        task=asyncio.create_task(self.call());await self.a.started.wait();task.cancel()
        with self.assertRaises(asyncio.CancelledError):await task
        with self.assertRaises(TimeoutError):await self.call(config=replace(CONFIG,timeout_seconds=.01))
        self.assertEqual(self.a.plan(self.sid).steps,())
    async def test_malformed_terminal_no_publication(self):
        for bad in ({},{'session_id':'wrong','result':'ok','num_turns':1,'total_cost_usd':0}, {'session_id':'x'}, {'error':'failure'}):
            self.a.malformed=bad
            with self.assertRaises(ClaudeIntegrationError):await self.call()
        self.assertEqual(self.a.plan(self.sid).steps,())
    async def test_session_separation_shared_core(self):
        core=Coherence();a,b=FakeAdapter(coherence=core),FakeAdapter(coherence=core)
        async def run(x):return await x.run_agent(x.session_id,agent='same',config=CONFIG,versions={},execution=ExecutionKind.PROBABILISTIC_REASONING,input_builder=data,output_encoder=encode)
        x,y=await asyncio.gather(run(a),run(b));self.assertNotEqual(x.attempt,y.attempt)
        with self.assertRaises(SessionMismatchError):a.plan(b.session_id)
        with self.assertRaises(SessionMismatchError):b.reuse(b.session_id,agent='same',artifact=x.artifact)
    async def test_conservative_fallbacks_and_config_observation(self):
        versions={'status':'v1','other':'v1'}
        llm=Declaration(DeclarationSource.LLM,(self.a.resource_ref('other'),))
        x=await self.call('llm',versions=versions,strategy=DependencyStrategy.EXPLICIT_STRUCTURED,declaration=llm)
        y=await self.call('runtime',versions=versions,strategy=DependencyStrategy.RUNTIME_ENFORCED)
        self.assertEqual(x.record.provenance.assurance,DependencyAssurance.LLM_FALLBACK)
        self.assertEqual(y.record.provenance.assurance,DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
        self.assertEqual(len(x.record.provenance.effective),3)
        z=await self.call('declared',strategy=DependencyStrategy.EXPLICIT_STRUCTURED,declaration=Declaration(DeclarationSource.DEVELOPER,(self.a.resource_ref('status'),)))
        self.assertEqual(z.record.provenance.assurance,DependencyAssurance.OBSERVED_OMISSION_FALLBACK)
    async def test_policy_and_configuration_invalidation(self):
        x=await self.call()
        changed=replace(CONFIG,instructions='changed prompt')
        with self.assertRaises(AgentNotEligibleError):await self.call(config=changed)
        self.assertEqual(self.a.plan(self.sid).steps[0].action,PlanAction.BLOCK)
        y=await self.call(config=changed,policy=PlanPolicy(True));self.assertNotEqual(x.artifact,y.artifact)
    async def test_upstream_transitive_invalidation(self):
        x=await self.call('source');await self.call('consumer',versions={'other':'v1'},artifacts=(('source',x.artifact),))
        self.a.register_resource('status','v2')
        plan=self.a.plan(self.sid,policy=PlanPolicy(True))
        self.assertTrue(all(s.action==PlanAction.RECOMPUTE for s in plan.steps));self.assertTrue(plan.steps[-1].causes)
    async def test_reject_unsupported_configuration_and_effects(self):
        with self.assertRaises(UnsafeAgentError):await self.call(config=ClaudeAgentOptions(allowed_tools=[]))
        with self.assertRaises(TypeError):ClaudeExecution(instructions='x',tools=['Bash'])
        for kind in (ExecutionKind.UNKNOWN,ExecutionKind.HUMAN_DECISION,ExecutionKind.SIDE_EFFECTING_OPERATION,ExecutionKind.IRREVERSIBLE_OPERATION):
            with self.assertRaises(UnsafeAgentError):await self.call(execution=kind)
        self.a.record_historical(self.sid,agent='fund',versions={'status':'v1'},execution=ExecutionKind.IRREVERSIBLE_OPERATION,value=b'past')
        self.a.register_resource('status','v2');self.assertEqual(self.a.plan(self.sid).steps[0].action,PlanAction.ESCALATE)
        with self.assertRaises(UnsafeAgentError):self.a.record_historical(self.sid,agent='fund',versions={},execution=ExecutionKind.IRREVERSIBLE_OPERATION,value=b'replay')
    async def test_version_mismatch_and_encoder_failure(self):
        with self.assertRaises(ResourceVersionMismatchError):await self.call(versions={'status':'bad'})
        def fail(text):raise ValueError('bad')
        with self.assertRaises(ValueError):await self.call(output_encoder=fail)
        self.assertEqual(self.a.plan(self.sid).steps,())

class LendingOutputTests(unittest.TestCase):
    def test_plain_and_single_fenced_json_are_validated(self):
        raw='{"decision": true, "rationale": "synthetic rule"}'
        self.assertEqual(encode_decision(raw),encode_decision('```json\n'+raw+'\n```'))
    def test_malformed_or_ambiguous_output_is_rejected(self):
        for text in ('prose {"decision": true, "rationale": "x"}',
                     '```json\n{"decision": true, "rationale": "x"}\n``` trailing prose',
                     '{"decision": true, "decision": false, "rationale": "x"}',
                     '{"decision": "true", "rationale": "x"}',
                     '{"decision": true, "rationale": "x", "extra": 1}',
                     '{"decision": true}', '[]'):
            with self.subTest(text=text):
                with self.assertRaises(ValueError):encode_decision(text)

class WorkerValidationTests(unittest.IsolatedAsyncioTestCase):
    def init(self):return {'session_id':'sid','tools':[],'mcp_servers':[],'skills':[],'slash_commands':[],
        'cwd':str(__import__('pathlib').Path.cwd()),'additional_directories':[],'permissionMode':'dontAsk','claude_code_version':worker.CLI_VERSION,
        'agents':list(worker.BUILTIN_AGENTS),'plugins':[{'name':n,'path':'builtin'} for n in worker.BUILTIN_PLUGINS]}
    async def execute(self,messages):
        async def query(**kwargs):
            for message in messages:yield message
        with patch.object(worker,'query',query), patch.object(worker,'options_for',return_value=ClaudeAgentOptions()):
            return await worker.execute({'prompt':'synthetic','model':'model','instructions':'x','max_budget_usd':.05,'claude_session_id':'sid'})
    def terminal(self,**kwargs):
        values=dict(subtype='success',duration_ms=1,duration_api_ms=1,is_error=False,num_turns=1,session_id='sid',total_cost_usd=.001,result='ok',stop_reason='end_turn')
        values.update(kwargs);return ResultMessage(**values)
    async def test_missing_error_duplicate_malformed_terminal(self):
        init=SystemMessage('init',self.init())
        for messages in ([init],[self.terminal()], [init,self.terminal(is_error=True)], [init,self.terminal(subtype='error_max_turns')],
                         [init,self.terminal(result='')],[init,self.terminal(total_cost_usd=.5)],[init,self.terminal(session_id='foreign')],
                         [init,self.terminal(),self.terminal()]):
            with self.subTest(messages=len(messages)):
                with self.assertRaises(ValueError):await self.execute(messages)
    async def test_tool_activity_and_unexpected_init_rejected(self):
        bad=self.init();bad['tools']=['Bash']
        with self.assertRaises(ValueError):await self.execute([SystemMessage('init',bad),self.terminal()])
        msg=AssistantMessage([ToolUseBlock(id='t',name='Bash',input={'command':'true'})],model='model')
        with self.assertRaises(ValueError):await self.execute([SystemMessage('init',self.init()),msg,self.terminal()])
    async def test_optional_additional_directories_field(self):
        init=self.init();init.pop('additional_directories')
        result=await self.execute([SystemMessage('init',init),self.terminal()])
        self.assertEqual(result['result'],'ok')
        for value in (['/unexpected'], None, 'unexpected'):
            invalid=self.init();invalid['additional_directories']=value
            with self.assertRaises(ValueError):
                await self.execute([SystemMessage('init',invalid),self.terminal()])
    async def test_valid_terminal(self):
        result=await self.execute([SystemMessage('init',self.init()),self.terminal()]);self.assertEqual(result['result'],'ok')


class EquivalenceCompatibilityTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.core = Coherence.with_dependency_equivalence()
        self.addCleanup(self.core.close)
        self.adapter = FakeAdapter(coherence=self.core)
        self.adapter.register_resource("status", "1")

    async def source(self, version="1", *, policy=PlanPolicy(), started=None, release=None, fail=False):
        self.adapter.started = started if started is not None else asyncio.Event()
        self.adapter.release, self.adapter.failure = release, fail
        return await self.adapter.run_agent(self.adapter.session_id, agent="source", config=CONFIG,
            versions={"status": version}, execution=ExecutionKind.PROBABILISTIC_REASONING,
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
            self.adapter = FakeAdapter(coherence=self.core)
            self.adapter.register_resource("status", "1")
            try:
                first = await self.source()
                sid = self.adapter.session_id
                versions = {dep.observation.resource: dep.observation.version for dep in first.record.invocation.dependencies
                            if isinstance(dep, c.ResourceDependency)}
            finally: self.core.close()
            self.core = c.Coherence.open_durable_with_dependency_equivalence(path)
            try:
                self.adapter = FakeAdapter(coherence=self.core)
                with self.assertRaises(c.RecoveryRequiredError): self.adapter.plan(self.adapter.session_id)
                for resource in self.core.authority_status().pending_sources:
                    self.core.reconcile_source(resource, versions[resource])
                self.core.acknowledge_durable_equivalence_recovery()
                self.assertEqual(self.core.record(first.artifact), first.record)
                with self.assertRaises(SessionMismatchError): self.adapter.plan(sid)
                # The new adapter has no ownership of the prior framework session.
                self.assertEqual(self.adapter.plan(self.adapter.session_id).steps, ())
            finally: self.core.close()

if __name__=='__main__':unittest.main()
