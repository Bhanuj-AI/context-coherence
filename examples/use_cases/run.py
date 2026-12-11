"""Run one credential-free synthetic use case.

Run: python examples/use_cases/run.py loan-assessment (base Co2 SDK).
Other choices appear in --help. The script runs repeat-all and Co2-directed
workflows, checks their final output hashes match, then reports execution counts
and elapsed time. These synthetic timings are not production benchmarks.
"""

import argparse, json
from scenarios import SCENARIOS
from workflow import baseline, coherent


def main():
    """Run both workflows for the selected synthetic scenario and compare output hashes."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenario", choices=SCENARIOS)
    args = parser.parse_args()
    scenario = SCENARIOS[args.scenario]
    # Both runs use the same synthetic inputs and worker. Compare final bytes
    # via their hashes before presenting counts and timings.
    conventional = baseline(scenario)
    co2 = coherent(scenario)
    # A count comparison is meaningful only when both final synthetic outputs match.
    if conventional["result_sha256"] != co2["result_sha256"]:
        raise RuntimeError("baseline and Co2 final outputs differ")
    print(
        json.dumps(
            {
                "scenario": scenario.slug,
                "mode": "deterministic",
                "baseline": conventional,
                "co2": co2,
            },
            indent=2,
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
