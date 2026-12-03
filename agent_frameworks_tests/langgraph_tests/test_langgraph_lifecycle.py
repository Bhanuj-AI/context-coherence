import unittest
from co2 import Coherence, LifecycleConfig, ExecutionKind, ScopedContext, Invocation
from langchain_core.runnables import RunnableConfig
from co2.integrations.langgraph import LangGraphAdapter

class GraphLifecycleTests(unittest.TestCase):
    def test_bounded_adapter_supersession_and_failure_release(self) -> None:
        core=Coherence(LifecycleConfig.bounded());a=LangGraphAdapter('thread',coherence=core);sid=a.session_id
        config: RunnableConfig={'configurable':{'thread_id':'thread'}}
        def fail(ctx: ScopedContext,inv: Invocation) -> bytes:raise RuntimeError('synthetic')
        a.register_resource('r','0')
        with self.assertRaises(RuntimeError):a.run_node(sid,config,node='node',versions={'r':'0'},execution=ExecutionKind.DETERMINISTIC,work=fail)
        core.collect();self.assertEqual(core.lifecycle_statistics().active_attempts,0)
        for i in range(100):
            a.register_resource('r',str(i))
            a.run_node(sid,config,node='node',versions={'r':str(i)},execution=ExecutionKind.DETERMINISTIC,work=lambda ctx,inv:b'value')
            core.collect()
        s=core.lifecycle_statistics();self.assertEqual((s.current_artifacts,s.historical_artifacts,s.outstanding_identities,s.legacy_replay_identities),(1,0,0,0))
