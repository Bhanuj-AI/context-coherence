"""Run a synthetic lending workflow through the Google ADK adapter.

Run: python examples/google_adk_lending.py with the google-adk extra.
Default mock mode needs no credentials or network; --live explicitly opts into
bounded provider requests and requires credentials. The host compares plans,
reuses credit, refreshes eligible work and probes a late result. ADK session
state does not itself prove dependency completeness or authorize an action.
"""
from __future__ import annotations

import argparse
import asyncio
from collections import Counter
from hashlib import sha256
import json
import os
import sys
from typing import Any, AsyncGenerator

from google.adk.agents import LlmAgent
from google.adk.models import BaseLlm, LlmResponse
from google.adk.models.google_llm import Gemini
from google.genai import types
from pydantic import Field

from co2 import (Declaration, DeclarationSource, DependencyStrategy, ExecutionKind,
                 PlanPolicy, StaleDependencyError)
from co2.integrations.google_adk import GoogleADKAdapter


PROMPTS = {
    'eligibility': 'Synthetic exercise. Session status is {status}. Eligibility is true exactly when active. Return JSON with boolean decision and string rationale.',
    'credit': 'Synthetic exercise. Session credit history is {history}. Credit is true exactly when good. Return JSON with boolean decision and string rationale.',
    'recommendation': 'Synthetic exercise. Approve exactly when eligibility and credit are true. Return JSON with boolean decision and string rationale.',
    'late': 'Synthetic exercise. Session status is {status}. Eligibility is true exactly when active. Return JSON with boolean decision and string rationale.',
}


class MockModel(BaseLlm):
    """Public ADK model interface; the real ADK runner and session service run."""
    model: str = 'mock'
    task: str
    pair: Any = Field(exclude=True)
    pair_ready: Any = Field(exclude=True)
    late_release: Any = Field(exclude=True)
    calls: int = 0

    async def generate_content_async(self, llm_request: Any, stream: bool = False) -> AsyncGenerator[LlmResponse, None]:
        self.calls += 1
        if self.task in ('eligibility', 'credit') and self.calls == 1:
            self.pair.add(self.task)
            if len(self.pair) == 2: self.pair_ready.set()
            await asyncio.wait_for(self.pair_ready.wait(), 5)
        if self.task == 'late': await asyncio.wait_for(self.late_release.wait(), 10)
        values = json.loads(llm_request.contents[-1].parts[0].text)
        if self.task in ('eligibility', 'late'): decision = values['status'] == 'active'
        elif self.task == 'credit': decision = values['history'] == 'good'
        else: decision = values['eligibility'] and values['credit']
        result = json.dumps({'decision': decision, 'rationale': 'synthetic rule'})
        yield LlmResponse(content=types.Content(role='model', parts=[types.Part(text=result)]), turn_complete=True)


class CountingModel(BaseLlm):
    model: str = 'counting'
    task: str
    delegate: Any = Field(exclude=True)
    counts: Any = Field(exclude=True)
    started: Any = Field(default=None, exclude=True)

    async def generate_content_async(self, llm_request: Any, stream: bool = False) -> AsyncGenerator[LlmResponse, None]:
        if sum(self.counts.values()) >= 6: raise RuntimeError('model call budget exhausted')
        self.counts[self.task] += 1
        if self.started: self.started.set()
        async for response in self.delegate.generate_content_async(llm_request, stream=stream):
            yield response


def output(event: Any) -> bytes:
    """Validate the expected JSON decision and encode canonical bytes for publication."""
    if not event.content or not event.content.parts or len(event.content.parts) != 1:
        raise ValueError('expected one text response')
    text = event.content.parts[0].text
    data = json.loads(text)
    if set(data) != {'decision', 'rationale'} or type(data['decision']) is not bool or type(data['rationale']) is not str:
        raise ValueError('malformed synthetic decision')
    return json.dumps(data, sort_keys=True).encode()


async def run_workflow(*, live: bool = False, model: str = 'gemini-2.5-flash') -> dict[str, Any]:
    """Run the synthetic ADK workflow and compare default and permitted plans.

    Mock mode is local; live mode explicitly contacts the configured provider.
    Return execution counts, reuse/replacement details and the late-result probe.
    """
    adapter = GoogleADKAdapter()
    sid = adapter.session_id
    policy = PlanPolicy(allow_probabilistic_recomputation=True)
    counts: Counter[str] = Counter()
    pair: set[str] = set()
    pair_ready, late_release, late_started = asyncio.Event(), asyncio.Event(), asyncio.Event()
    agents = {}
    for name in PROMPTS:
        if live:
            delegate = Gemini(model=model, retry_options=types.HttpRetryOptions(attempts=1),
                              client_kwargs={'http_options': types.HttpOptions(timeout=30000)})
        else:
            delegate = MockModel(task=name, pair=pair, pair_ready=pair_ready, late_release=late_release)
        counted = CountingModel(task=name, delegate=delegate, counts=counts, started=late_started if name == 'late' else None)
        agents[name] = LlmAgent(name=name, model=counted, instruction=PROMPTS[name],
                                generate_content_config=types.GenerateContentConfig(max_output_tokens=256))
    # Include prompt and model configuration in the host's versioned context.
    versions = {'status': 'v1', 'history': 'v1', 'model-config': f'{model if live else "mock"}:max256',
                **{f'prompt-{name}': sha256(prompt.encode()).hexdigest() for name, prompt in PROMPTS.items()}}
    for name, version in versions.items(): adapter.register_resource(name, version)
    # Version accessible session state independently of the source resources.
    adapter.register_session_state('eligibility', 's1', {'status': 'active'})
    adapter.register_session_state('credit', 's1', {'history': 'good'})
    adapter.register_session_state('recommendation', 's1', {})
    adapter.register_session_state('late', 's1', {'status': 'inactive'})
    state_versions = {'eligibility': 's1', 'credit': 's1', 'recommendation': 's1', 'late': 's1'}

    # Capture source versions and session state; declarations name both the
    # actual source inputs and the agent's versioned session snapshot.
    async def assessment(name: str, status: str, history: str, *, plan_policy: PlanPolicy = PlanPolicy()):
        prompt = f'prompt-{name}'
        accessible = {key: versions[key] for key in ('status', 'history', 'model-config', prompt)}
        used = ('status', 'model-config', prompt) if name == 'eligibility' else ('history', 'model-config', prompt)
        values = {'status': status} if name == 'eligibility' else {'history': history}
        def make_input(context: Any, invocation: Any) -> str:
            for key in used: context.resource(adapter.resource_id(key))
            return json.dumps(values)
        return await adapter.run_agent(sid, agent=name, adk_agent=agents[name], versions=accessible,
            session_state_version=state_versions[name], execution=ExecutionKind.PROBABILISTIC_REASONING,
            strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
            declaration=Declaration(DeclarationSource.DEVELOPER, tuple(adapter.resource_ref(k) for k in used) + (adapter.session_ref(name),)),
            input_builder=make_input, output_encoder=output, policy=plan_policy)

    async def recommendation(eligibility: Any, credit: Any, *, plan_policy: PlanPolicy = PlanPolicy()):
        artifacts = (('eligibility', eligibility.artifact), ('credit', credit.artifact))
        def make_input(context: Any, invocation: Any) -> str:
            values = {name: json.loads(context.artifact(artifact).value)['decision'] for name, artifact in artifacts}
            for key in ('model-config', 'prompt-recommendation'): context.resource(adapter.resource_id(key))
            return json.dumps(values)
        return await adapter.run_agent(sid, agent='recommendation', adk_agent=agents['recommendation'],
            versions={k: versions[k] for k in ('model-config', 'prompt-recommendation')},
            session_state_version=state_versions['recommendation'], artifacts=artifacts,
            execution=ExecutionKind.PROBABILISTIC_REASONING, input_builder=make_input, output_encoder=output, policy=plan_policy)

    # Independent initial assessments can overlap; the host owns scheduling.
    eligibility, credit = await asyncio.gather(assessment('eligibility', 'active', 'good'), assessment('credit', 'active', 'good'))
    recommend = await recommendation(eligibility, credit)
    approval = adapter.record_historical(sid, agent='approval', versions={}, artifacts=(('recommendation', recommend.artifact),),
                                         execution=ExecutionKind.HUMAN_DECISION, value=b'synthetic historical approval')
    funding = adapter.record_historical(sid, agent='funding', versions={}, artifacts=(('approval', approval.artifact),),
                                        execution=ExecutionKind.IRREVERSIBLE_OPERATION, value=b'synthetic historical funding')
    await adapter.validate_snapshot(sid, {'eligibility': eligibility.artifact, 'credit': credit.artifact,
        'recommendation': recommend.artifact, 'approval': approval.artifact, 'funding': funding.artifact})
    versions['status'] = 'v2'
    adapter.register_resource('status', 'v2')
    adapter.register_session_state('eligibility', 's2', {'status': 'inactive'})
    state_versions['eligibility'] = 's2'
    await adapter.validate_snapshot(sid, {'eligibility': eligibility.artifact, 'credit': credit.artifact,
        'recommendation': recommend.artifact, 'approval': approval.artifact, 'funding': funding.artifact})
    names = ('eligibility', 'credit', 'recommendation', 'approval', 'funding')
    def actions(plan: Any) -> dict[str, str]:
        return {name: next(s.action.value for s in plan.steps if s.computation == adapter.computation_id(name)) for name in names}
    # Default policy blocks stale probabilistic work; explicit policy can permit it.
    default, permitted = actions(adapter.plan(sid)), actions(adapter.plan(sid, policy=policy))
    expected = {'eligibility': 'recompute', 'credit': 'reuse', 'recommendation': 'recompute', 'approval': 'revalidate', 'funding': 'escalate'}
    if permitted != expected or default['eligibility'] != 'block': raise RuntimeError('unexpected plan; host holds')
    # Reuse validates ownership/currentness; only affected work is run again.
    adapter.reuse(sid, agent='credit', artifact=credit.artifact, policy=policy)
    old_eligibility, old_recommend = eligibility, recommend
    eligibility = await assessment('eligibility', 'inactive', 'good', plan_policy=policy)
    recommend = await recommendation(eligibility, credit, plan_policy=policy)
    main_counts = dict(counts)
    late_versions = {k: versions[k] for k in ('status', 'model-config', 'prompt-late')}
    def late_input(context: Any, invocation: Any) -> str:
        for key in late_versions: context.resource(adapter.resource_id(key))
        return json.dumps({'status': 'inactive'})
    # The pending run must fail publication if its captured input changes.
    late_task = asyncio.create_task(adapter.run_agent(sid, agent='late', adk_agent=agents['late'], versions=late_versions,
        session_state_version='s1', execution=ExecutionKind.PROBABILISTIC_REASONING, input_builder=late_input, output_encoder=output))
    await asyncio.wait_for(late_started.wait(), 10)
    if live: await asyncio.sleep(0.05)
    update_while_pending = not late_task.done()
    if update_while_pending:
        adapter.register_resource('status', 'v3')
        adapter.register_session_state('late', 's2', {'status': 'active'})
    late_release.set()
    try:
        await late_task
        rejected = False
    except StaleDependencyError:
        rejected = True
    return {'mode': 'live' if live else 'mock', 'model': model if live else 'mock',
            'main_model_calls': main_counts, 'all_model_calls': dict(counts), 'default_plan': default,
            'permitted_plan': permitted, 'parallel_mock_gate_reached': pair_ready.is_set() if not live else None,
            'credit_reused': True, 'eligibility_replaced': eligibility.artifact != old_eligibility.artifact,
            'recommendation_replaced': recommend.artifact != old_recommend.artifact,
            'unique_adk_sessions': len({eligibility.adk_session_id, old_eligibility.adk_session_id, credit.adk_session_id,
                                        recommend.adk_session_id, old_recommend.adk_session_id}) == 5,
            'late_update_while_pending': update_while_pending, 'late_result_rejected': rejected,
            'historical_operations_executed': 0,
            'final_decisions': {name: json.loads(result.record.artifact.value)['decision']
                                for name, result in (('eligibility', eligibility), ('credit', credit), ('recommendation', recommend))}}


def main() -> None:
    """Parse mock/live options and print the synthetic workflow report."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--live', action='store_true', help='opt in to at most six model calls')
    parser.add_argument('--model', default='gemini-2.5-flash')
    parser.add_argument('--env-file', default='.env')
    args = parser.parse_args()
    if args.live:
        from dotenv import load_dotenv
        load_dotenv(args.env_file, override=False)
        if not (os.environ.get('GOOGLE_API_KEY') or os.environ.get('GEMINI_API_KEY')):
            parser.error('set GOOGLE_API_KEY or GEMINI_API_KEY for the live experiment')
    print(json.dumps(asyncio.run(run_workflow(live=args.live, model=args.model)), indent=2, sort_keys=True))


if __name__ == '__main__':
    try: main()
    except Exception as exc:
        print(f'Experiment failed ({type(exc).__name__}); no complete report produced.', file=sys.stderr)
        raise SystemExit(1) from None
