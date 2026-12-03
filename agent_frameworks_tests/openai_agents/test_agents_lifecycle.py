import asyncio
import unittest
from co2 import Coherence,LifecycleConfig,ExecutionKind
from co2.integrations.openai_agents import OpenAIAgentsAdapter
from agent_frameworks_tests.openai_agents.test_openai_agents import agent,ControlledModel,data,encode

class AgentsLifecycleTests(unittest.IsolatedAsyncioTestCase):
    async def test_cancelled_and_failed_calls_release_snapshots(self):
        core=Coherence(LifecycleConfig.bounded());a=OpenAIAgentsAdapter(coherence=core);sid=a.session_id
        async def run(model):return await a.run_agent(sid,agent='a',sdk_agent=agent(model),versions={},input_builder=data,output_encoder=encode,execution=ExecutionKind.PROBABILISTIC_REASONING)
        with self.assertRaises(RuntimeError):await run(ControlledModel(fail=True))
        started,release=asyncio.Event(),asyncio.Event();task=asyncio.create_task(run(ControlledModel(started=started,release=release)))
        await asyncio.wait_for(started.wait(),3);task.cancel()
        with self.assertRaises(asyncio.CancelledError):await task
        core.collect();s=core.lifecycle_statistics();self.assertEqual((s.active_attempts,s.current_artifacts,s.outstanding_identities),(0,0,0))
