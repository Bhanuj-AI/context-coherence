import asyncio
import unittest
from co2 import Coherence,LifecycleConfig,ExecutionKind
from agent_frameworks_tests.claude_agents.test_claude_agents import FakeAdapter,CONFIG,data,encode

class ClaudeLifecycleTests(unittest.IsolatedAsyncioTestCase):
    async def test_cancelled_boundary_releases_core_snapshot(self):
        core=Coherence(LifecycleConfig.bounded());a=FakeAdapter(coherence=core);a.release=asyncio.Event()
        task=asyncio.create_task(a.run_agent(a.session_id,agent='a',config=CONFIG,versions={},input_builder=data,output_encoder=encode,execution=ExecutionKind.PROBABILISTIC_REASONING))
        await asyncio.wait_for(a.started.wait(),3);task.cancel()
        with self.assertRaises(asyncio.CancelledError):await task
        core.collect();s=core.lifecycle_statistics();self.assertEqual((s.active_attempts,s.current_artifacts,s.outstanding_identities),(0,0,0))
