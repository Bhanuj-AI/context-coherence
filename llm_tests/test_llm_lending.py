from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from threading import Event
import os

import pytest
from pydantic import ValidationError

from co2 import (ArtifactDependency, Coherence, DependencyAssurance, ExecutionKind,
                 OutputSubmission, PlanAction, PlanPolicy, ResourceDependency, StaleDependencyError)
from co2.integrations.langgraph import NodeNotEligibleError
from examples.llm_lending import Experiment, MockProvider, OpenAIProvider, PROMPTS, Reply


def state_for(exp: Experiment) -> dict:
    return {"session": exp.adapter.session_id, "versions": exp.versions.copy(),
            "status": "active", "history": "good"}


def steps(exp: Experiment, policy: PlanPolicy = PlanPolicy()) -> dict:
    plan = exp.adapter.plan(exp.adapter.session_id, exp.config, policy=policy)
    return {step.computation: step for step in plan.steps}


def test_comparison_and_synthetic_outcomes() -> None:
    exp = Experiment(MockProvider())
    result = exp.run()
    s = result["strategies"]
    assert [s[n]["model_invocations"] for n in ("stale", "full", "selective")] == [3, 6, 5]
    assert [s[n]["recomputed_artifacts"] for n in ("stale", "full", "selective")] == [0, 3, 2]
    assert not s["stale"]["all_correct"]
    assert s["full"]["all_correct"] and s["selective"]["all_correct"]
    assert result["default_plan"]["eligibility"] == "block"
    assert result["permitted_plan"] == {"eligibility": "recompute", "credit": "reuse", "recommendation": "recompute", "approval": "revalidate", "funding": "escalate"}
    assert result["attempt_ids_unique"] and result["historical_operations_replayed"] == 0
    assert len(exp.records["credit"]) == 1
    assert len(exp.records["eligibility"]) == len(exp.records["recommendation"]) == 2
    assert {name: len(records) for name, records in exp.full_records.items()} == {"eligibility": 1, "credit": 1, "recommendation": 1}


def test_provenance_includes_complete_request_configuration_and_artifacts() -> None:
    exp = Experiment(MockProvider())
    exp.run()
    first = exp.records["eligibility"][0].record
    credit = exp.records["credit"][0].record
    recommendation = exp.records["recommendation"][0].record
    resources = lambda record: {d.observation.resource for d in record.provenance.effective if isinstance(d, ResourceDependency)}
    assert resources(first) == {exp.adapter.resource_id(n) for n in ("status", "model-config", "output-schema", "prompt-eligibility")}
    assert resources(credit) == {exp.adapter.resource_id(n) for n in ("history", "model-config", "output-schema", "prompt-credit")}
    assert first.provenance.assurance == credit.provenance.assurance == DependencyAssurance.DEVELOPER_DECLARED
    assert first.invocation.execution == ExecutionKind.PROBABILISTIC_REASONING
    assert {d.id for d in recommendation.provenance.effective if isinstance(d, ArtifactDependency)} == {first.artifact.id, credit.artifact.id}
    assert resources(recommendation) == {exp.adapter.resource_id(n) for n in ("model-config", "output-schema", "prompt-recommendation")}
    assert exp.records["eligibility"][1].record.artifact.id != first.artifact.id


def test_changed_model_config_invalidates_independent_branches() -> None:
    exp = Experiment(MockProvider())
    exp.run()
    exp.adapter.register_resource("model-config", "new-config")
    p = steps(exp, exp.policy)
    for name in ("eligibility", "credit", "recommendation"):
        assert p[exp.adapter.computation_id(name)].action == PlanAction.RECOMPUTE


def test_probabilistic_recomputation_is_blocked_unless_explicitly_permitted() -> None:
    exp = Experiment(MockProvider())
    s = state_for(exp)
    exp.assess(s, exp.config, "eligibility", "initial")
    exp.adapter.register_resource("status", "inactive-v2")
    s.update(status="inactive", versions={**s["versions"], "status": "inactive-v2"})
    assert steps(exp)[exp.adapter.computation_id("eligibility")].action == PlanAction.BLOCK
    with pytest.raises(NodeNotEligibleError):
        exp.assess(s, exp.config, "eligibility", "initial")
    exp.assess(s, exp.config, "eligibility", "selective")
    assert len(exp.records["eligibility"]) == 2


def test_mock_changed_input_and_different_outputs_for_identical_input() -> None:
    class Varying:
        def __init__(self) -> None: self.n = 0
        def generate(self, task, prompt, inputs):
            self.n += 1
            return Reply({"decision": self.n == 1, "rationale": str(self.n)})
    mock = MockProvider()
    assert mock.generate("eligibility", PROMPTS["eligibility"], {"status": "active"}).output != mock.generate("eligibility", PROMPTS["eligibility"], {"status": "inactive"}).output
    # The same computation and exactly the same input observation may have two
    # distinct accepted probabilistic executions; planning is a host boundary.
    core, provider = Coherence(), Varying()
    core.register_resource("status", "v1")
    for i in range(2):
        attempt = f"attempt-{i}"
        core.begin(attempt, "reasoning", resources=("status",), execution=ExecutionKind.PROBABILISTIC_REASONING)
        output = provider.generate("eligibility", PROMPTS["eligibility"], {"status": "active"}).output
        core.complete_outputs(attempt, [OutputSubmission("default", f"artifact-{i}", str(output).encode())])
    assert core.record("artifact-0").artifact.value != core.record("artifact-1").artifact.value
    assert core.record("artifact-0").invocation.dependencies == core.record("artifact-1").invocation.dependencies


@pytest.mark.parametrize("failure", [TimeoutError, RuntimeError])
def test_failed_inference_never_publishes(failure) -> None:
    class Failing:
        def generate(self, task, prompt, inputs): raise failure("no output")
    exp = Experiment(Failing())
    with pytest.raises(failure): exp.assess(state_for(exp), exp.config, "eligibility", "initial")
    assert exp.records == {}
    assert not steps(exp)
    assert exp.meter.events[0]["outcome"] == "failed"


@pytest.mark.parametrize("output", [{"decision": "true", "rationale": "bad"}, {"decision": True}, {"decision": True, "rationale": "x", "extra": 1}])
def test_malformed_output_never_publishes(output) -> None:
    class Malformed:
        def generate(self, task, prompt, inputs): return Reply(output)
    exp = Experiment(Malformed())
    with pytest.raises(ValidationError): exp.assess(state_for(exp), exp.config, "eligibility", "initial")
    assert not steps(exp)


def test_update_during_inference_rejects_stale_result() -> None:
    started, resume = Event(), Event()
    class Waiting:
        def generate(self, task, prompt, inputs):
            started.set()
            assert resume.wait(5)
            return Reply({"decision": True, "rationale": "old status"})
    exp = Experiment(Waiting())
    with ThreadPoolExecutor(max_workers=1) as pool:
        future = pool.submit(exp.assess, state_for(exp), exp.config, "eligibility", "initial")
        assert started.wait(5)
        exp.adapter.register_resource("status", "inactive-v2")
        resume.set()
        with pytest.raises(StaleDependencyError): future.result()
    assert not steps(exp)


def test_late_result_probe_has_no_published_artifact() -> None:
    exp = Experiment(MockProvider())
    exp.run()
    probe = exp.late_result()
    assert probe["rejected_stale_results"] == 1 and not probe["late_node_published"]


def test_attempt_budget() -> None:
    exp = Experiment(MockProvider(), max_calls=1)
    exp.meter.call("x", "credit", {"history": "good"})
    with pytest.raises(RuntimeError, match="budget"):
        exp.meter.call("x", "credit", {"history": "good"})
    assert len(exp.meter.events) == 1


@pytest.mark.skipif(os.environ.get("CO2_LIVE_OPENAI_TEST") != "1", reason="explicit live opt-in required")
def test_openai_live_smoke() -> None:
    assert os.environ.get("OPENAI_API_KEY"), "set OPENAI_API_KEY in the environment"
    output = OpenAIProvider(os.environ.get("CO2_LIVE_MODEL", "gpt-4.1-mini"), 256, 30).generate(
        "eligibility", PROMPTS["eligibility"], {"status": "active"})
    assert isinstance(output.output["decision"], bool)
    assert output.input_tokens is not None and output.output_tokens is not None
