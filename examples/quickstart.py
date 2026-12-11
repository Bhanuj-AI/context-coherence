"""Selective recomputation and rejection of a late result.

Run from the checkout root: python examples/quickstart.py
Requires the base Co2 SDK. No optional framework or network access is needed.
The host registers two synthetic input versions, publishes independent outputs,
changes status, and follows the resulting plan. The JSON reports two eligibility
and recommendation executions, one credit execution, and late-result rejection.
Co2 tracks versions and plans; this script owns input bytes and runs the work.
"""
from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from threading import Event
import json

from co2 import (
    Coherence, Declaration, DeclarationSource, DependencyStrategy, ExecutionKind,
    IdentityKind, LifecycleConfig, OutputSubmission, PlanAction, ResourceRef,
    StaleDependencyError, UnknownArtifactError,
)


def demonstrate() -> dict[str, object]:
    """Run selective recomputation and a synchronized late-publication check.

    Return execution counts, planned actions, reuse and rejection as a JSON-ready
    dictionary. Source values and version labels are synthetic and host-owned.
    """
    counts = {"eligibility": 0, "credit": 0, "recommendation": 0}
    # Resource bytes remain host-owned and must match the registered versions.
    values = {"status": b"active", "credit-history": b"good"}
    with Coherence(LifecycleConfig.bounded()) as core:
        core.register_resource("status", "active-v1")
        core.register_resource("credit-history", "good-v1")

        # One invocation captures both accessible inputs. Each output contract below
        # identifies the complete subset its synthetic producer actually uses.
        def assess(names: tuple[str, ...]) -> dict[str, str]:
            # Reserve one attempt and a distinct artifact identity per output.
            # These identities belong to this authority and are single-use.
            reservations = core.new_identities([IdentityKind.ATTEMPT] + [IdentityKind.ARTIFACT] * len(names))
            attempt = reservations[0].value
            core.begin(attempt, "assess", resources=["status", "credit-history"],
                       strategy=DependencyStrategy.EXPLICIT_STRUCTURED,
                       execution=ExecutionKind.DETERMINISTIC)
            outputs = []
            for name, reservation in zip(names, reservations[1:], strict=True):
                counts[name] += 1
                source = "status" if name == "eligibility" else "credit-history"
                # Trusted developer assertion: each synthetic calculation uses just this input.
                outputs.append(OutputSubmission(name, reservation.value, values[source],
                    Declaration(DeclarationSource.DEVELOPER, (ResourceRef(source),))))
            # Publish all requested outputs together, then index their immutable IDs.
            # A changed captured input makes the entire completion fail.
            return {r.artifact.output: r.artifact.id for r in core.complete_outputs(attempt, outputs)}

        # The recommendation depends on artifact identities, not just their bytes.
        def recommend(inputs: dict[str, str]) -> str:
            attempt, artifact = core.new_identities([IdentityKind.ATTEMPT, IdentityKind.ARTIFACT])
            core.begin(attempt.value, "recommend", artifacts=list(inputs.values()),
                       execution=ExecutionKind.DETERMINISTIC)
            counts["recommendation"] += 1
            result = b"|".join(core.record(inputs[name]).artifact.value for name in ("eligibility", "credit"))
            core.complete(attempt.value, artifact.value, result)
            return artifact.value

        # Build the initial graph: two independent findings feed one recommendation.
        assessments = assess(("eligibility", "credit"))
        recommend(assessments)
        credit = assessments["credit"]
        core.register_resource("status", "inactive-v2")
        values["status"] = b"inactive"
        # A plan describes dispositions; the host chooses and executes replacements.
        plan = core.plan_actions()
        actions = {f"{s.computation}/{s.output}": s.action.value for s in plan.steps}
        # Status changed; credit retained only credit-history and remains reusable.
        assert next(s.action for s in plan.steps if s.artifact == credit) is PlanAction.REUSE
        stale = next(s for s in plan.steps if s.computation == "recommend")
        assert core.explain_artifact(stale.artifact).causes
        # Explicitly run the affected assessment and its dependent recommendation.
        # Keep the original credit ID so the new recommendation consumes it.
        assessments.update(assess(("eligibility",)))
        replacement = recommend(assessments)
        assert core.record(replacement).artifact.value == b"inactive|good"
        assert assessments["credit"] == credit
        assert all(s.action is PlanAction.REUSE for s in core.plan_actions().steps)

        # Hold a separate attempt in flight while the host changes its input.
        # Completion must reject the captured, now-stale snapshot atomically.
        started, finish = Event(), Event()
        attempt, artifact = core.new_identities([IdentityKind.ATTEMPT, IdentityKind.ARTIFACT])

        def delayed() -> bool:
            core.begin(attempt.value, "delayed", resources=["status"],
                       execution=ExecutionKind.DETERMINISTIC)
            started.set()
            if not finish.wait(5):
                raise TimeoutError("host did not release synthetic computation")
            try:
                core.complete(attempt.value, artifact.value, b"late result")
            except StaleDependencyError:
                core.abandon(attempt.value)  # fencing is separate from external cancellation
                return True
            return False

        with ThreadPoolExecutor(max_workers=1) as pool:
            future = pool.submit(delayed)
            try:
                assert started.wait(5)
                core.register_resource("status", "active-v3")
            finally:
                finish.set()
            rejected = future.result(timeout=5)
        assert rejected
        # A failed completion must leave no partially published late artifact.
        try:
            core.record(artifact.value)
        except UnknownArtifactError:
            pass
        else:
            raise AssertionError("stale publication must not create an artifact")
        core.collect()
        assert counts == {"eligibility": 2, "credit": 1, "recommendation": 2}
        return {"executions": counts, "actions_after_update": actions,
                "credit_reused": True, "late_result_rejected": rejected}


if __name__ == "__main__":
    print(json.dumps(demonstrate(), indent=2, sort_keys=True))
