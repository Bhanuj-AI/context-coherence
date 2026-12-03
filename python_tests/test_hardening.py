"""Public SDK safety contracts; native tests cover the deep isolated lifecycle."""
from dataclasses import FrozenInstanceError
import unittest

from co2 import (Coherence, ExecutionKind, ExplanationBudget,
                 ExplanationBudgetExceededError, Co2Error)
from examples.quickstart import demonstrate


class HardeningTests(unittest.TestCase):
    def test_executable_quickstart(self) -> None:
        result = demonstrate()
        self.assertEqual(result["executions"], {"eligibility": 2, "credit": 1, "recommendation": 2})
        self.assertTrue(result["late_result_rejected"])

    def test_budget_validation_immutability_and_exception(self) -> None:
        budget = ExplanationBudget(0)
        with self.assertRaises(FrozenInstanceError):
            setattr(budget, "max_bytes", 1)
        with Coherence() as c:
            c.register_resource("r", "1")
            c.begin("a", "c", resources=["r"], execution=ExecutionKind.DETERMINISTIC)
            c.complete("a", "out", b"opaque\x00\xff")
            self.assertEqual(c.plan(budget=budget).steps[0].causes, ())
            c.register_resource("r", "2")
            with self.assertRaises(ExplanationBudgetExceededError) as caught:
                c.plan(budget=budget)
            self.assertIsInstance(caught.exception, Co2Error)
            self.assertIn("plan_actions", str(caught.exception))
            self.assertTrue(c.plan_actions().steps)
            self.assertTrue(c.explain_artifact("out", budget=ExplanationBudget(4096)).causes)
            for invalid in [-1, 1 << 64, True, "16"]:
                with self.assertRaises(ValueError):
                    c.plan(budget=ExplanationBudget(invalid))  # type: ignore[arg-type]
            with self.assertRaises(TypeError):
                c.plan(budget=16)  # type: ignore[arg-type]

    def test_default_rejects_expanding_routes_before_python_conversion(self) -> None:
        with Coherence() as c:
            c.register_resource("r", "1")
            previous: list[str] = []
            for level in range(80):
                current = []
                for side in range(2):
                    name = f"{level}-{side}"
                    c.begin(name, name, resources=["r"] if level == 0 else [],
                            artifacts=previous, execution=ExecutionKind.DETERMINISTIC)
                    c.complete(name, name, b"same")
                    current.append(name)
                previous = current
            c.register_resource("r", "2")
            self.assertEqual(len(c.plan_actions().steps), 160)
            with self.assertRaises(ExplanationBudgetExceededError):
                c.plan()
            with self.assertRaises(ExplanationBudgetExceededError):
                c.explain_artifact(previous[0], budget=ExplanationBudget((1 << 64) - 1))
