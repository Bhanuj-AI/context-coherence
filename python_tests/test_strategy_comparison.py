"""Run the complete lending assurance comparison against the installed SDK."""

from __future__ import annotations

import json
from pathlib import Path
import subprocess
import sys
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "examples" / "strategy_comparison.py"


class StrategyComparisonTests(unittest.TestCase):
    def test_base_assurance_and_dispositions(self) -> None:
        completed = subprocess.run(
            [sys.executable, str(SCRIPT), "all"],
            check=True,
            capture_output=True,
            text=True,
        )
        results = {
            entry["case"]: entry["outputs"] for entry in json.loads(completed.stdout)
        }
        self.assertEqual(len(results), 6)
        for case, outputs in results.items():
            with self.subTest(case=case):
                self.assertEqual(
                    outputs["eligibility"]["action_after_status_change"], "recompute"
                )
                self.assertEqual(
                    outputs["credit"]["action_after_status_change"],
                    "reuse" if case == "developer" else "recompute",
                )
        self.assertEqual(results["model"]["credit"]["assurance"], "llm_fallback")
        self.assertEqual(
            results["model"]["credit"]["effective_resources"],
            ["credit-history", "status"],
        )
        self.assertEqual(
            results["missing"]["credit"]["assurance"], "missing_declaration_fallback"
        )
        self.assertEqual(
            results["omission"]["credit"]["assurance"], "observed_omission_fallback"
        )
        self.assertEqual(
            results["omission"]["eligibility"]["assurance"], "developer_declared"
        )
        self.assertEqual(
            results["ordinary-runtime"]["credit"]["assurance"],
            "runtime_observed_fallback",
        )

    def test_reviewed_provider_when_available(self) -> None:
        from co2.runtime import available_provider_implementations

        if not available_provider_implementations():
            self.skipTest("optional expression-provider native build required")
        from co2.integrations.bounded_expression import expression_installation

        try:
            expression_installation()
        except RuntimeError:
            self.skipTest("optional expression-provider native build required")
        completed = subprocess.run(
            [sys.executable, str(SCRIPT), "scoped-runtime"],
            check=True,
            capture_output=True,
            text=True,
        )
        outputs = json.loads(completed.stdout)[0]["outputs"]
        self.assertEqual(outputs["credit"]["assurance"], "scoped_runtime_enforced")
        self.assertEqual(outputs["credit"]["effective_resources"], ["credit-history"])
        self.assertEqual(outputs["credit"]["action_after_status_change"], "reuse")
        self.assertGreater(outputs["credit"]["mandatory_controls"], 0)


if __name__ == "__main__":
    unittest.main()
