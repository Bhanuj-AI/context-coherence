from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from copy import copy, deepcopy
from dataclasses import FrozenInstanceError
import gc
import threading
import unittest
import weakref

import co2


def produce(core: co2.Coherence, attempt: str, computation: str, *, resources: tuple[str, ...] = (), artifacts: tuple[str, ...] = (), kind: co2.ExecutionKind = co2.ExecutionKind.DETERMINISTIC, value: bytes = b"value") -> co2.ComputationRecord:
    core.begin(attempt, computation, resources=resources, artifacts=artifacts, execution=kind)
    return core.complete(attempt, f"{attempt}-out", value)


def step(core: co2.Coherence, computation: str, policy: co2.PlanPolicy = co2.PlanPolicy()) -> co2.PlanStep:
    return next(s for s in core.plan(policy).steps if s.computation == computation)


class SDKTest(unittest.TestCase):
    def test_resource_lifecycle_and_binary_record(self) -> None:
        core = co2.Coherence()
        self.assertEqual(core.register_resource("r", "1"), co2.VersionChange.REGISTERED)
        self.assertEqual(core.register_resource("r", "1"), co2.VersionChange.UNCHANGED)
        invocation = core.begin("a", "x", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
        self.assertEqual(invocation.dependencies, (co2.ResourceDependency(co2.Observation("r", "1", 1)),))
        record = core.complete("a", "o", b"\x00\xff")
        self.assertEqual(record, core.record("o"))
        self.assertEqual(record.artifact.value, b"\x00\xff")
        self.assertEqual(core.artifact_status("o"), co2.CurrentArtifactStatus(co2.ContextValidity.VALID))
        with self.assertRaises(FrozenInstanceError):
            record.artifact.value = b"mutate"  # type: ignore[misc]
        self.assertEqual(core.register_resource("r", "2"), co2.VersionChange.CHANGED)
        self.assertEqual(core.artifact_status("o"), co2.CurrentArtifactStatus(co2.ContextValidity.STALE))

    def test_direct_transitive_invalidation_and_independent_branch(self) -> None:
        core = co2.Coherence()
        core.register_resource("status", "1"); core.register_resource("credit", "1")
        produce(core, "a", "eligibility", resources=("status",))
        produce(core, "b", "credit", resources=("credit",))
        produce(core, "c", "recommendation", artifacts=("a-out", "b-out"))
        core.register_resource("status", "2")
        self.assertEqual(step(core, "eligibility").action, co2.PlanAction.RECOMPUTE)
        self.assertEqual(step(core, "credit").action, co2.PlanAction.REUSE)
        rec = step(core, "recommendation")
        self.assertEqual(rec.action, co2.PlanAction.RECOMPUTE)
        self.assertEqual(rec.causes[0].artifact_path, ("c-out", "a-out"))
        self.assertIsInstance(rec.causes[0].reason, co2.ResourceChanged)
        cause = rec.causes[0].reason
        assert isinstance(cause, co2.ResourceChanged)
        self.assertEqual((cause.observed.version, cause.current.version), ("1", "2"))

    def test_structured_independent_outputs_and_fallbacks(self) -> None:
        core = co2.Coherence()
        core.register_resource("a", "1"); core.register_resource("b", "1")
        core.begin("t", "multi", resources=["a", "b"], strategy=co2.DependencyStrategy.EXPLICIT_STRUCTURED, execution=co2.ExecutionKind.DETERMINISTIC)
        outputs = [
            co2.OutputSubmission("developer", "d", b"d", co2.Declaration(co2.DeclarationSource.DEVELOPER, (co2.ResourceRef("a"),))),
            co2.OutputSubmission("model", "m", b"m", co2.Declaration(co2.DeclarationSource.LLM, (co2.ResourceRef("a"),))),
            co2.OutputSubmission("missing", "n", b"n"),
        ]
        result = core.complete_outputs("t", outputs)
        self.assertEqual([r.provenance.assurance for r in result], [co2.DependencyAssurance.DEVELOPER_DECLARED, co2.DependencyAssurance.LLM_FALLBACK, co2.DependencyAssurance.MISSING_DECLARATION_FALLBACK])
        core.register_resource("b", "2")
        by_output = {s.output: s.action for s in core.plan().steps}
        self.assertEqual(by_output, {"developer": co2.PlanAction.REUSE, "missing": co2.PlanAction.RECOMPUTE, "model": co2.PlanAction.RECOMPUTE})
        self.assertEqual(result[1].provenance.declaration, outputs[1].declaration)
        self.assertEqual(len(result[1].provenance.effective), 2)

    def test_observed_omissions_and_runtime_fallback(self) -> None:
        core = co2.Coherence()
        core.register_resource("a", "1"); core.register_resource("b", "1")
        core.begin("d", "developer", resources=["a", "b"], strategy=co2.DependencyStrategy.EXPLICIT_STRUCTURED, execution=co2.ExecutionKind.DETERMINISTIC)
        core.context("d").resource("b")
        result = core.complete_outputs("d", [co2.OutputSubmission("o", "d-out", b"x", co2.Declaration(co2.DeclarationSource.DEVELOPER, (co2.ResourceRef("a"),)))])[0]
        self.assertEqual(result.provenance.assurance, co2.DependencyAssurance.OBSERVED_OMISSION_FALLBACK)
        self.assertEqual(result.provenance.observed, (co2.ResourceRef("b"),))
        core.begin("r", "runtime", resources=["a", "b"], artifacts=["d-out"], strategy=co2.DependencyStrategy.RUNTIME_ENFORCED, execution=co2.ExecutionKind.DETERMINISTIC)
        scope = core.context("r")
        self.assertEqual(scope.resource("a").version, "1")
        self.assertEqual(scope.artifact("d-out").value, b"x")
        with self.assertRaises(co2.DependencyNotAccessibleError):
            scope.resource("outside")
        runtime = core.complete("r", "r-out", b"y")
        self.assertEqual(runtime.provenance.assurance, co2.DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
        self.assertEqual(runtime.provenance.observed, (co2.ResourceRef("a"), co2.ArtifactRef("d-out")))
        core.register_resource("b", "2")
        self.assertEqual(step(core, "runtime").action, co2.PlanAction.RECOMPUTE)

    def test_execution_dispositions_and_policy_are_preserved(self) -> None:
        core = co2.Coherence(); core.register_resource("r", "1")
        for name, kind in [("prob", co2.ExecutionKind.PROBABILISTIC_REASONING), ("observation", co2.ExecutionKind.READ_ONLY_OBSERVATION), ("effect", co2.ExecutionKind.SIDE_EFFECTING_OPERATION), ("irreversible", co2.ExecutionKind.IRREVERSIBLE_OPERATION), ("human", co2.ExecutionKind.HUMAN_DECISION)]:
            produce(core, name, name, resources=("r",), kind=kind)
        produce(core, "child", "child", artifacts=("effect-out",))
        self.assertEqual(step(core, "prob").action, co2.PlanAction.REUSE)
        core.register_resource("r", "2")
        expected = {"prob": co2.PlanAction.BLOCK, "observation": co2.PlanAction.REFRESH, "effect": co2.PlanAction.BLOCK, "irreversible": co2.PlanAction.ESCALATE, "human": co2.PlanAction.REVALIDATE, "child": co2.PlanAction.BLOCK}
        for name, action in expected.items():
            self.assertEqual(step(core, name).action, action)
        self.assertEqual(step(core, "prob", co2.PlanPolicy(True)).action, co2.PlanAction.RECOMPUTE)
        child_reason = step(core, "child").reasons[-1]
        self.assertEqual(child_reason.kind, co2.PlanReasonKind.PREREQUISITE_NOT_READY)
        self.assertEqual(child_reason.prerequisite, co2.Prerequisite("effect", "default", "effect-out", co2.PlanAction.BLOCK))
        with self.assertRaises(TypeError):
            core.plan(co2.PlanPolicy(1))  # type: ignore[arg-type]

    def test_unknown_stale_duplicate_and_input_errors(self) -> None:
        core = co2.Coherence()
        with self.assertRaises(co2.EmptyIdentifierError): core.register_resource("", "1")
        with self.assertRaises(co2.UnknownResourceError): core.begin("no", "x", resources=["missing"])
        with self.assertRaises(co2.UnknownArtifactError): core.record("missing")
        with self.assertRaises(co2.UnknownAttemptError): core.complete("missing", "out", b"")
        core.register_resource("r", "1")
        core.begin("a", "x", resources=["r"])
        with self.assertRaises(co2.DuplicateAttemptError): core.begin("a", "x")
        self.assertEqual(core.complete("a", "out", b"").invocation.execution, co2.ExecutionKind.UNKNOWN)
        self.assertEqual(step(core, "x").action, co2.PlanAction.BLOCK)
        with self.assertRaises(co2.DuplicateAttemptError): core.complete("a", "out2", b"")
        with self.assertRaises(co2.ExecutionClassificationMismatchError): core.begin("a2", "x", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
        core.begin("late", "y", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
        core.register_resource("r", "2")
        with self.assertRaises(co2.StaleDependencyError): core.complete("late", "late-out", b"")
        with self.assertRaises(TypeError): core.begin("b", "z", resources="r")
        with self.assertRaises(TypeError): core.begin("b", "z", execution="deterministic")  # type: ignore[arg-type]
        with self.assertRaises(TypeError): core.complete("late", "x", [1, 2])  # type: ignore[arg-type]

    def test_invalid_structured_output_is_atomic(self) -> None:
        core = co2.Coherence(); core.register_resource("r", "1")
        core.begin("a", "x", resources=["r"], strategy=co2.DependencyStrategy.EXPLICIT_STRUCTURED, execution=co2.ExecutionKind.DETERMINISTIC)
        valid = co2.OutputSubmission("a", "a", b"ok", co2.Declaration(co2.DeclarationSource.DEVELOPER, (co2.ResourceRef("r"),)))
        bad = co2.OutputSubmission("b", "b", b"bad", co2.Declaration(co2.DeclarationSource.LLM, (co2.ResourceRef("missing"),)))
        with self.assertRaises(co2.DependencyNotAccessibleError): core.complete_outputs("a", [valid, bad])
        self.assertEqual(core.plan().steps, ())
        with self.assertRaises(TypeError): core.complete_outputs("a", [co2.OutputSubmission("b", "b", b"bad", co2.Declaration(co2.DeclarationSource.DEVELOPER, ("r",)))])  # type: ignore[arg-type]
        self.assertEqual(len(core.complete_outputs("a", [valid])), 1)

    def test_superseded_status_and_cause_conversion(self) -> None:
        core = co2.Coherence(); core.register_resource("r", "1")
        produce(core, "one", "parent", resources=("r",))
        produce(core, "child", "child", artifacts=("one-out",))
        produce(core, "two", "parent", resources=("r",))
        self.assertEqual(core.artifact_status("one-out"), co2.SupersededArtifactStatus("two-out"))
        cause = step(core, "child").causes[0]
        self.assertEqual(cause.reason, co2.ArtifactSuperseded("one-out", "two-out"))
        self.assertEqual(cause.artifact_path, ("child-out", "one-out"))
        self.assertEqual(core.record("one-out").artifact.id, "one-out")

    def test_domain_error_variants_have_distinct_exception_types(self) -> None:
        core = co2.Coherence(); core.register_resource("r", "1")
        with self.assertRaises(co2.DuplicateDependencyError):
            core.begin("bad", "bad", resources=["r", "r"])
        core.begin("a", "x", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
        core.begin("b", "x", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
        with self.assertRaises(co2.NoOutputsError): core.complete_outputs("a", [])
        with self.assertRaises(co2.DuplicateOutputError):
            core.complete_outputs("a", [co2.OutputSubmission("same", "o1", b""), co2.OutputSubmission("same", "o2", b"")])
        with self.assertRaises(co2.UnexpectedDeclarationError):
            core.complete_outputs("a", [co2.OutputSubmission("o", "o", b"", co2.Declaration(co2.DeclarationSource.DEVELOPER, (co2.ResourceRef("r"),)))])
        core.complete("a", "artifact", b"result")
        with self.assertRaises(co2.SupersededAttemptError): core.complete("b", "other", b"")
        with self.assertRaises(co2.CycleError):
            core.begin("self", "x", artifacts=["artifact"], execution=co2.ExecutionKind.DETERMINISTIC)
        core.begin("c", "other", execution=co2.ExecutionKind.DETERMINISTIC)
        with self.assertRaises(co2.DuplicateArtifactError): core.complete("c", "artifact", b"")
        self.assertTrue(issubclass(co2.StaleDependencyError, co2.Co2Error))

    def test_scoped_ownership_survives_parent_collection(self) -> None:
        core = co2.Coherence(); core.register_resource("r", "1")
        core.begin("a", "x", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
        scope = core.context("a")
        weak = weakref.ref(core)
        del core
        gc.collect()
        self.assertIsNone(weak())
        self.assertEqual(scope.resource("r"), co2.Observation("r", "1", 1))
        del scope
        gc.collect()

    def test_shallow_copy_aliases_the_same_authority(self) -> None:
        core = co2.Coherence()
        alias = copy(core)
        core.register_resource("r", "1")
        produce(alias, "a", "x", resources=("r",))
        self.assertEqual(core.record("a-out").artifact.id, "a-out")
        with self.assertRaises(TypeError):
            deepcopy(core)

    def test_independent_instances(self) -> None:
        first, second = co2.Coherence(), co2.Coherence()
        first.register_resource("r", "1"); second.register_resource("r", "other")
        produce(first, "a", "x", resources=("r",))
        self.assertEqual(second.plan().steps, ())
        with self.assertRaises(co2.UnknownArtifactError): second.record("a-out")
        second.register_resource("r", "changed")
        self.assertEqual(step(first, "x").action, co2.PlanAction.REUSE)

    def test_threads_share_atomic_authority(self) -> None:
        for _ in range(100):
            core = co2.Coherence(); core.register_resource("r", "1")
            core.begin("attempt", "x", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
            barrier = threading.Barrier(3)
            def update() -> None:
                barrier.wait(timeout=5); core.register_resource("r", "2")
            def commit() -> str:
                barrier.wait(timeout=5)
                try:
                    core.complete("attempt", "out", b"result")
                    return "accepted"
                except co2.StaleDependencyError:
                    return "stale"
            with ThreadPoolExecutor(max_workers=2) as pool:
                update_future = pool.submit(update); commit_future = pool.submit(commit)
                barrier.wait(timeout=5); update_future.result(timeout=5); result = commit_future.result(timeout=5)
            if result == "accepted":
                self.assertEqual(step(core, "x").action, co2.PlanAction.RECOMPUTE)
            else:
                self.assertEqual(core.plan().steps, ())

    def test_threads_duplicate_commit_has_one_winner(self) -> None:
        core = co2.Coherence(); core.register_resource("r", "1")
        core.begin("a", "x", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
        barrier = threading.Barrier(3)
        def commit(out: str) -> str:
            barrier.wait(timeout=5)
            try:
                core.complete("a", out, b"v"); return "ok"
            except co2.DuplicateAttemptError:
                return "duplicate"
        with ThreadPoolExecutor(max_workers=2) as pool:
            futures = [pool.submit(commit, output) for output in ("one", "two")]
            barrier.wait(timeout=5)
            self.assertCountEqual([f.result(timeout=5) for f in futures], ["ok", "duplicate"])
        self.assertEqual(len(core.plan().steps), 1)


if __name__ == "__main__":
    unittest.main()
