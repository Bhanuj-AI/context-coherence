# Incident investigation

## Scenario

Threat intelligence changes while asset, security policy and log findings contribute to an incident report. All inputs and outputs are synthetic. A conservative untrusted declaration falls back to all captured dependencies; containment and destructive remediation remain synthetic historical records.

## Engineering problem

A result can finish after the information it used changed. A host must know which outputs depended on the changed input and must prevent a late result from becoming current. A conventional host can rerun every step or maintain its own dependency graph and version checks. The comparison below uses a complete rerun; a carefully engineered selective baseline is also possible.

## Architecture

```mermaid
flowchart TB
  subgraph baseline["Full recomputation"]
    direction TB
    B0["Incident context<br/>Threat intelligence changed"]
    B1["Threat finding<br/>Run again"]
    B0 --> B1
    B1 --> B5["Incident report<br/>Run again"]
    B2["Asset finding<br/>Run again"]
    B0 --> B2
    B2 --> B5["Incident report<br/>Run again"]
    B3["Policy finding<br/>Run again"]
    B0 --> B3
    B3 --> B5["Incident report<br/>Run again"]
    B4["Log finding<br/>Run again"]
    B0 --> B4
    B4 --> B5["Incident report<br/>Run again"]
  end
  subgraph selective["Dependency-aware plan"]
    direction TB
    C0["Incident context<br/>Threat intelligence changed"]
    C1["Threat finding<br/>Stale"]
    C0 --> C1
    C1 --> C5["Incident report<br/>Stale"]
    C2["Asset finding<br/>Preserved"]
    C0 --> C2
    C2 --> C5["Incident report<br/>Stale"]
    C3["Policy finding<br/>Preserved"]
    C0 --> C3
    C3 --> C5["Incident report<br/>Stale"]
    C4["Log finding<br/>Preserved"]
    C0 --> C4
    C4 --> C5["Incident report<br/>Stale"]
  end
  classDef changed fill:#30251e,stroke:#df966d,color:#f4ede8
  classDef rerun fill:#332027,stroke:#df9aaf,color:#f4edf0
  classDef preserved fill:#1d302c,stroke:#83cabb,color:#e9eeeb
  class B0,C0,C1,C5 changed
  class B1,B2,B3,B4,B5 rerun
  class C2,C3,C4 preserved
```

The application executes work and owns changes. Co2 tracks the registered versions and artifact dependencies, validates publication and returns a plan. It does not run agents, cancel work, discover undeclared dependencies or reverse side effects.

## Setup

Use Python 3.11 or newer and install the released SDK in a fresh environment:

```sh
python -m venv .venv-use-cases
. .venv-use-cases/bin/activate
python -m pip install context-coherence==0.1.0
python examples/use_cases/run.py incident-investigation
```

Run from the root of a checkout containing these examples. No API key or network call is needed after installation. Windows users should activate `.venv-use-cases\Scripts\activate` instead.

## Baseline

[`baseline`](../../examples/use_cases/workflow.py) runs all four assessments and the aggregate once, applies the update and repeats the complete workload. Each run processes identical values to the Co2 path. The baseline is intentionally simple; it is not a claim that every conventional system must rerun all work.

## Add Co2 incrementally

1. Register all four resource versions before taking an attempt snapshot.
2. Begin one assessment attempt with the complete accessible resource set. Submit separate outputs with trusted developer declarations naming the resource each actually uses. The host must declare every influence; a wrong declaration can make reuse unsafe.
3. Begin the aggregate with the four assessment artifacts as dependencies. Complete it only after its inputs are current.
4. Start a separate attempt, wait until its snapshot is captured, then change `threat_intelligence`. A synchronization event, not timing luck, controls the update. Its late publication is rejected.
5. Request a plan. Reuse the three unaffected outputs, rerun `threat_finding` and regenerate `incident_report`. Compare the final artifact digest to the full baseline.

The complete executable implementation is [`workflow.py`](../../examples/use_cases/workflow.py), with synthetic values in [`scenarios.py`](../../examples/use_cases/scenarios.py) and the command-line entry point in [`run.py`](../../examples/use_cases/run.py). Reading those three files together supplies all imports and helpers.

## Observed result

The checked-in [sanitised run](../../examples/use_cases/measurements/incident-investigation.json) records 10 baseline executions and 7 Co2 executions across two cycles, with three preserved outputs, two post-change recomputations and one rejected late publication. Execution totals count the two main cycles; the separately synchronized late-publication probe and security history records are excluded from both counts. Both final artifact hashes agree. These are counts from this small synthetic scenario; Python and Co2 overhead can exceed the cost of the trivial synthetic work. They do not establish a performance advantage, token savings or production guarantees. Timing values vary by run.

## Experiments

Change the initial or updated synthetic values and their corresponding rule in `synthetic_worker`, rerun the command, and observe the plan and final digest. For the research example compare `default_plan` and `permitted_plan`; probabilistic work needs explicit host policy. For incident investigation inspect fallback assurance and blocked/escalated steps: no remediation is executed.

## Production considerations

Version every accessible input, including model configuration, prompts, schema and environment when they can influence the output. Trusted output declarations need review. Model output is non-deterministic even when coherence checks are deterministic. Keep provider calls, scheduling, retries, authorization, audit logs and operational effects under host control. Validate externally sourced data and protect sensitive traces.

## When Co2 may be unnecessary

For a short, inexpensive workflow that always recomputes everything and has no asynchronous publication, a direct implementation may be easier to maintain.

## Troubleshooting

If `co2` cannot be imported, activate the environment and verify `python -m pip show context-coherence`. Run the command from the checkout root. A digest mismatch means baseline and Co2 are no longer executing equivalent inputs or rules; do not accept the comparison. A `StaleDependencyError` on the controlled late attempt is expected and is handled by the example. The deterministic mode does not require provider credentials.

## Live agent execution

This optional mode runs the same synthetic dependency scenario with **Claude Agent SDK** and actual model calls. Four independent assessments are published first, then a report is generated. A controlled late attempt is captured before the input version changes; its completion is rejected. After inspecting the plan, the host allows probabilistic recomputation, preserves three unaffected outputs, recomputes the changed assessment and regenerates the report. Model responses are nondeterministic. The host retains execution and side-effect responsibility.

Install the pinned framework dependencies in the same environment and configure `ANTHROPIC_API_KEY` externally or in an untracked `.env` file:

```sh
python -m pip install "context-coherence[claude-agents]==0.1.0"
python examples/use_cases/live.py incident-investigation --live --env-file .env
```

The live runner is opt-in and limits the workflow to eight model calls. `--model` overrides the default. The provider receives synthetic task data and, for the report, synthetic model-generated assessments. Tools and real actions are not enabled. See the complete [`live.py`](../../examples/use_cases/live.py). The [sanitised observed run](../../examples/use_cases/measurements/live-incident-investigation.json) recorded eight calls, three preserved outputs and rejection of the late result. The provider reported $0.019865 total; token counts were unavailable. Costs depend on provider pricing. This live run does not measure a conventional live baseline, and its outputs are not compared with the deterministic run.
