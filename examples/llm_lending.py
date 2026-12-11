"""Compare synthetic LangGraph/Co2 workflows with a bounded model budget.

Run: python examples/llm_lending.py --provider mock with the llm-example extra.
Mock mode makes no network calls. --provider openai explicitly opts into live
requests and requires credentials; --help lists call, token, timeout and trial
limits. Results compare observed execution and usage for this workload; they do
not prove model equivalence, predict billing, or perform lending actions.
"""
from __future__ import annotations

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from datetime import datetime, timezone
from hashlib import sha256
import json
import os
import sys
from pathlib import Path
from threading import Event, Lock
from time import perf_counter
from typing import Any, Protocol, TypedDict
from uuid import uuid4

from langchain_core.runnables import RunnableConfig
from langgraph.graph import END, START, StateGraph
from pydantic import BaseModel, ConfigDict

from co2 import (Declaration, DeclarationSource, DependencyStrategy, ExecutionKind, PlanPolicy, StaleDependencyError)
from co2.integrations.langgraph import LangGraphAdapter


class Reasoning(BaseModel):
    """Task-specific boolean and a short explanation, not a correctness proof."""
    model_config = ConfigDict(extra="forbid", strict=True)
    decision: bool
    rationale: str


PROMPTS = {
    "eligibility": "Synthetic exercise only. A customer is eligible if and only if status is active. Return decision and short rationale.",
    "credit": "Synthetic exercise only. Credit is acceptable if and only if history is good. Return decision and short rationale.",
    "recommendation": "Synthetic exercise only. Recommend approval if and only if both eligibility and credit are true. Return decision and short rationale.",
}
PRICE_SOURCE = "https://developers.openai.com/api/docs/models/gpt-4.1-mini"


def fingerprint(value: Any) -> str:
    return sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


@dataclass(frozen=True)
class Reply:
    output: Any
    input_tokens: int | None = None
    output_tokens: int | None = None
    cached_input_tokens: int | None = None


class Provider(Protocol):
    def generate(self, task: str, prompt: str, inputs: dict[str, Any]) -> Reply: ...


class MockProvider:
    """Deterministic local test double; token usage is explicitly unavailable."""
    def generate(self, task: str, prompt: str, inputs: dict[str, Any]) -> Reply:
        decision = (inputs["status"] == "active" if task == "eligibility" else
                    inputs["history"] == "good" if task == "credit" else
                    inputs["eligibility"] and inputs["credit"])
        return Reply({"decision": decision, "rationale": "synthetic rule"})


class OpenAIProvider:
    def __init__(self, model: str, max_output_tokens: int, timeout: float) -> None:
        import openai
        from openai import OpenAI
        self.client = OpenAI(timeout=timeout, max_retries=0)
        self.model = model
        self.max_output_tokens = max_output_tokens
        self.configuration = {"openai_sdk": openai.__version__, "base_url_hash": fingerprint(str(self.client.base_url)),
                              "timeout_seconds": timeout, "max_retries": 0}

    def generate(self, task: str, prompt: str, inputs: dict[str, Any]) -> Reply:
        response = self.client.responses.parse(
            model=self.model,
            input=[{"role": "developer", "content": prompt},
                   {"role": "user", "content": json.dumps(inputs, sort_keys=True)}],
            text_format=Reasoning,
            max_output_tokens=self.max_output_tokens,
            store=False,
        )
        if response.output_parsed is None:
            raise ValueError("Model response was incomplete, refused, or lacked a structured output")
        usage = response.usage
        details = usage.input_tokens_details if usage else None
        return Reply(response.output_parsed.model_dump(),
                     usage.input_tokens if usage else None,
                     usage.output_tokens if usage else None,
                     details.cached_tokens if details else None)


class Meter:
    """Count actual attempts, including failures; never retain prompts or responses."""
    def __init__(self, provider: Provider, max_calls: int) -> None:
        self.provider, self.max_calls = provider, max_calls
        self.prompts = dict(PROMPTS)
        self.lock = Lock()
        self.events: list[dict[str, Any]] = []

    # Count every model call before dispatch and enforce the shared budget.
    def call(self, phase: str, task: str, inputs: dict[str, Any], *, started: Event | None = None) -> Reasoning:
        with self.lock:
            if len(self.events) >= self.max_calls:
                raise RuntimeError("model call budget exhausted")
            event: dict[str, Any] = {"phase": phase, "task": task, "outcome": "in_flight",
                                     "input_tokens": None, "output_tokens": None,
                                     "cached_input_tokens": None}
            self.events.append(event)
        begin = perf_counter()
        event["started_at"] = begin
        if started:
            started.set()
        try:
            reply = self.provider.generate(task, self.prompts[task], inputs)
            event["input_tokens"] = reply.input_tokens
            event["output_tokens"] = reply.output_tokens
            event["cached_input_tokens"] = reply.cached_input_tokens
            result = Reasoning.model_validate(reply.output, strict=True)
            event["outcome"] = "success"
            return result
        except Exception:
            event["outcome"] = "failed"
            raise
        finally:
            event["ended_at"] = perf_counter()
            event["latency_seconds"] = event["ended_at"] - begin

    def summary(self, phases: set[str], model: str) -> dict[str, Any]:
        selected = [e for e in self.events if e["phase"] in phases]
        def total(field: str) -> int | None:
            values = [e[field] for e in selected]
            return sum(values) if all(v is not None for v in values) else None
        ins, outs, cached = total("input_tokens"), total("output_tokens"), total("cached_input_tokens")
        # Conservative upper estimate: cached input is charged at the full input rate.
        cost = (ins * .40 + outs * 1.60) / 1_000_000 if model == "gpt-4.1-mini" and ins is not None and outs is not None else None
        return {"model_invocations": len(selected), "input_tokens": ins, "output_tokens": outs,
                "cached_input_tokens": cached, "estimated_cost_usd": cost,
                "attempts_by_task": dict(Counter(e["task"] for e in selected)),
                "failed_attempts": sum(e["outcome"] == "failed" for e in selected)}


class State(TypedDict, total=False):
    session: str
    versions: dict[str, str]
    status: str
    history: str
    eligibility: str
    credit: str
    recommendation: str
    approval: str
    funding: str
    route: str
    default_plan: dict[str, str]
    permitted_plan: dict[str, str]
    plan_seconds: float
    initial_values: dict[str, bool]
    reused: int
    recomputed: int


class Experiment:
    """Compare stale, full-refresh and Co2-directed synthetic model workflows.

    The supplied provider may be a local mock or explicitly configured live
    client. Planning and execution are separate, and measurements are workload-
    specific rather than a guarantee of model quality or production performance.
    """
    def __init__(self, provider: Provider, *, model: str = "mock", max_calls: int = 32,
                 max_output_tokens: int = 256) -> None:
        self.model = model
        self.max_output_tokens = max_output_tokens
        self.meter = Meter(provider, max_calls)
        self.adapter = LangGraphAdapter("llm-" + uuid4().hex)
        self.config = {"configurable": {"thread_id": self.adapter.thread_id}}
        self.policy = PlanPolicy(allow_probabilistic_recomputation=True)
        self.records: dict[str, list[Any]] = {}
        self.records_lock = Lock()
        # A model result depends on configuration, prompt and schema as well as
        # customer data; fingerprint each so relevant changes invalidate outputs.
        self.versions = {"status": "active-v1", "history": "good-v1",
                         "model-config": fingerprint({"model": model, "max_output_tokens": max_output_tokens,
                                                      "provider": type(provider).__name__, "provider_configuration": getattr(provider, "configuration", {}), "store": False}),
                         "output-schema": fingerprint(Reasoning.model_json_schema())}
        self.versions.update({"prompt-" + task: fingerprint(prompt) for task, prompt in self.meter.prompts.items()})
        for name, version in self.versions.items():
            self.adapter.register_resource(name, version)
        self.counts: Counter[str] = Counter()

    # Capture accessible source/configuration versions before model execution.
    # Structured declarations are host assertions about the prompt inputs.
    def assess(self, state: State, config: RunnableConfig, task: str, phase: str) -> dict[str, str]:
        versions = state["versions"]
        names = ("status", "model-config", "output-schema", "prompt-eligibility") if task == "eligibility" else ("history", "model-config", "output-schema", "prompt-credit")
        inputs = {"status": state["status"]} if task == "eligibility" else {"history": state["history"]}
        def work(context: Any, _invocation: Any) -> bytes:
            for name in names:
                context.resource(self.adapter.resource_id(name))
            return self.meter.call(phase, task, inputs).model_dump_json().encode()
        result = self.adapter.run_node(state["session"], config, node=task,
            versions={name: versions[name] for name in names},
            execution=ExecutionKind.PROBABILISTIC_REASONING,
            strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
            declaration=Declaration(DeclarationSource.DEVELOPER, tuple(self.adapter.resource_ref(n) for n in names)),
            policy=self.policy if phase == "selective" else PlanPolicy(), work=work)
        with self.records_lock:
            self.records.setdefault(task, []).append(result)
        return {task: result.artifact}

    # Recommendation consumes prior artifact identities as well as configuration.
    def recommend(self, state: State, config: RunnableConfig, phase: str) -> dict[str, str]:
        names = ("model-config", "output-schema", "prompt-recommendation")
        artifacts = (("eligibility", state["eligibility"]), ("credit", state["credit"]))
        def work(context: Any, _invocation: Any) -> bytes:
            for name in names:
                context.resource(self.adapter.resource_id(name))
            values = {node: Reasoning.model_validate_json(context.artifact(artifact).value).decision
                      for node, artifact in artifacts}
            return self.meter.call(phase, "recommendation", values).model_dump_json().encode()
        result = self.adapter.run_node(state["session"], config, node="recommendation",
            versions={name: state["versions"][name] for name in names}, artifacts=artifacts,
            execution=ExecutionKind.PROBABILISTIC_REASONING,
            policy=self.policy if phase == "selective" else PlanPolicy(), work=work)
        self.records.setdefault("recommendation", []).append(result)
        return {"recommendation": result.artifact}

    def value(self, node: str, artifact: str, state: State, config: RunnableConfig) -> bool:
        record = self.adapter.reuse(state["session"], config, node=node, artifact=artifact, policy=self.policy)
        return Reasoning.model_validate_json(record.artifact.value).decision

    def build_graph(self) -> Any:
        def eligibility(s: State, config: RunnableConfig) -> dict[str, str]: return self.assess(s, config, "eligibility", "initial")
        def credit(s: State, config: RunnableConfig) -> dict[str, str]: return self.assess(s, config, "credit", "initial")
        def recommendation(s: State, config: RunnableConfig) -> dict[str, str]: return self.recommend(s, config, "initial")
        # Seed historical records only: no approval or funding is performed.
        def history(s: State, config: RunnableConfig) -> dict[str, str]:
            approval = self.adapter.record_historical(s["session"], config, node="approval", versions={},
                artifacts=(("recommendation", s["recommendation"]),), execution=ExecutionKind.HUMAN_DECISION, value=b"synthetic prior approval")
            funding = self.adapter.record_historical(s["session"], config, node="funding", versions={},
                artifacts=(("approval", approval.artifact),), execution=ExecutionKind.IRREVERSIBLE_OPERATION, value=b"synthetic prior funding")
            return {"approval": approval.artifact, "funding": funding.artifact}
        def change(s: State, config: RunnableConfig) -> dict[str, Any]:
            values = {n: self.value(n, s[n], s, config) for n in ("eligibility", "credit", "recommendation")}
            self.initial_elapsed = perf_counter() - self.run_started
            self.adapter.register_resource("status", "inactive-v2")
            return {"status": "inactive", "versions": {**s["versions"], "status": "inactive-v2"}, "initial_values": values}
        # Routing uses Co2 dispositions; the graph remains the scheduler.
        def plan(s: State, config: RunnableConfig) -> dict[str, Any]:
            self.adapter.validate_snapshot(s["session"], config, {n: s[n] for n in ("eligibility", "credit", "recommendation", "approval", "funding")})
            start = perf_counter()
            default = self.adapter.plan(s["session"], config)
            permitted = self.adapter.plan(s["session"], config, policy=self.policy)
            elapsed = perf_counter() - start
            def actions(p: Any) -> dict[str, str]:
                return {n: next(step.action.value for step in p.steps if step.computation == self.adapter.computation_id(n))
                        for n in ("eligibility", "credit", "recommendation", "approval", "funding")}
            d, a = actions(default), actions(permitted)
            # Fail closed on an unexpected plan before the graph takes a route.
            expected = {"eligibility": "recompute", "credit": "reuse", "recommendation": "recompute", "approval": "revalidate", "funding": "escalate"}
            if a != expected or d["eligibility"] != "block":
                raise RuntimeError("unexpected Co2 plan; graph remains on hold")
            self.adapter.reuse(s["session"], config, node="credit", artifact=s["credit"], policy=self.policy)
            return {"default_plan": d, "permitted_plan": a, "plan_seconds": elapsed, "route": "recompute", "reused": 1, "recomputed": 0}
        def recompute_eligibility(s: State, config: RunnableConfig) -> dict[str, Any]:
            return {**self.assess(s, config, "eligibility", "selective"), "recomputed": s["recomputed"] + 1}
        def recompute_recommendation(s: State, config: RunnableConfig) -> dict[str, Any]:
            return {**self.recommend(s, config, "selective"), "recomputed": s["recomputed"] + 1}
        g = StateGraph(State)
        for name, fn in (("eligibility", eligibility), ("credit", credit), ("recommendation", recommendation),
                         ("history", history), ("change", change), ("plan", plan),
                         ("recompute_eligibility", recompute_eligibility), ("recompute_recommendation", recompute_recommendation)):
            g.add_node(name, fn)
        g.add_edge(START, "eligibility"); g.add_edge(START, "credit")
        g.add_edge(["eligibility", "credit"], "recommendation")
        g.add_edge("recommendation", "history"); g.add_edge("history", "change"); g.add_edge("change", "plan")
        g.add_conditional_edges("plan", lambda s: s["route"], {"recompute": "recompute_eligibility", "hold": END})
        g.add_edge("recompute_eligibility", "recompute_recommendation"); g.add_edge("recompute_recommendation", END)
        return g.compile()

    def run(self) -> dict[str, Any]:
        """Execute the selective graph and a separate full-refresh comparison."""
        before = perf_counter()
        self.run_started = before
        state: State = self.build_graph().invoke({"session": self.adapter.session_id, "versions": self.versions.copy(),
                                                   "status": "active", "history": "good"}, self.config)
        selective_total = perf_counter() - before
        final = {n: self.value(n, state[n], state, self.config) for n in ("eligibility", "credit", "recommendation")}
        # The full-refresh branch has its own authority and publishes each output.
        # It uses the same provider, model, prompts, schema and changed inputs.
        start = perf_counter()
        # Full refresh gets a separate authority but uses the same model inputs.
        full = Experiment(self.meter.provider, model=self.model, max_calls=self.meter.max_calls,
                          max_output_tokens=self.max_output_tokens)
        full.meter = self.meter
        full.adapter.register_resource("status", "inactive-v2")
        full_state: State = {"session": full.adapter.session_id,
                             "versions": {**full.versions, "status": "inactive-v2"},
                             "status": "inactive", "history": "good"}
        with ThreadPoolExecutor(max_workers=2) as pool:
            e = pool.submit(full.assess, full_state, full.config, "eligibility", "full")
            c = pool.submit(full.assess, full_state, full.config, "credit", "full")
            full_state.update(e.result()); full_state.update(c.result())
        full_state.update(full.recommend(full_state, full.config, "full"))
        full_values = {n: full.value(n, full_state[n], full_state, full.config)
                       for n in ("eligibility", "credit", "recommendation")}
        self.full_records = full.records
        full_seconds = perf_counter() - start
        # Shared initial wall time ends before status change. Derive it from model call intervals,
        # and label it as provider-span rather than independent end-to-end latency.
        initial_events = [e for e in self.meter.events if e["phase"] == "initial"]
        initial_span = max(e["ended_at"] for e in initial_events) - min(e["started_at"] for e in initial_events)
        expected = {"eligibility": False, "credit": True, "recommendation": False}
        def result(values: dict[str, bool], phases: set[str], reused: int, recomputed: int, seconds: float) -> dict[str, Any]:
            return {"values": values, "expected": expected, "task_correctness": {k: values[k] == v for k, v in expected.items()},
                    "all_correct": values == expected, "reused_artifacts": reused, "recomputed_artifacts": recomputed,
                    "end_to_end_elapsed_seconds": seconds, **self.meter.summary(phases, self.model)}
        return {"default_plan": state["default_plan"], "permitted_plan": state["permitted_plan"],
                "planning_overhead_seconds_two_plans": state["plan_seconds"], "shared_initial_provider_span_seconds": initial_span,
                "strategies": {
                    "stale": result(state["initial_values"], {"initial"}, 3, 0, self.initial_elapsed),
                    "full": result(full_values, {"initial", "full"}, 0, 3, self.initial_elapsed + full_seconds),
                    "selective": result(final, {"initial", "selective"}, state["reused"], state["recomputed"], selective_total)},
                "selective_graph_end_to_end_seconds": selective_total,
                "shared_initial_graph_elapsed_seconds": self.initial_elapsed,
                "full_post_change_elapsed_seconds": full_seconds,
                "historical_operations_replayed": 0,
                "attempt_ids_unique": len({r.attempt for records in self.records.values() for r in records}) == sum(map(len, self.records.values()))}

    # A controlled in-flight update checks publication fencing separately.
    def late_result(self) -> dict[str, Any]:
        """Probe publication fencing by changing an input during a pending model call."""
        started, release = Event(), Event()
        versions = {"status": "inactive-v2", "model-config": self.versions["model-config"],
                    "output-schema": self.versions["output-schema"], "prompt-eligibility": self.versions["prompt-eligibility"]}
        def run() -> None:
            def work(ctx: Any, _invocation: Any) -> bytes:
                for name in versions: ctx.resource(self.adapter.resource_id(name))
                try:
                    result = self.meter.call("late", "eligibility", {"status": "inactive"}, started=started)
                finally:
                    release.wait(timeout=60)
                return result.model_dump_json().encode()
            self.adapter.run_node(self.adapter.session_id, self.config, node="late-check", versions=versions,
                execution=ExecutionKind.PROBABILISTIC_REASONING, work=work)
        with ThreadPoolExecutor(max_workers=1) as pool:
            future = pool.submit(run)
            if not started.wait(30):
                release.set()
                future.result()
                raise RuntimeError("late-result inference did not start")
            self.adapter.register_resource("status", "active-v3")
            updated = perf_counter()
            release.set()
            try:
                future.result()
            except StaleDependencyError:
                rejected = True
            else:
                rejected = False
        event = next(e for e in reversed(self.meter.events) if e["phase"] == "late")
        return {"rejected_stale_results": int(rejected),
                "resource_update_during_provider_call": event["started_at"] <= updated <= event["ended_at"],
                "late_node_published": any(s.computation == self.adapter.computation_id("late-check") for s in self.adapter.plan(self.adapter.session_id, self.config).steps),
                **self.meter.summary({"late"}, self.model)}


def main() -> None:
    """Parse provider, budget and output options, then print or save the report."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--provider", choices=("mock", "openai"), default="mock")
    parser.add_argument("--model", default="gpt-4.1-mini")
    parser.add_argument("--trials", type=int, default=1)
    parser.add_argument("--max-calls", type=int, default=27, help="global cap across all trials")
    parser.add_argument("--max-output-tokens", type=int, default=256)
    parser.add_argument("--timeout", type=float, default=30)
    parser.add_argument("--env-file", default=".env")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if not 1 <= args.trials <= 3 or not 1 <= args.max_calls <= 100 or not 32 <= args.max_output_tokens <= 1024 or not 0 < args.timeout <= 120:
        parser.error("limits: trials 1..3, max-calls 1..100, max-output-tokens 32..1024, timeout (0,120]")
    if args.max_calls < args.trials * 9:
        parser.error("comparison and late-result check need at least 9 calls per trial")
    if args.provider == "openai":
        from dotenv import load_dotenv
        load_dotenv(args.env_file, override=False)
        if not os.environ.get("OPENAI_API_KEY"):
            parser.error("OPENAI_API_KEY is not configured")
        provider: Provider = OpenAIProvider(args.model, args.max_output_tokens, args.timeout)
        model = args.model
    else:
        provider, model = MockProvider(), "mock"
    results = []
    for _ in range(args.trials):
        experiment = Experiment(provider, model=model, max_calls=9, max_output_tokens=args.max_output_tokens)
        result = experiment.run()
        result["late_result"] = experiment.late_result()
        result["actual_total_model_invocations"] = len(experiment.meter.events)
        results.append(result)
    report = {"schema_version": 1, "provider": args.provider, "model": model,
              "created_utc": datetime.now(timezone.utc).isoformat(), "trials": results,
              "pricing": {"source": PRICE_SOURCE, "input_usd_per_million": .40, "output_usd_per_million": 1.60,
                          "applies_only_to_model": "gpt-4.1-mini", "cached_input_charged_at_full_rate": True},
              "measurement_note": "Strategies share initial calls; strategy costs include that baseline and must not be summed. End-to-end estimates share the measured initial graph; full adds its post-change work and excludes scheduling time between branches. Selective is actual graph wall time. Mock token usage is unavailable."}
    text = json.dumps(report, indent=2, sort_keys=True)
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(text + "\n")
    print(text)


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        # Provider errors may contain request details; never log those details.
        print(f"Experiment failed ({type(exc).__name__}); no complete report was produced.", file=sys.stderr)
        raise SystemExit(1) from None
