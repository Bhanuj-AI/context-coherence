"""Compare dependency assurance using the same synthetic lending inputs.

Run: python examples/strategy_comparison.py all (base Co2 SDK).
Each case captures status and credit history, publishes two synthetic outputs,
then changes status. JSON identifies each output's assurance, retained resources,
and planned disposition. Among these cases, only the trusted declaration preserves credit.
Run the optional scoped-runtime case with a native expression-provider build.
No model, financial operation, or network request is made. A declaration is a
host completeness assertion, not proof that arbitrary code used only those inputs.
"""

from __future__ import annotations

import argparse
import json

from co2 import ( # type: ignore
    Coherence,
    Declaration,
    DeclarationSource,
    DependencyAssurance,
    DependencyStrategy,
    ExecutionKind,
    OutputSubmission,
    PlanAction,
    ResourceDependency,
    ResourceRef,
)

STATUS = "status"
CREDIT = "credit-history"
DATA_INPUTS = (STATUS, CREDIT)


def ordinary(case: str) -> dict:
    """Publish two deterministic outputs, then change status after publication."""
    # Several cases use the same public strategy but produce different assurance
    # depending on who declared dependencies and which reads were observed.
    strategy = {
        "invocation": DependencyStrategy.INVOCATION_LEVEL,
        "developer": DependencyStrategy.EXPLICIT_STRUCTURED,
        "model": DependencyStrategy.EXPLICIT_STRUCTURED,
        "missing": DependencyStrategy.EXPLICIT_STRUCTURED,
        "omission": DependencyStrategy.EXPLICIT_STRUCTURED,
        "ordinary-runtime": DependencyStrategy.RUNTIME_ENFORCED,
    }[case]
    with Coherence() as core:
        for resource in DATA_INPUTS:
            core.register_resource(resource, "v1")
        # begin captures the full accessible input snapshot for publication.
        core.begin(
            "assessment-1",
            "assessment",
            resources=DATA_INPUTS,
            strategy=strategy,
            execution=ExecutionKind.DETERMINISTIC,
        )
        if case in ("omission", "ordinary-runtime"):
            # ScopedContext records the status read for the whole invocation.
            # In the omission case, credit's declaration leaves that read out.
            core.context("assessment-1").resource(STATUS)
        source = (
            DeclarationSource.LLM if case == "model" else DeclarationSource.DEVELOPER
        )

        # Only developer-sourced declarations can narrow captured dependencies;
        # model-sourced or absent declarations conservatively retain the snapshot.
        def declaration(resource: str) -> Declaration | None:
            if case in ("invocation", "missing", "ordinary-runtime"):
                return None
            return Declaration(source, (ResourceRef(resource),))

        # Atomic completion records each output and its selected provenance.
        records = core.complete_outputs(
            "assessment-1",
            [
                OutputSubmission(
                    "eligibility", "eligibility-1", b"1", declaration(STATUS)
                ),
                OutputSubmission("credit", "credit-1", b"7", declaration(CREDIT)),
            ],
        )
        # Update after publication so the plan tests later invalidation.
        core.register_resource(STATUS, "v2")
        steps = {step.output: step for step in core.plan_actions().steps}
        # Verify provenance, not just the requested strategy or final action.
        expected = {
            "invocation": (
                DependencyAssurance.INVOCATION_LEVEL,
                DependencyAssurance.INVOCATION_LEVEL,
            ),
            "developer": (
                DependencyAssurance.DEVELOPER_DECLARED,
                DependencyAssurance.DEVELOPER_DECLARED,
            ),
            "model": (
                DependencyAssurance.LLM_FALLBACK,
                DependencyAssurance.LLM_FALLBACK,
            ),
            "missing": (
                DependencyAssurance.MISSING_DECLARATION_FALLBACK,
                DependencyAssurance.MISSING_DECLARATION_FALLBACK,
            ),
            "omission": (
                DependencyAssurance.DEVELOPER_DECLARED,
                DependencyAssurance.OBSERVED_OMISSION_FALLBACK,
            ),
            "ordinary-runtime": (
                DependencyAssurance.RUNTIME_OBSERVED_FALLBACK,
                DependencyAssurance.RUNTIME_OBSERVED_FALLBACK,
            ),
        }[case]
        if tuple(record.provenance.assurance for record in records) != expected:
            raise RuntimeError(
                "Unexpected assurance; stop and inspect the SDK contract"
            )
        if steps["eligibility"].action is not PlanAction.RECOMPUTE:
            raise RuntimeError("Changed status must invalidate eligibility")
        # The observed-omission case invalidates credit too: the invocation
        # observed status but that output declaration excluded the observed read.
        credit_action = (
            PlanAction.REUSE if case == "developer" else PlanAction.RECOMPUTE
        )
        if steps["credit"].action is not credit_action:
            raise RuntimeError("Unexpected credit disposition")
        return {
            "case": case,
            "outputs": {
                record.artifact.output: {
                    "assurance": record.provenance.assurance.value,
                    "effective_resources": sorted(
                        dep.observation.resource
                        for dep in record.provenance.effective
                        if isinstance(dep, ResourceDependency)
                    ),
                    "action_after_status_change": steps[
                        record.artifact.output
                    ].action.value,
                }
                for record in records
            },
        }


def scoped() -> dict:
    """Run independent bounded expressions through the reviewed native provider."""
    from co2.integrations.bounded_expression import PROFILE, expression_installation # type: ignore
    from co2.runtime import ProviderAuthority, ResourceSnapshot # type: ignore

    with Coherence() as core:
        # Enrollment is a trust decision by the authority owner, not a property
        # that arbitrary Python observations can establish.
        admin = ProviderAuthority(core)
        provider = admin.enroll(
            expression_installation(),
            "lending-rules",
            configuration_version="v1",
            profiles=[PROFILE],
        )
        for resource in DATA_INPUTS:
            core.register_resource(resource, "v1")
        # The source owner supplies bytes matching its registered v1 versions.
        inputs = [
            ResourceSnapshot(STATUS, "v1", b"1"),
            ResourceSnapshot(CREDIT, "v1", b"7"),
        ]
        records = {}
        # Each reviewed computation sees both grants but reads only its own input.
        for name, program in (("eligibility", b"(read 0)"), ("credit", b"(read 1)")):
            prepared = provider.prepare(
                name, program, profile=PROFILE, resources=inputs
            )
            # The provider executes; the authority validates and admits evidence.
            records[name] = admin.admit(prepared, provider.execute(prepared))
        # Update after publication so the plan tests later invalidation.
        core.register_resource(STATUS, "v2")
        steps = {step.computation: step for step in core.plan_actions().steps}
        # Admitted evidence supports selective retention; mandatory controls
        # are recorded as dependencies even though they are not data inputs.
        if any(
            record.provenance.assurance
            is not DependencyAssurance.SCOPED_RUNTIME_ENFORCED
            for record in records.values()
        ):
            raise RuntimeError("Provider admission did not establish scoped assurance")
        if (
            steps["eligibility"].action is not PlanAction.RECOMPUTE
            or steps["credit"].action is not PlanAction.REUSE
        ):
            raise RuntimeError("Unexpected provider disposition")
        return {
            "case": "scoped-runtime",
            "outputs": {
                name: {
                    "assurance": record.provenance.assurance.value,
                    "effective_resources": sorted(
                        dep.observation.resource
                        for dep in record.provenance.effective
                        if isinstance(dep, ResourceDependency)
                        and dep.observation.resource in DATA_INPUTS
                    ),
                    "mandatory_controls": len(record.provenance.evidence.mandatory),
                    "action_after_status_change": steps[name].action.value,
                }
                for name, record in records.items()
            },
        }


CASES = ("invocation", "developer", "model", "missing", "omission", "ordinary-runtime")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "case", choices=(*CASES, "all", "scoped-runtime"), default="all", nargs="?"
    )
    args = parser.parse_args()
    result = (
        [ordinary(case) for case in CASES]
        if args.case == "all"
        else [scoped() if args.case == "scoped-runtime" else ordinary(args.case)]
    )
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
