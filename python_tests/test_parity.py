"""Runs an identical graph through Rust and Python and compares observable results."""
from __future__ import annotations
import os
import subprocess
import unittest
import co2


def _camel(value: str) -> str:
    return "".join(part.capitalize() for part in value.split("_"))


def _plan_lines(core: co2.Coherence, label: str, policy: co2.PlanPolicy) -> list[str]:
    lines: list[str] = []
    for step in core.plan(policy).steps:
        reasons: list[str] = []
        for reason in step.reasons:
            name = _camel(reason.kind.value)
            if reason.prerequisite is not None:
                p = reason.prerequisite
                name += f"({p.computation},{p.output},{p.artifact},{_camel(p.action.value)})"
            reasons.append(name)
        paths = ",".join(">".join(c.artifact_path) for c in step.causes)
        lines.append(f"{label}|{step.computation}|{step.output}|{_camel(step.validity.value)}|{_camel(step.action.value)}|{_camel(step.assurance.value)}|{','.join(reasons)}|{paths}")
    return lines


def python_fixture() -> list[str]:
    core = co2.Coherence()
    core.register_resource("status", "1"); core.register_resource("other", "1")
    core.begin("a", "assess", resources=["status", "other"], strategy=co2.DependencyStrategy.EXPLICIT_STRUCTURED, execution=co2.ExecutionKind.PROBABILISTIC_REASONING)
    records = core.complete_outputs("a", [
        co2.OutputSubmission("developer", "dev", b"yes", co2.Declaration(co2.DeclarationSource.DEVELOPER, (co2.ResourceRef("status"),))),
        co2.OutputSubmission("model", "llm", b"maybe", co2.Declaration(co2.DeclarationSource.LLM, (co2.ResourceRef("status"),))),
    ])
    lines = [f"record|{r.artifact.id}|{_camel(r.provenance.assurance.value)}|{len(r.provenance.effective)}|{len(r.artifact.value)}" for r in records]
    core.begin("b", "runtime", artifacts=["dev"], strategy=co2.DependencyStrategy.RUNTIME_ENFORCED, execution=co2.ExecutionKind.DETERMINISTIC)
    core.context("b").artifact("dev")
    result = core.complete("b", "runtime-out", b"runtime")
    lines.append(f"observed|{_camel(result.provenance.assurance.value)}|{len(result.provenance.observed)}")
    core.begin("c", "approval", artifacts=["llm"], execution=co2.ExecutionKind.HUMAN_DECISION)
    core.complete("c", "approval-out", b"approved")
    core.register_resource("other", "2")
    lines.extend(_plan_lines(core, "default", co2.PlanPolicy()))
    lines.extend(_plan_lines(core, "permitted", co2.PlanPolicy(True)))
    core.begin("late", "late", resources=["status"], execution=co2.ExecutionKind.DETERMINISTIC)
    core.register_resource("status", "2")
    try:
        core.complete("late", "late-out", b"")
    except co2.StaleDependencyError:
        lines.append("late|StaleDependency")
    else:
        raise AssertionError("late result was accepted")
    return lines


class ParityTest(unittest.TestCase):
    def test_identical_rust_and_python_fixture(self) -> None:
        binary = os.environ.get("CO2_PARITY_BIN")
        if not binary:
            self.skipTest("set CO2_PARITY_BIN to the built Rust parity fixture")
        native = subprocess.run([binary], check=True, text=True, capture_output=True).stdout.splitlines()
        self.assertEqual(python_fixture(), native)
