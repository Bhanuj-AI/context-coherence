"""End-to-end checks for the published SDK and deterministic examples."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples" / "use_cases"))
from scenarios import SCENARIOS  # type: ignore[import-not-found]
from workflow import baseline, coherent  # type: ignore[import-not-found]


class UseCaseTests(unittest.TestCase):
    def test_equivalent_results_and_selective_plans(self) -> None:
        for scenario in SCENARIOS.values():
            with self.subTest(scenario=scenario.slug):
                full, selective = baseline(scenario), coherent(scenario)
                self.assertEqual(full["result_sha256"], selective["result_sha256"])
                self.assertEqual(full["total_executions"], 10)
                self.assertEqual(selective["total_executions"], 7)
                self.assertEqual(selective["preserved"], 3)
                self.assertTrue(selective["late_result_rejected"])
                for finding in scenario.findings[1:]:
                    self.assertEqual(
                        selective["permitted_plan"][f"assess/{finding}"], "reuse"
                    )
                self.assertEqual(
                    selective["permitted_plan"][f"{scenario.output}/default"],
                    "recompute",
                )

    def test_probabilistic_policy_and_security_are_explicit(self) -> None:
        research = coherent(SCENARIOS["evolving-evidence"])
        self.assertEqual(research["default_plan"]["assess/finding_a"], "block")
        self.assertEqual(research["permitted_plan"]["assess/finding_a"], "recompute")
        security = coherent(SCENARIOS["incident-investigation"])
        self.assertEqual(security["fallback_assurance"], "llm_fallback")
        self.assertEqual(security["permitted_plan"]["containment/default"], "block")
        self.assertEqual(
            security["permitted_plan"]["destructive_remediation/default"], "escalate"
        )
        self.assertEqual(security["security_operations_executed"], 0)


class LiveOrchestrationTests(unittest.IsolatedAsyncioTestCase):
    async def test_framework_modes_route_and_reject_late_results(self) -> None:
        from unittest.mock import patch
        import live  # type: ignore[import-not-found]

        class FakeProvider:
            def __init__(self, framework: str, model: str) -> None:
                self.framework = framework
                self.model = model
                self.calls = 0
                self.input_tokens = 0
                self.output_tokens = 0
                self.usage_available = False
                self.provider_cost_usd = None

            async def execute(self, task: str, data: str) -> bytes:
                import asyncio

                self.calls += 1
                await asyncio.sleep(0)
                return f"{task}:{data}".encode()

            async def close(self) -> None:
                pass

        for slug, framework in live.BACKENDS.items():
            with self.subTest(scenario=slug), patch.object(
                live, "Provider", FakeProvider
            ), patch.object(live, "version", return_value="test-version"):
                report = await live.run(slug, "test-model")
                self.assertEqual(report["framework"], framework)
                self.assertEqual(report["calls"], 8)
                self.assertEqual(report["preserved_outputs"], 3)
                self.assertTrue(report["late_result_rejected"])
                self.assertTrue(report["aggregate_replaced"])


if __name__ == "__main__":
    unittest.main()
