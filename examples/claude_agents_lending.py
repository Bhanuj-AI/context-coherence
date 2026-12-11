"""Run a synthetic lending workflow through the Claude Agents adapter.

Run: python examples/claude_agents_lending.py with the claude-agents extra.
Default mode mocks the execution boundary; it does not exercise the real Claude
SDK/CLI. --live explicitly requests bounded provider calls and credentials.
The host compares plans, reuses credit, refreshes eligible work and probes a
late result. Approval and funding are synthetic historical records only.
"""
from __future__ import annotations
import argparse
import asyncio
from collections import Counter
import json
import os
import sys

from co2 import Declaration,DeclarationSource,DependencyStrategy,ExecutionKind,PlanPolicy,StaleDependencyError
from co2.integrations.claude_agents import ClaudeAgentsAdapter,ClaudeExecution

PROMPTS = {
 'eligibility':'Synthetic exercise only: decision is true exactly when status is active. Return JSON with boolean decision and string rationale.',
 'credit':'Synthetic exercise only: decision is true exactly when history is good. Return JSON with boolean decision and string rationale.',
 'recommendation':'Synthetic exercise only: decision is true exactly when eligibility and credit are true. Return JSON with boolean decision and string rationale.',
 'late':'Synthetic exercise only: decision is true exactly when status is active. Return JSON with boolean decision and string rationale.'}

class DemoAdapter(ClaudeAgentsAdapter):
    """Count requested executions; mock mode replaces SDK execution entirely."""
    def __init__(self, *, live=False, api_key=None):
        super().__init__(api_key=api_key)
        self.live=live;self.counts=Counter();self.pair=set()
        self.pair_ready=asyncio.Event();self.late_started=asyncio.Event();self.late_release=asyncio.Event()
    async def _execute(self,config,prompt,claude_session_id):
        values=json.loads(prompt);name=values.pop('task')
        if sum(self.counts.values())>=6:raise RuntimeError('execution budget exhausted')
        self.counts[name]+=1
        if name=='late':self.late_started.set()
        if self.live:return await super()._execute(config,json.dumps(values),claude_session_id)
        if name in ('eligibility','credit') and self.counts[name]==1:
            self.pair.add(name)
            if len(self.pair)==2:self.pair_ready.set()
            await asyncio.wait_for(self.pair_ready.wait(),5)
        if name=='late':await asyncio.wait_for(self.late_release.wait(),10)
        decision=(values['status']=='active' if name in ('eligibility','late') else values['history']=='good' if name=='credit' else values['eligibility'] and values['credit'])
        return {'session_id':claude_session_id,'result':json.dumps({'decision':decision,'rationale':'synthetic rule'}),
                'num_turns':1,'total_cost_usd':0}

def encode(text):
    """Accept one strict decision object and encode it for artifact publication."""
    candidate=text.strip()
    # Accept exactly one JSON object, optionally inside a single JSON code fence.
    # Surrounding prose, duplicate keys and schema violations remain errors.
    if candidate.startswith('```json\n') and candidate.endswith('\n```'):
        candidate=candidate[len('```json\n'):-len('\n```')]
    def unique_object(pairs):
        value={}
        for key,item in pairs:
            if key in value:raise ValueError('duplicate JSON key')
            value[key]=item
        return value
    value=json.loads(candidate,object_pairs_hook=unique_object)
    if type(value) is not dict or set(value)!= {'decision','rationale'} or type(value['decision']) is not bool or type(value['rationale']) is not str:
        raise ValueError('malformed decision')
    return json.dumps(value,sort_keys=True).encode()

async def run_workflow(*,live=False,api_key=None,model='claude-haiku-4-5'):
    """Run the synthetic adapter workflow in mock or explicitly opted-in live mode.

    Return plan dispositions, execution counts, reuse/replacement and late-result
    status. Mock mode replaces the SDK execution boundary rather than testing it.
    """
    a=DemoAdapter(live=live,api_key=api_key);sid=a.session_id;policy=PlanPolicy(True)
    versions={'status':'v1','history':'v1'}
    for k,v in versions.items():a.register_resource(k,v)
    # Configuration references join the trusted declaration so changing the
    # agent instructions or model cannot silently preserve an old result.
    configs={k:ClaudeExecution(instructions=v,model=model) for k,v in PROMPTS.items()}
    # Declare the source and configuration actually used by each assessment.
    # The host remains responsible for declaration completeness.
    async def assess(name,status,plan_policy=PlanPolicy()):
        used=('status',) if name=='eligibility' else ('history',)
        def make(ctx,inv):
            for k in used:ctx.resource(a.resource_id(k))
            return json.dumps({'task':name,**({'status':status} if name=='eligibility' else {'history':'good'})})
        return await a.run_agent(sid,agent=name,config=configs[name],versions=dict(versions),input_builder=make,output_encoder=encode,
            execution=ExecutionKind.PROBABILISTIC_REASONING,strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
            declaration=Declaration(DeclarationSource.DEVELOPER,tuple(a.resource_ref(k) for k in used)+(a.configuration_ref(name),)),policy=plan_policy)
    async def recommend(e,c,plan_policy=PlanPolicy()):
        artifacts=(('eligibility',e.artifact),('credit',c.artifact))
        def make(ctx,inv):
            return json.dumps({'task':'recommendation',**{name:json.loads(ctx.artifact(art).value)['decision'] for name,art in artifacts}})
        return await a.run_agent(sid,agent='recommendation',config=configs['recommendation'],versions={},artifacts=artifacts,
            execution=ExecutionKind.PROBABILISTIC_REASONING,input_builder=make,output_encoder=encode,policy=plan_policy)
    # Start independent assessments concurrently; the host owns this routing.
    initial=[asyncio.create_task(assess('eligibility','active')),asyncio.create_task(assess('credit','active'))]
    try:
        e,c=await asyncio.gather(*initial)
    except BaseException:
        for task in initial:
            if not task.done():task.cancel()
        await asyncio.gather(*initial,return_exceptions=True)
        raise
    r=await recommend(e,c)
    approval=a.record_historical(sid,agent='approval',versions={},artifacts=(('recommendation',r.artifact),),execution=ExecutionKind.HUMAN_DECISION,value=b'synthetic past approval')
    a.record_historical(sid,agent='funding',versions={},artifacts=(('approval',approval.artifact),),execution=ExecutionKind.IRREVERSIBLE_OPERATION,value=b'synthetic past funding')
    # Update the source token, compare policy outcomes, then route explicitly.
    a.register_resource('status','v2');versions['status']='v2'
    names=('eligibility','credit','recommendation','approval','funding')
    def actions(plan):return {n:next(s.action.value for s in plan.steps if s.computation==a.computation_id(n)) for n in names}
    default,permitted=actions(a.plan(sid)),actions(a.plan(sid,policy=policy))
    if permitted!={'eligibility':'recompute','credit':'reuse','recommendation':'recompute','approval':'revalidate','funding':'escalate'}:raise RuntimeError('host holds unexpected plan')
    a.reuse(sid,agent='credit',artifact=c.artifact,policy=policy)
    old_e,old_r=e,r
    e=await assess('eligibility','inactive',policy);r=await recommend(e,c,policy)
    main_counts=dict(a.counts)
    # Delay one run to demonstrate rejection when its source changes in flight.
    late=asyncio.create_task(a.run_agent(sid,agent='late',config=configs['late'],versions={'status':'v2'},
        execution=ExecutionKind.PROBABILISTIC_REASONING,input_builder=lambda ctx,inv:json.dumps({'task':'late','status':'inactive'}),output_encoder=encode))
    await asyncio.wait_for(a.late_started.wait(),10)
    if live:await asyncio.sleep(.05)
    pending=not late.done()
    if pending:a.register_resource('status','v3')
    a.late_release.set()
    try:await late;rejected=False
    except StaleDependencyError:rejected=True
    return {'mode':'live-sdk' if live else 'mock-execution-boundary','main_execution_counts':main_counts,'all_execution_counts':dict(a.counts),
        'parallel_mock_gate_reached':a.pair_ready.is_set() if not live else None,'default_plan':default,'permitted_plan':permitted,
        'credit_reused':True,'eligibility_replaced':e.artifact!=old_e.artifact,'recommendation_replaced':r.artifact!=old_r.artifact,
        'unique_claude_sessions':len({e.claude_session_id,c.claude_session_id,r.claude_session_id,old_e.claude_session_id,old_r.claude_session_id})==5,
        'late_update_while_pending':pending,'late_result_rejected':rejected,'historical_operations_executed':0,
        'final_decisions':{n:json.loads(x.record.artifact.value)['decision'] for n,x in (('eligibility',e),('credit',c),('recommendation',r))}}

def main():
    """Parse mock/live options and print the synthetic workflow report."""
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--live',action='store_true');p.add_argument('--model',default='claude-haiku-4-5');p.add_argument('--env-file',default='.env');args=p.parse_args()
    if args.live:
        from dotenv import load_dotenv
        load_dotenv(args.env_file,override=False)
        if not os.environ.get('ANTHROPIC_API_KEY'):p.error('ANTHROPIC_API_KEY is required')
    print(json.dumps(asyncio.run(run_workflow(live=args.live,api_key=os.environ.get('ANTHROPIC_API_KEY'),model=args.model)),indent=2,sort_keys=True))
if __name__=='__main__':
    try:main()
    except Exception as exc:
        print(f'Experiment failed ({type(exc).__name__}); no complete report produced.',file=sys.stderr);raise SystemExit(1) from None
