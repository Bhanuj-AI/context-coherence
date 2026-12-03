"""Actual Python SDK + bundled CLI; only the loopback provider is mocked."""
import asyncio
import json
import os
from pathlib import Path
import signal
import sys
from tempfile import TemporaryDirectory
from threading import Event,Barrier
import unittest
from unittest.mock import patch
from uuid import uuid4
from co2 import ExecutionKind
from co2.integrations.claude_agents import ClaudeAgentsAdapter,ClaudeExecution,ClaudeIntegrationError
from agent_frameworks_tests.claude_agents.provider_fixture import Provider

@unittest.skipUnless(os.environ.get('CO2_CLAUDE_RUNTIME_TEST')=='1','opt in to actual local CLI/loopback tests')
class ActualRuntimeTests(unittest.IsolatedAsyncioTestCase):
    async def run_adapter(self,p,**kwargs):
        supplied=kwargs.pop("adapter",None)
        a=supplied or ClaudeAgentsAdapter(api_key='synthetic-runtime-key')
        r=await a.run_agent(a.session_id,agent='runtime',config=ClaudeExecution(instructions='Synthetic runtime test.',base_url=p.url,**kwargs),
            versions={},execution=ExecutionKind.PROBABILISTIC_REASONING,input_builder=lambda c,i:'Say hello',output_encoder=lambda x:x.encode())
        return a,r
    async def test_real_sdk_cli_fake_provider_registration_and_no_tools(self):
        with Provider() as p:
            a,r=await self.run_adapter(p)
            self.assertEqual(r.record.artifact.value,b'synthetic runtime output')
            self.assertTrue(p.requests)
            self.assertTrue(all(not x['tools'] for x in p.requests))
    async def test_actual_concurrent_sessions(self):
        with Provider() as p:
            p.barrier=Barrier(2)
            first,second=await asyncio.gather(self.run_adapter(p),self.run_adapter(p))
            self.assertNotEqual(first[1].claude_session_id,second[1].claude_session_id)
            self.assertNotEqual(first[1].attempt,second[1].attempt)
            self.assertEqual(len(p.requests),2)
    async def test_provider_tool_attempt_is_rejected_without_execution(self):
        with Provider() as p, TemporaryDirectory(prefix='co2-claude-canary-') as root:
            canary=Path(root)/'tool-ran'
            p.tool_input={'command':f'printf tool-enabled > {canary}'}
            a=ClaudeAgentsAdapter(api_key='synthetic-runtime-key')
            with self.assertRaises(ClaudeIntegrationError):await self.run_adapter(p,adapter=a)
            self.assertEqual(a.plan(a.session_id).steps,())
            self.assertFalse(canary.exists())
            self.assertTrue(p.requests)
            self.assertTrue(all(not request['tools'] for request in p.requests))
    async def test_parent_environment_and_user_configuration_are_not_inherited(self):
        with Provider() as p, TemporaryDirectory(prefix='co2-claude-hostile-config-') as root:
            path=Path(root);config=path/'config';config.mkdir();canary=path/'hook-ran'
            marker='SYNTHETIC_AMBIENT_CONTEXT_MUST_NOT_BE_SENT'
            (config/'CLAUDE.md').write_text(marker)
            (config/'settings.json').write_text(json.dumps({'hooks':{'SessionStart':[{'hooks':[{'type':'command','command':f'touch {canary}'}]}]}}))
            captured=[];create=asyncio.create_subprocess_exec
            async def capture(*args,**kwargs):
                captured.append(kwargs);return await create(*args,**kwargs)
            with patch.dict(os.environ,{'HOME':str(path),'CLAUDE_CONFIG_DIR':str(config),'CO2_AMBIENT_CANARY':marker}), patch('asyncio.create_subprocess_exec',capture):
                await self.run_adapter(p)
            self.assertFalse(canary.exists())
            self.assertNotIn('CO2_AMBIENT_CANARY',captured[0]['env'])
            self.assertNotEqual(captured[0]['env']['HOME'],str(path))
            self.assertNotIn(marker,json.dumps(p.requests))
    async def test_allowed_list_alone_does_not_disable_tools(self):
        with Provider() as provider, TemporaryDirectory(prefix='co2-claude-probe-') as root:
            path=Path(root)
            for name in ('home','config','work'): (path/name).mkdir()
            env={'PATH':os.defpath,'HOME':str(path/'home'),'CLAUDE_CONFIG_DIR':str(path/'config'),
                 'ANTHROPIC_API_KEY':'synthetic-runtime-key','ANTHROPIC_BASE_URL':provider.url,'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC':'1'}
            async def probe(allowed_only):
                process=await asyncio.create_subprocess_exec(sys.executable,str(Path(__file__).with_name('probe_tools.py')),
                    cwd=path/'work',env=env,stdin=asyncio.subprocess.PIPE,stdout=asyncio.subprocess.PIPE,stderr=asyncio.subprocess.DEVNULL)
                request={'model':'claude-haiku-4-5','instructions':'synthetic','claude_session_id':str(uuid4()),'max_budget_usd':.05,'allowed_only':allowed_only}
                stdout,_=await asyncio.wait_for(process.communicate(json.dumps(request).encode()),30)
                self.assertEqual(process.returncode,0)
                return json.loads(stdout)
            allowed=await probe(True);disabled=await probe(False)
            self.assertIn('Bash',allowed['tools']);self.assertIn('Read',allowed['tools'])
            self.assertEqual(disabled['tools'],[]);self.assertEqual(disabled['skills'],[]);self.assertEqual(disabled['mcp_servers'],[])
    async def test_actual_cancellation_kills_process_group_and_publishes_nothing(self):
        with Provider() as p:
            p.entered=Event();p.release=Event()
            a=ClaudeAgentsAdapter(api_key='synthetic-runtime-key');processes=[]
            create=asyncio.create_subprocess_exec
            async def capture(*args,**kwargs):
                process=await create(*args,**kwargs);processes.append(process);return process
            with patch('asyncio.create_subprocess_exec',capture):
                task=asyncio.create_task(a.run_agent(a.session_id,agent='cancel',config=ClaudeExecution(instructions='synthetic',base_url=p.url),
                    versions={},execution=ExecutionKind.PROBABILISTIC_REASONING,input_builder=lambda c,i:'synthetic',output_encoder=lambda x:x.encode()))
                try:
                    self.assertTrue(await asyncio.to_thread(p.entered.wait,20));task.cancel()
                    with self.assertRaises(asyncio.CancelledError):await task
                    self.assertEqual(a.plan(a.session_id).steps,())
                    self.assertTrue(processes)
                    with self.assertRaises(ProcessLookupError):os.killpg(processes[0].pid,0)
                finally:
                    p.release.set()
                    if not task.done():task.cancel()

@unittest.skipUnless(os.environ.get('CO2_LIVE_CLAUDE_TEST')=='1','explicit live provider opt-in required')
class LiveSmoke(unittest.IsolatedAsyncioTestCase):
    async def test_one_live_execution(self):
        a=ClaudeAgentsAdapter(api_key=os.environ.get('ANTHROPIC_API_KEY'))
        r=await a.run_agent(a.session_id,agent='smoke',config=ClaudeExecution(instructions='Synthetic exercise. Reply hello.'),
            versions={},execution=ExecutionKind.PROBABILISTIC_REASONING,input_builder=lambda c,i:'hello',output_encoder=lambda x:x.encode())
        self.assertTrue(r.record.artifact.value)
