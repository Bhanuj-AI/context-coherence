"""Compare repeat-all execution with host-directed Co2 planning.

Called by run.py with a Scenario and optionally a worker. The baseline runs all
four findings again after one source changes. The Co2 workflow records trusted
per-output dependencies, asks for a plan, then the host reruns affected work and
the aggregate. Matching hashes compare final outputs for these synthetic inputs;
timings do not establish production performance or real-world equivalence.
"""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
from threading import Event
from time import perf_counter
from typing import Callable

from co2 import (
    Coherence,
    Declaration,
    DeclarationSource,
    DependencyAssurance,
    DependencyStrategy,
    ExecutionKind,
    IdentityKind,
    LifecycleConfig,
    OutputSubmission,
    PlanAction,
    PlanPolicy,
    ResourceRef,
    StaleDependencyError,
)
from scenarios import Scenario

Worker = Callable[[str, str], bytes]


def require(condition: bool, message: str) -> None:
    """Fail the synthetic experiment if an expected condition does not hold."""
    if not condition:
        raise RuntimeError(message)


def synthetic_worker(name: str, value: str) -> bytes:
    """Compute a deterministic synthetic finding or aggregate from the supplied value."""
    rules = {
        "eligibility": {"active": "eligible", "inactive": "ineligible"},
        "credit_assessment": {"good": "acceptable"},
        "identity_check": {"verified": "verified"},
        "risk_assessment": {"low": "low risk"},
        "interface_analysis": {"v1": "compatible", "v2": "contract changed"},
        "implementation_review": {"branch_a": "reviewed"},
        "test_analysis": {"passing": "passing"},
        "security_analysis": {"reviewed": "reviewed"},
        "finding_a": {"unconfirmed": "provisional", "retracted": "withdrawn"},
        "finding_b": {"supported": "supported"},
        "finding_c": {"supported": "supported"},
        "method_check": {"reproducible": "reproducible"},
        "supplier_assessment": {
            "available": "supplier available",
            "unavailable": "alternative required",
        },
        "stock_assessment": {"sufficient": "stock sufficient"},
        "demand_assessment": {"stable": "demand stable"},
        "transport_assessment": {"open": "route open"},
        "threat_finding": {"low": "low threat", "high": "high threat"},
        "asset_finding": {"known": "known asset"},
        "policy_finding": {"review_required": "human review required"},
        "log_finding": {"clean": "no known indicators"},
    }
    if name in rules:
        outcome = rules[name][value]
    else:
        findings = dict(item.split(":", 1) for item in value.split("|"))
        if name == "recommendation":
            outcome = (
                "review"
                if findings["eligibility"] != "eligible"
                else "eligible for further review"
            )
        elif name == "integration_review":
            outcome = (
                "reassess implementation"
                if findings["interface_analysis"] != "compatible"
                else "ready for review"
            )
        elif name == "research_report":
            outcome = (
                "finding withdrawn"
                if findings["finding_a"] == "withdrawn"
                else "finding provisional"
            )
        elif name == "supply_plan":
            outcome = (
                "find alternative supplier"
                if findings["supplier_assessment"] == "alternative required"
                else "continue supplier assessment"
            )
        elif name == "incident_report":
            outcome = (
                "escalate for human review"
                if findings["threat_finding"] == "high threat"
                else "continue monitoring"
            )
        else:
            raise ValueError(f"unknown output: {name}")
        # Include all input findings in the report so changes in any declared
        # dependency change the artifact even when the headline stays the same.
        outcome += " | " + value
    return f"{name}:{outcome}".encode()


# Baseline deliberately reruns all findings after the change.
def baseline(scenario: Scenario, worker: Worker = synthetic_worker) -> dict:
    """Run every finding before and after the first input changes; return counts and hash."""
    start = perf_counter()
    values = dict(zip(scenario.inputs, scenario.initial, strict=True))
    counts = {name: 0 for name in (*scenario.findings, scenario.output)}

    def run_all():
        findings = []
        for resource, name in zip(scenario.inputs, scenario.findings, strict=True):
            findings.append(worker(name, values[resource]))
            counts[name] += 1
        result = worker(scenario.output, b"|".join(findings).decode())
        counts[scenario.output] += 1
        return result

    run_all()
    values[scenario.inputs[0]] = scenario.updated
    final = run_all()
    return {
        "result_sha256": sha256(final).hexdigest(),
        "total_executions": sum(counts.values()),
        "by_output": counts,
        "elapsed_seconds": round(perf_counter() - start, 6),
    }


# Co2 describes valid and stale records; this host executes the chosen work.
def coherent(scenario: Scenario, worker: Worker = synthetic_worker) -> dict:
    """Follow Co2 dispositions after a source update and return counts and evidence.

    A supplied worker computes findings; the host publishes and selectively
    reruns them. Counts exclude the separate late-publication safety probe.
    """
    start = perf_counter()
    counts = {name: 0 for name in (*scenario.findings, scenario.output)}
    values = dict(zip(scenario.inputs, scenario.initial, strict=True))
    execution = (
        ExecutionKind.PROBABILISTIC_REASONING
        if scenario.probabilistic
        else ExecutionKind.DETERMINISTIC
    )
    permitted = PlanPolicy(allow_probabilistic_recomputation=scenario.probabilistic)
    with Coherence(LifecycleConfig.bounded()) as core:
        for resource in scenario.inputs:
            core.register_resource(resource, "v1")

        # One captured context can publish separate, trusted per-output contracts.
        # Correctness depends on each worker actually using only its named input.
        def assessments(indices: tuple[int, ...]) -> dict[str, str]:
            reservations = core.new_identities(
                [IdentityKind.ATTEMPT] + [IdentityKind.ARTIFACT] * len(indices)
            )
            attempt = reservations[0].value
            core.begin(
                attempt,
                "assess",
                resources=list(scenario.inputs),
                execution=execution,
                strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
            )
            outputs = []
            for i, identity in zip(indices, reservations[1:], strict=True):
                resource, name = scenario.inputs[i], scenario.findings[i]
                value = worker(name, values[resource])
                counts[name] += 1
                outputs.append(
                    OutputSubmission(
                        name,
                        identity.value,
                        value,
                        Declaration(
                            DeclarationSource.DEVELOPER, (ResourceRef(resource),)
                        ),
                    )
                )
            return {
                r.artifact.output: r.artifact.id
                for r in core.complete_outputs(attempt, outputs)
            }

        # The aggregate captures current finding artifact identities as inputs.
        def aggregate(findings: dict[str, str]) -> str:
            attempt, artifact = core.new_identities(
                [IdentityKind.ATTEMPT, IdentityKind.ARTIFACT]
            )
            core.begin(
                attempt.value,
                scenario.output,
                artifacts=list(findings.values()),
                execution=execution,
            )
            encoded = b"|".join(
                core.record(findings[name]).artifact.value for name in scenario.findings
            )
            value = worker(scenario.output, encoded.decode())
            counts[scenario.output] += 1
            return core.complete(attempt.value, artifact.value, value).artifact.id

        artifacts = assessments((0, 1, 2, 3))
        old = artifacts.copy()
        report = aggregate(artifacts)
        # These records model prior actions; the example never executes them.
        if scenario.safety:
            for name, kind in (
                ("containment", ExecutionKind.SIDE_EFFECTING_OPERATION),
                ("destructive_remediation", ExecutionKind.IRREVERSIBLE_OPERATION),
            ):
                attempt, artifact = core.new_identities(
                    [IdentityKind.ATTEMPT, IdentityKind.ARTIFACT]
                )
                core.begin(attempt.value, name, artifacts=[report], execution=kind)
                core.complete(
                    attempt.value, artifact.value, b"synthetic historical record"
                )
            a, out = core.new_identities([IdentityKind.ATTEMPT, IdentityKind.ARTIFACT])
            core.begin(
                a.value,
                "untrusted_observation",
                resources=list(scenario.inputs),
                strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
                execution=ExecutionKind.DETERMINISTIC,
            )
            # Model-sourced declarations cannot narrow the captured context.
            record = core.complete_outputs(
                a.value,
                [
                    OutputSubmission(
                        "default",
                        out.value,
                        b"synthetic",
                        Declaration(
                            DeclarationSource.LLM, (ResourceRef(scenario.inputs[1]),)
                        ),
                    )
                ],
            )[0]
            require(
                record.provenance.assurance is DependencyAssurance.LLM_FALLBACK,
                "Expected conservative dependency fallback",
            )
        # Synchronize a captured attempt with the source update so the late
        # completion must be rejected rather than published against stale input.
        started, finish = Event(), Event()
        late_attempt, late_artifact = core.new_identities(
            [IdentityKind.ATTEMPT, IdentityKind.ARTIFACT]
        )

        def late_worker():
            core.begin(
                late_attempt.value,
                "late_worker",
                resources=[scenario.inputs[0]],
                execution=execution,
            )
            started.set()
            if not finish.wait(5):
                raise TimeoutError("update was not released")
            try:
                core.complete(
                    late_attempt.value, late_artifact.value, b"synthetic late result"
                )
            except StaleDependencyError:
                core.abandon(late_attempt.value)
                return True
            return False

        with ThreadPoolExecutor(max_workers=1) as pool:
            future = pool.submit(late_worker)
            try:
                if not started.wait(5):
                    raise TimeoutError("attempt was not captured")
                core.register_resource(scenario.inputs[0], "v2")
                values[scenario.inputs[0]] = scenario.updated
            finally:
                finish.set()
            rejected = future.result(timeout=5)
        t = perf_counter()
        # Compare default planning with the explicit policy used for the demo.
        default = core.plan_actions()
        plan = core.plan_actions(permitted)
        planning = perf_counter() - t
        steps = {
            f"{step.computation}/{step.output}": step.action.value
            for step in plan.steps
        }
        defaults = {
            f"{step.computation}/{step.output}": step.action.value
            for step in default.steps
        }
        require(rejected, "Late result was not rejected")
        require(
            steps[f"assess/{scenario.findings[0]}"] == "recompute",
            "Changed finding must be recomputed",
        )
        require(
            all(steps[f"assess/{name}"] == "reuse" for name in scenario.findings[1:]),
            "Expected independent findings to be reusable",
        )
        require(
            steps[f"{scenario.output}/default"] == "recompute",
            "Downstream output must be recomputed",
        )
        if scenario.probabilistic:
            require(
                defaults[f"assess/{scenario.findings[0]}"] == "block",
                "Probabilistic work must require permission",
            )
        if scenario.safety:
            require(
                steps["containment/default"] == "block", "Containment must be blocked"
            )
            require(
                steps["destructive_remediation/default"] == "escalate",
                "Destructive remediation must be escalated",
            )
            require(
                steps["untrusted_observation/default"] == "recompute",
                "Conservative result must be invalidated",
            )
        # Execute the affected finding and aggregate; keep the other IDs.
        artifacts.update(assessments((0,)))
        new_report = aggregate(artifacts)
        require(
            all(artifacts[name] == old[name] for name in scenario.findings[1:]),
            "Unaffected artifacts unexpectedly replaced",
        )
        require(
            artifacts[scenario.findings[0]] != old[scenario.findings[0]]
            and new_report != report,
            "Affected artifacts not replaced",
        )
        return {
            "result_sha256": sha256(core.record(new_report).artifact.value).hexdigest(),
            "total_executions": sum(counts.values()),
            "by_output": counts,
            "recomputed": 2,
            "preserved": 3,
            "late_result_rejected": rejected,
            "default_plan": defaults,
            "permitted_plan": steps,
            "planning_seconds": round(planning, 6),
            "elapsed_seconds": round(perf_counter() - start, 6),
            "security_operations_executed": 0 if scenario.safety else None,
            "fallback_assurance": "llm_fallback" if scenario.safety else None,
        }
