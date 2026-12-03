import asyncio
import unittest
from co2 import Coherence, LifecycleConfig, ExecutionKind, PlanPolicy
from co2.integrations.google_adk import GoogleADKAdapter, ADKIntegrationError, SessionMismatchError
from agent_frameworks_tests.google_adk.test_google_adk import adk_agent,ControlledModel,data,encode

class ADKLifecycleTests(unittest.IsolatedAsyncioTestCase):
    async def test_quiescent_session_reclamation_and_version_ledger_capacity(self):
        core=Coherence(LifecycleConfig.bounded());a=GoogleADKAdapter(coherence=core,max_sessions=2,max_session_versions=2,max_session_state_bytes=1024);sid=a.session_id
        async def run(v):return await a.run_agent(sid,agent='a',adk_agent=adk_agent(),versions={},session_state_version=v,input_builder=data,output_encoder=encode,execution=ExecutionKind.PROBABILISTIC_REASONING,policy=PlanPolicy(True))
        a.register_session_state('a','1',{'status':'active'});first=await run('1')
        a.register_session_state('a','2',{'status':'inactive'});second=await run('2')
        core.collect();self.assertEqual(await a.collect_sessions(sid),1)
        self.assertIsNone(await a.session_service.get_session(app_name=first.adk_app_name,user_id=first.adk_user_id,session_id=first.adk_session_id))
        await a.validate_snapshot(sid,{'a':second.artifact})
        with self.assertRaises(SessionMismatchError):a.register_session_state('a','1',{'status':'different'})
        with self.assertRaises(ADKIntegrationError):a.register_session_state('a','3',{'status':'active'})

    async def test_cancelled_session_deleted_and_active_cleanup_rejected(self):
        core=Coherence(LifecycleConfig.bounded());a=GoogleADKAdapter(coherence=core,max_sessions=1);sid=a.session_id
        a.register_session_state('a','1',{'status':'active'});started=asyncio.Event();release=asyncio.Event()
        task=asyncio.create_task(a.run_agent(sid,agent='a',adk_agent=adk_agent(ControlledModel(started=started,release=release)),versions={},session_state_version='1',input_builder=data,output_encoder=encode,execution=ExecutionKind.PROBABILISTIC_REASONING))
        await asyncio.wait_for(started.wait(),3)
        with self.assertRaises(ADKIntegrationError):await a.collect_sessions(sid)
        task.cancel()
        with self.assertRaises(asyncio.CancelledError):await task
        sessions=await a.session_service.list_sessions(app_name=a._app,user_id=a._user)
        self.assertEqual(len(sessions.sessions),0);core.collect();self.assertEqual(core.lifecycle_statistics().active_attempts,0)
