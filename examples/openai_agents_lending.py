"""Run a synthetic lending workflow through the OpenAI Agents adapter.

Run: python examples/openai_agents_lending.py with the openai-agents extra.
Default mock mode needs no credentials or network; --live explicitly opts into
bounded provider requests and requires credentials. The host compares default
and explicitly permitted probabilistic plans, reuses credit, refreshes eligible
work and probes a late result. Historical approval/funding are records only.
"""
from __future__ import annotations

import argparse
import asyncio
from collections import Counter
from hashlib import sha256
import json
import os
import sys
from typing import Any, AsyncIterator

from agents import Agent, Model, ModelResponse, ModelSettings, OpenAIResponsesModel, Usage
from openai import AsyncOpenAI
from openai.types.responses import ResponseOutputMessage, ResponseOutputText
from pydantic import BaseModel, ConfigDict

from co2 import (Declaration, DeclarationSource, DependencyStrategy, ExecutionKind,
                 PlanPolicy, StaleDependencyError)
from co2.integrations.openai_agents import OpenAIAgentsAdapter


class Decision(BaseModel):
    model_config = ConfigDict(extra="forbid", strict=True)
    decision: bool
    rationale: str


PROMPTS = {
    "eligibility": "Synthetic exercise: eligibility is true exactly when status is active. Return a decision and brief rationale.",
    "credit": "Synthetic exercise: credit is acceptable exactly when history is good. Return a decision and brief rationale.",
    "recommendation": "Synthetic exercise: recommend approval exactly when eligibility and credit are both true. Return a decision and brief rationale.",
    "late": "Synthetic exercise: eligibility is true exactly when status is active. Return a decision and brief rationale.",
}


class MockModel(Model):
    """Public SDK model interface; no provider calls and no fake SDK runner."""
    def __init__(self, name: str, *, pair: set[str], pair_ready: asyncio.Event,
                 late_release: asyncio.Event) -> None:
        self.name, self.pair, self.pair_ready, self.late_release = name, pair, pair_ready, late_release
        self.calls = 0

    async def get_response(self, system_instructions: Any, input: Any, *args: Any, **kwargs: Any) -> ModelResponse:
        self.calls += 1
        if self.name in ("eligibility", "credit") and self.calls == 1:
            self.pair.add(self.name)
            if len(self.pair) == 2:
                self.pair_ready.set()
            await asyncio.wait_for(self.pair_ready.wait(), 5)
        if self.name == "late":
            await asyncio.wait_for(self.late_release.wait(), 10)
        if isinstance(input, str):
            raw = input
        else:
            raw = input[-1]["content"]
            if isinstance(raw, list):
                raw = raw[0]["text"]
        values = json.loads(raw)
        if self.name in ("eligibility", "late"):
            decision = values["status"] == "active"
        elif self.name == "credit":
            decision = values["history"] == "good"
        else:
            decision = values["eligibility"] and values["credit"]
        text = json.dumps({"decision": decision, "rationale": "synthetic rule"})
        message = ResponseOutputMessage(id="mock-message", type="message", role="assistant", status="completed",
            content=[ResponseOutputText(type="output_text", text=text, annotations=[])])
        return ModelResponse(output=[message], usage=Usage(requests=1), response_id="mock-response")

    def stream_response(self, *args: Any, **kwargs: Any) -> AsyncIterator[Any]:
        raise NotImplementedError("this experiment uses non-streaming calls")


class CountingModel(Model):
    def __init__(self, name: str, delegate: Model, counts: Counter[str], *, started: asyncio.Event | None = None) -> None:
        self.name, self.delegate, self.counts, self.started = name, delegate, counts, started

    async def get_response(self, *args: Any, **kwargs: Any) -> ModelResponse:
        """Enforce the shared call limit and delegate the actual model request."""
        if sum(self.counts.values()) >= 6:
            raise RuntimeError("model call budget exhausted")
        self.counts[self.name] += 1
        if self.started is not None:
            self.started.set()
        return await self.delegate.get_response(*args, **kwargs)

    def stream_response(self, *args: Any, **kwargs: Any) -> AsyncIterator[Any]:
        return self.delegate.stream_response(*args, **kwargs)


async def run_workflow(*, live: bool = False, model: str = "gpt-4.1-mini") -> dict[str, Any]:
    """Host-controlled routing; only the five permitted model calls are replayed."""
    adapter = OpenAIAgentsAdapter()
    session = adapter.session_id
    policy = PlanPolicy(allow_probabilistic_recomputation=True)
    counts: Counter[str] = Counter()
    pair: set[str] = set()
    pair_ready, late_release, late_started = asyncio.Event(), asyncio.Event(), asyncio.Event()
    client = AsyncOpenAI(timeout=30, max_retries=0) if live else None
    live_model = OpenAIResponsesModel(model=model, openai_client=client) if client else None
    models: dict[str, Model] = {}
    for name in PROMPTS:
        delegate = live_model if live_model else MockModel(name, pair=pair, pair_ready=pair_ready, late_release=late_release)
        models[name] = CountingModel(name, delegate, counts, started=late_started if name == "late" else None)
    agents = {name: Agent(name=name, instructions=prompt, model=models[name], output_type=Decision,
                          model_settings=ModelSettings(max_tokens=256, store=False))
              for name, prompt in PROMPTS.items()}
    # Prompts and model configuration affect results and are versioned inputs too.
    versions = {"status": "v1", "history": "v1", "model-config": f"{model if live else 'mock'}:max256",
                **{f"prompt-{name}": sha256(prompt.encode()).hexdigest() for name, prompt in PROMPTS.items()}}
    for resource, version in versions.items():
        adapter.register_resource(resource, version)

    # Accessible inputs are captured broadly; the trusted declaration must
    # cover every input used by this particular agent, including configuration.
    async def assessment(name: str, status: str, history: str, *, phase_policy: PlanPolicy = PlanPolicy()):
        prompt = f"prompt-{name}"
        accessible = {key: versions[key] for key in ("status", "history", "model-config", prompt)}
        used = ("status", "model-config", prompt) if name == "eligibility" else ("history", "model-config", prompt)
        data = {"status": status} if name == "eligibility" else {"history": history}
        def make_input(context: Any, invocation: Any) -> str:
            for key in used:
                context.resource(adapter.resource_id(key))
            return json.dumps(data)
        return await adapter.run_agent(session, agent=name, sdk_agent=agents[name], versions=accessible,
            execution=ExecutionKind.PROBABILISTIC_REASONING, strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
            declaration=Declaration(DeclarationSource.DEVELOPER, tuple(adapter.resource_ref(x) for x in used)),
            input_builder=make_input, output_encoder=lambda v: v.model_dump_json().encode(), policy=phase_policy)

    # Record the recommendation as dependent on both upstream artifact IDs.
    async def recommend(eligibility: Any, credit: Any, *, phase_policy: PlanPolicy = PlanPolicy()):
        artifacts = (("eligibility", eligibility.artifact), ("credit", credit.artifact))
        def make_input(context: Any, invocation: Any) -> str:
            values = {name: Decision.model_validate_json(context.artifact(a).value).decision for name, a in artifacts}
            for name in ("model-config", "prompt-recommendation"):
                context.resource(adapter.resource_id(name))
            return json.dumps(values)
        return await adapter.run_agent(session, agent="recommendation", sdk_agent=agents["recommendation"],
            versions={k: versions[k] for k in ("model-config", "prompt-recommendation")}, artifacts=artifacts,
            execution=ExecutionKind.PROBABILISTIC_REASONING, input_builder=make_input,
            output_encoder=lambda v: v.model_dump_json().encode(), policy=phase_policy)

    try:
        eligibility, credit = await asyncio.gather(assessment("eligibility", "active", "good"),
                                                   assessment("credit", "active", "good"))
        recommendation = await recommend(eligibility, credit)
        approval = adapter.record_historical(session, agent="approval", versions={}, artifacts=(("recommendation", recommendation.artifact),),
                                             execution=ExecutionKind.HUMAN_DECISION, value=b"synthetic historical approval")
        funding = adapter.record_historical(session, agent="funding", versions={}, artifacts=(("approval", approval.artifact),),
                                            execution=ExecutionKind.IRREVERSIBLE_OPERATION, value=b"synthetic historical funding")
        versions["status"] = "v2"
        adapter.register_resource("status", "v2")
        names = ("eligibility", "credit", "recommendation", "approval", "funding")
        def actions(plan: Any) -> dict[str, str]:
            return {name: next(s.action.value for s in plan.steps if s.computation == adapter.computation_id(name)) for name in names}
        # Default blocks stale probabilistic work; explicit policy may permit it.
        # The application still decides whether to run the replacement.
        default = actions(adapter.plan(session))
        permitted = actions(adapter.plan(session, policy=policy))
        expected = {"eligibility": "recompute", "credit": "reuse", "recommendation": "recompute", "approval": "revalidate", "funding": "escalate"}
        if permitted != expected or default["eligibility"] != "block":
            raise RuntimeError("unexpected plan; host declines to run agents")
        # Validate the credit record before reusing it; run only selected work.
        adapter.reuse(session, agent="credit", artifact=credit.artifact, policy=policy)
        old_eligibility, old_recommendation = eligibility, recommendation
        eligibility = await assessment("eligibility", "inactive", "good", phase_policy=policy)
        recommendation = await recommend(eligibility, credit, phase_policy=policy)
        main_counts = dict(counts)
        # A sixth, deliberately stale model result. The mock waits for the
        # update; a live call is tested only if it is still in flight.
        late_versions = {k: versions[k] for k in ("status", "model-config", "prompt-late")}
        def late_input(context: Any, invocation: Any) -> str:
            for key in late_versions:
                context.resource(adapter.resource_id(key))
            return json.dumps({"status": "inactive"})
        # Keep one result in flight while status changes to exercise fencing.
        late_task = asyncio.create_task(adapter.run_agent(session, agent="late", sdk_agent=agents["late"],
            versions=late_versions, execution=ExecutionKind.PROBABILISTIC_REASONING,
            input_builder=late_input, output_encoder=lambda v: v.model_dump_json().encode()))
        await asyncio.wait_for(late_started.wait(), 10)
        if live:
            await asyncio.sleep(0.05)
        update_while_pending = not late_task.done()
        if update_while_pending:
            adapter.register_resource("status", "v3")
        late_release.set()
        try:
            await late_task
            late_rejected = False
        except StaleDependencyError:
            late_rejected = True
        final_values = {"eligibility": Decision.model_validate_json(eligibility.record.artifact.value).decision,
                        "credit": Decision.model_validate_json(credit.record.artifact.value).decision,
                        "recommendation": Decision.model_validate_json(recommendation.record.artifact.value).decision}
        return {"mode": "live" if live else "mock", "model": model if live else "mock",
                "main_model_calls": main_counts, "all_model_calls": dict(counts),
                "default_plan": default, "permitted_plan": permitted,
                "parallel_mock_gate_reached": pair_ready.is_set() if not live else None,
                "credit_reused": True, "eligibility_replaced": eligibility.artifact != old_eligibility.artifact,
                "recommendation_replaced": recommendation.artifact != old_recommendation.artifact,
                "attempts_unique": len({old_eligibility.attempt, credit.attempt, old_recommendation.attempt,
                                        eligibility.attempt, recommendation.attempt, approval.attempt, funding.attempt}) == 7,
                "late_update_while_pending": update_while_pending, "late_result_rejected": late_rejected,
                "historical_operations_executed": 0, "final_decisions": final_values}
    finally:
        late_release.set()
        if client:
            await client.close()


def main() -> None:
    """Parse mock/live options and print the synthetic workflow report."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--live", action="store_true", help="opt in to at most six model calls")
    parser.add_argument("--model", default="gpt-4.1-mini")
    parser.add_argument("--env-file", default=".env")
    args = parser.parse_args()
    if args.live:
        from dotenv import load_dotenv
        load_dotenv(args.env_file, override=False)
        if not os.environ.get("OPENAI_API_KEY"):
            parser.error("OPENAI_API_KEY is not configured")
    print(json.dumps(asyncio.run(run_workflow(live=args.live, model=args.model)), indent=2, sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        print(f"Experiment failed ({type(exc).__name__}); no complete report produced.", file=sys.stderr)
        raise SystemExit(1) from None
