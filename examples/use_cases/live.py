"""Run an explicitly opted-in live model use-case experiment.

Run: python examples/use_cases/live.py loan-assessment --live with credentials
and the optional dependencies required by that scenario's backend. Unlike run.py,
this sends synthetic prompts to an external provider and may incur charges. It
limits calls and enables no tools or external actions. Reported timings and token
usage describe this run, not a quality, equivalence, or cost guarantee.
"""

from __future__ import annotations

import argparse
import asyncio
from hashlib import sha256
from importlib.metadata import version
import json
import os
from typing import Any, TypedDict

from co2 import (
    Coherence,
    Declaration,
    DeclarationSource,
    DependencyStrategy,
    ExecutionKind,
    IdentityKind,
    LifecycleConfig,
    OutputSubmission,
    PlanPolicy,
    ResourceRef,
    StaleDependencyError,
)
from scenarios import SCENARIOS

SYSTEM = (
    "You are a synthetic scenario analyst. Given the task and synthetic information, "
    "return a concise assessment in plain text. Do not suggest or execute real actions."
)
# Each scenario selects its framework; live execution contacts its provider.
BACKENDS = {
    "loan-assessment": "openai-agents",
    "coding-agents": "openai-agents",
    "evolving-evidence": "langgraph",
    "supply-chain": "langgraph",
    "incident-investigation": "claude-agents",
}


# This wrapper counts requests and usage; it does not grant external tools.
class Provider:
    """Run bounded live requests using the backend selected by a synthetic scenario."""
    def __init__(self, framework: str, model: str):
        self.framework, self.model = framework, model
        self.calls = 0
        self.input_tokens = 0
        self.output_tokens = 0
        self.usage_available = True
        self.provider_cost_usd: float | None = None
        if framework in ("openai-agents", "langgraph"):
            from openai import AsyncOpenAI

            self.client = AsyncOpenAI(timeout=30, max_retries=0)
        if framework == "openai-agents":
            from agents import (
                Agent,
                ModelSettings,
                OpenAIResponsesModel,
                set_tracing_disabled,
            )

            set_tracing_disabled(True)
            self.agent = Agent(
                name="synthetic_assessor",
                instructions=SYSTEM,
                model=OpenAIResponsesModel(model=model, openai_client=self.client),
                model_settings=ModelSettings(max_tokens=128, store=False),
            )
        elif framework == "langgraph":
            from langgraph.graph import END, START, StateGraph

            class State(TypedDict):
                prompt: str
                answer: str

            async def assess(state: State) -> dict[str, str]:
                response = await self.client.responses.create(
                    model=self.model,
                    instructions=SYSTEM,
                    input=state["prompt"],
                    max_output_tokens=128,
                    store=False,
                )
                self.record_usage(response.usage)
                return {"answer": response.output_text}

            graph = StateGraph(State)
            graph.add_node("assess", assess)
            graph.add_edge(START, "assess")
            graph.add_edge("assess", END)
            self.graph = graph.compile()
        else:
            from co2.integrations.claude_agents import (
                ClaudeAgentsAdapter,
                ClaudeExecution,
            )

            owner = self

            class MeteredAdapter(ClaudeAgentsAdapter):
                async def _execute(
                    self, config: Any, prompt: str, session: str
                ) -> dict:
                    result = await super()._execute(config, prompt, session)
                    owner.provider_cost_usd = (owner.provider_cost_usd or 0.0) + result[
                        "total_cost_usd"
                    ]
                    return result

            self.adapter = MeteredAdapter(api_key=os.environ["ANTHROPIC_API_KEY"])
            self.config = ClaudeExecution(
                instructions=SYSTEM, model=model, max_budget_usd=0.05
            )
            self.usage_available = False

    def record_usage(self, usage: Any) -> None:
        if (
            usage is None
            or getattr(usage, "input_tokens", None) is None
            or getattr(usage, "output_tokens", None) is None
        ):
            self.usage_available = False
        else:
            self.input_tokens += usage.input_tokens
            self.output_tokens += usage.output_tokens

    async def execute(self, task: str, data: str) -> bytes:
        if self.calls >= 8:
            raise RuntimeError("provider call limit exceeded")
        self.calls += 1
        prompt = json.dumps({"synthetic_task": task, "synthetic_data": data})
        if self.framework == "openai-agents":
            from agents import Runner

            result = await Runner.run(self.agent, prompt, max_turns=1)
            for response in result.raw_responses:
                self.record_usage(response.usage)
            answer = result.final_output
        elif self.framework == "langgraph":
            answer = (await self.graph.ainvoke({"prompt": prompt}))["answer"]
        else:
            from co2 import ExecutionKind

            result = await self.adapter.run_agent(
                self.adapter.session_id,
                agent=f"task-{self.calls}",
                config=self.config,
                versions={},
                execution=ExecutionKind.PROBABILISTIC_REASONING,
                input_builder=lambda _ctx, _inv: prompt,
                output_encoder=lambda output: output.encode(),
            )
            answer = result.record.artifact.value.decode()
        if not isinstance(answer, str) or not answer.strip():
            raise RuntimeError("provider returned an empty response")
        return answer.encode()

    async def close(self) -> None:
        if self.framework in ("openai-agents", "langgraph"):
            await self.client.close()


async def run(slug: str, model: str) -> dict:
    """Execute one live synthetic scenario with host-controlled Co2 planning.

    The provider sees synthetic prompts; the report includes request counts,
    usage when available, dispositions, and late-publication outcome.
    """
    scenario, framework = SCENARIOS[slug], BACKENDS[slug]
    # A real provider is selected only from this explicit live-only entry point.
    provider = Provider(framework, model)
    # This policy permits a plan for stale reasoning; the host runs the work.
    policy = PlanPolicy(allow_probabilistic_recomputation=True)
    values = dict(zip(scenario.inputs, scenario.initial, strict=True))
    try:
        with Coherence(LifecycleConfig.bounded()) as core:
            package = {
                "openai-agents": "openai-agents",
                "langgraph": "langgraph",
                "claude-agents": "claude-agent-sdk",
            }[framework]
            # Provider, model and prompt configuration affect the output and
            # are versioned as a dependency alongside the synthetic source data.
            config_hash = sha256(
                json.dumps(
                    {
                        "framework": framework,
                        "framework_version": version(package),
                        "co2_version": version("context-coherence"),
                        "model": model,
                        "system": SYSTEM,
                        "prompt_schema": "synthetic-task-data-v1",
                        "max_output_tokens": (
                            128 if framework != "claude-agents" else None
                        ),
                    },
                    sort_keys=True,
                ).encode()
            ).hexdigest()
            core.register_resource("worker-config", config_hash)
            for name in scenario.inputs:
                core.register_resource(name, "v1")

            # Capture the full accessible snapshot; declare the actual source
            # and worker configuration that this synthetic prompt uses.
            async def assess(index: int) -> str:
                attempt, artifact = core.new_identities(
                    [IdentityKind.ATTEMPT, IdentityKind.ARTIFACT]
                )
                resource, finding = scenario.inputs[index], scenario.findings[index]
                core.begin(
                    attempt.value,
                    finding,
                    resources=[*scenario.inputs, "worker-config"],
                    execution=ExecutionKind.PROBABILISTIC_REASONING,
                    strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
                )
                value = await provider.execute(finding, values[resource])
                item = OutputSubmission(
                    "default",
                    artifact.value,
                    value,
                    Declaration(
                        DeclarationSource.DEVELOPER,
                        (ResourceRef(resource), ResourceRef("worker-config")),
                    ),
                )
                return core.complete_outputs(attempt.value, [item])[0].artifact.id

            # The aggregate depends on every finding artifact plus configuration.
            async def aggregate(artifacts: list[str]) -> str:
                attempt, artifact = core.new_identities(
                    [IdentityKind.ATTEMPT, IdentityKind.ARTIFACT]
                )
                core.begin(
                    attempt.value,
                    scenario.output,
                    resources=["worker-config"],
                    artifacts=artifacts,
                    execution=ExecutionKind.PROBABILISTIC_REASONING,
                )
                data = "\n".join(
                    core.record(item).artifact.value.decode() for item in artifacts
                )
                value = await provider.execute(scenario.output, data)
                return core.complete(attempt.value, artifact.value, value).artifact.id

            artifacts = list(await asyncio.gather(*(assess(i) for i in range(4))))
            original = artifacts.copy()
            previous = await aggregate(artifacts)
            started, release = asyncio.Event(), asyncio.Event()

            async def late() -> bool:
                attempt, artifact = core.new_identities(
                    [IdentityKind.ATTEMPT, IdentityKind.ARTIFACT]
                )
                core.begin(
                    attempt.value,
                    "late",
                    resources=[scenario.inputs[0], "worker-config"],
                    execution=ExecutionKind.PROBABILISTIC_REASONING,
                )
                started.set()
                result = await provider.execute(
                    "late " + scenario.findings[0], values[scenario.inputs[0]]
                )
                await release.wait()
                try:
                    core.complete(attempt.value, artifact.value, result)
                except StaleDependencyError:
                    core.abandon(attempt.value)
                    return True
                return False

            # Force an update after the attempt starts and before publication.
            pending = asyncio.create_task(late())
            try:
                await started.wait()
                core.register_resource(scenario.inputs[0], "v2")
                values[scenario.inputs[0]] = scenario.updated
            finally:
                release.set()
            rejected = await pending
            default = {s.computation: s.action.value for s in core.plan_actions().steps}
            planned = {
                s.computation: s.action.value for s in core.plan_actions(policy).steps
            }
            if (
                not rejected
                or default[scenario.findings[0]] != "block"
                or planned[scenario.findings[0]] != "recompute"
            ):
                raise RuntimeError("unexpected coherence plan")
            if (
                any(planned[name] != "reuse" for name in scenario.findings[1:])
                or planned[scenario.output] != "recompute"
            ):
                raise RuntimeError("unexpected reuse or downstream plan")
            # After validating the plan, rerun affected work and reuse others.
            artifacts[0] = await assess(0)
            current = await aggregate(artifacts)
            return {
                "scenario": slug,
                "framework": framework,
                "model": model,
                "mode": "live",
                "calls": provider.calls,
                "input_tokens": (
                    provider.input_tokens if provider.usage_available else None
                ),
                "output_tokens": (
                    provider.output_tokens if provider.usage_available else None
                ),
                "provider_reported_cost_usd": provider.provider_cost_usd,
                "late_result_rejected": rejected,
                "default_plan": default,
                "permitted_plan": planned,
                "preserved_outputs": sum(
                    a == b for a, b in zip(artifacts, original, strict=True)
                ),
                "aggregate_replaced": current != previous,
                "measurement_note": "Synthetic live run. No raw prompts or model outputs retained; nondeterministic outputs may differ between runs.",
            }
    finally:
        await provider.close()


def main() -> None:
    """Require explicit live mode and credentials before running a scenario."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenario", choices=BACKENDS)
    parser.add_argument("--live", action="store_true", required=True)
    parser.add_argument("--env-file", default=".env")
    parser.add_argument("--model")
    args = parser.parse_args()
    from dotenv import load_dotenv

    load_dotenv(args.env_file, override=False)
    framework = BACKENDS[args.scenario]
    key = "ANTHROPIC_API_KEY" if framework == "claude-agents" else "OPENAI_API_KEY"
    if not os.environ.get(key):
        parser.error(f"{key} is not configured")
    model = args.model or (
        "claude-haiku-4-5" if framework == "claude-agents" else "gpt-4.1-mini"
    )
    print(json.dumps(asyncio.run(run(args.scenario, model)), indent=2, sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        # Never print provider exception details or raw responses.
        import sys

        print(
            f"Live run failed ({type(exc).__name__}); no complete result produced.",
            file=sys.stderr,
        )
        raise SystemExit(1) from None
