"""Run a credential-free synthetic Co2 use case."""

import argparse, json
from scenarios import SCENARIOS
from workflow import baseline, coherent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenario", choices=SCENARIOS)
    args = parser.parse_args()
    scenario = SCENARIOS[args.scenario]
    conventional = baseline(scenario)
    co2 = coherent(scenario)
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
