"""Verify a clean installed wheel outside its source tree; no external execution."""
from __future__ import annotations
import argparse
import importlib.metadata
import importlib.util
import json
import hashlib
import zipfile
from pathlib import Path
import tempfile


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wheel", type=Path)
    parser.add_argument("--variant", choices=["base", "persistence", "expression", "wasmtime", "reference", "persistence-expression", "persistence-wasmtime", "persistence-reference"], default="base")
    args = parser.parse_args()
    import co2
    from co2.runtime import available_provider_implementations
    root = Path(__file__).resolve().parents[1]
    assert not Path(co2.__file__).resolve().is_relative_to(root), "install a wheel into a clean environment, outside the source tree"
    version = importlib.metadata.version("context-coherence")
    if args.variant == "base":
        assert "+" not in version
    else:
        assert version.endswith("+native." + args.variant.replace("-", "."))
    persistence = args.variant.startswith("persistence")
    assert co2.persistence_available() == persistence
    expected = set()
    if "expression" in args.variant or "reference" in args.variant:
        expected.add("co2.bounded-expression")
    if "wasmtime" in args.variant or "reference" in args.variant:
        expected.add("co2.wasmtime-reference")
    assert set(available_provider_implementations()) == expected
    for package in ["langgraph", "agents", "google.adk", "claude_agent_sdk"]:
        try:
            spec = importlib.util.find_spec(package)
        except ModuleNotFoundError:
            spec = None
        assert spec is None, f"unexpected framework in clean native SDK environment: {package}"
    if "co2.wasmtime-reference" in expected:
        assert importlib.metadata.version("wasmtime") == "51.0.0"
    else:
        assert importlib.util.find_spec("wasmtime") is None
    def exercise(core: co2.Coherence) -> None:
        core.register_resource("r", "1")
        attempt, artifact = core.new_identities([co2.IdentityKind.ATTEMPT, co2.IdentityKind.ARTIFACT])
        core.begin(attempt.value, "example", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
        core.complete(attempt.value, artifact.value, b"opaque\x00\xff")
        assert core.record(artifact.value).artifact.value == b"opaque\x00\xff"
        core.register_resource("r", "2")
        assert core.plan_actions().steps[0].action is co2.PlanAction.RECOMPUTE
        try:
            core.plan(budget=co2.ExplanationBudget(0))
        except co2.ExplanationBudgetExceededError:
            pass
        else:
            raise AssertionError("missing typed explanation-budget error")
        core.collect()
    with co2.Coherence(co2.LifecycleConfig.bounded()) as core:
        exercise(core)
    if persistence:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "authority.db"
            with co2.Coherence.create_durable(path, co2.LifecycleConfig.bounded()) as core:
                exercise(core)
            with co2.Coherence.open_durable(path) as core:
                core.reconcile_source("r", "2")
                assert core.plan_actions().steps
    def exercise_equivalence(core: co2.Coherence) -> str:
        core.register_resource("data", "1")
        core.register_mandatory_resource("consumer-code", "1")
        def producer() -> co2.ComputationRecord:
            attempt, artifact = core.new_identities([co2.IdentityKind.ATTEMPT, co2.IdentityKind.ARTIFACT])
            core.begin(attempt.value, "producer", resources=["data"], execution=co2.ExecutionKind.DETERMINISTIC)
            return core.complete(attempt.value, artifact.value, b"same\x00\xff")
        first = producer()
        attempt, artifact = core.new_identities([co2.IdentityKind.ATTEMPT, co2.IdentityKind.ARTIFACT])
        contract = co2.TrustedOutputContract(artifact_inputs=((first.artifact.id, co2.DependencySemantics.EXACT_BYTES),),
            mandatory_controls=("consumer-code",))
        core.begin_contracted(attempt.value, "consumer", resources=["consumer-code"], artifacts=[first.artifact.id],
            contracts=[contract], execution=co2.ExecutionKind.DETERMINISTIC)
        original = core.complete(attempt.value, artifact.value, b"answer")
        strict_attempt, strict_artifact = core.new_identities([co2.IdentityKind.ATTEMPT, co2.IdentityKind.ARTIFACT])
        core.begin(strict_attempt.value, "strict-consumer", artifacts=[first.artifact.id], execution=co2.ExecutionKind.DETERMINISTIC)
        core.complete(strict_attempt.value, strict_artifact.value, b"strict")
        core.register_resource("data", "2")
        replacement = producer()
        assert replacement.artifact.value == first.artifact.value
        assert core.assess_reuse(artifact.value).eligibility.kind is co2.ReuseEligibilityKind.RECONCILIATION_ELIGIBLE
        outcome = core.reconcile_reuse(artifact.value)
        assert outcome.kind is co2.ReconciliationKind.RECONCILED and outcome.witness is not None
        assert core.record(artifact.value) == original
        now = core.current_validity(artifact.value)
        assert now.coordinates.continuity_epoch == 2 and not now.original_snapshot_current
        assert core.continuity_witness(artifact.value, 2) == outcome.witness
        actions = {step.computation: step.action for step in core.plan_actions().steps}
        assert actions["consumer"] is co2.PlanAction.REUSE
        assert actions["strict-consumer"] is co2.PlanAction.RECOMPUTE
        core.collect()
        assert core.continuity_witness(artifact.value, 2) == outcome.witness
        return artifact.value
    with co2.Coherence.with_dependency_equivalence(co2.LifecycleConfig.bounded()) as core:
        exercise_equivalence(core)
    if persistence:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "equivalence.db"
            with co2.Coherence.create_durable_with_dependency_equivalence(path, co2.LifecycleConfig.bounded()) as core:
                artifact = exercise_equivalence(core)
                original, witness = core.record(artifact), core.continuity_witness(artifact, 2)
            with co2.Coherence.open_durable_with_dependency_equivalence(path) as core:
                try:
                    core.plan_actions()
                except co2.RecoveryRequiredError:
                    pass
                else:
                    raise AssertionError("equivalence recovery readiness bypassed")
                core.reconcile_source("data", "2")
                core.reconcile_source("consumer-code", "1")
                core.acknowledge_durable_equivalence_recovery()
                assert core.record(artifact) == original
                assert core.continuity_witness(artifact, 2) == witness
                assert core.current_validity(artifact).coordinates.continuity_epoch == 2
    binding = {}
    if args.wheel:
        from co2 import _native
        installed = hashlib.sha256(Path(_native.__file__).read_bytes()).hexdigest()
        with zipfile.ZipFile(args.wheel) as archive:
            native = next(n for n in archive.namelist() if n.startswith("co2/_native.") and n.endswith((".so", ".pyd")))
            assert installed == hashlib.sha256(archive.read(native)).hexdigest()
        binding = {"artifact_sha256": hashlib.sha256(args.wheel.read_bytes()).hexdigest(), "native_sha256": installed}
    print(json.dumps({**binding, "version": version, "variant": args.variant, "persistence": persistence, "providers": sorted(expected), "installed_outside_source": True, "equivalence": True, "experimental_durable_equivalence": persistence}))


if __name__ == "__main__":
    main()
