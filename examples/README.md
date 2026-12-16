# Python Examples

These examples use synthetic inputs to show how a host application records context, publishes artifacts, inspects plans and decides what to run. Co2 does not fetch source values, schedule work, validate model output, or authorize external actions. The host must provide truthful versions, complete accessible inputs, correct trusted declarations and any required authorization.

## Start Here

From the repository root, create and activate a Python environment and install Co2 using the [installation guide](../docs/installation.md). A compatible base wheel is enough for the first three commands; framework examples need the corresponding optional extra. Python extras cannot add native features missing from a wheel.

```sh
python examples/quickstart.py
python examples/strategy_comparison.py all
python examples/lending.py
```

1. `quickstart.py` publishes independent eligibility and credit outputs, changes status, follows the plan and rejects a late result. Its JSON reports execution counts and whether credit was reused.
2. `strategy_comparison.py` runs the same scenario across six selection/assurance paths. Each result reports retained resources and the action after status changes. Its optional `scoped-runtime` case requires an expression-provider native build.
3. `lending.py` adds a probabilistic recommendation and synthetic historical approval/funding. Compare the printed dispositions; no human is contacted and no funds move.

Each file has a runnable command, prerequisites and expected behavior in its opening docstring. For example, inspect a file directly or run `python examples/strategy_comparison.py --help`.

## Explore Further

| Goal | Example | Prerequisite | What to look for |
| --- | --- | --- | --- |
| Integrate graph routing | `langgraph_lending.py` | `langgraph` extra | Strict: eligibility/recommendation twice, credit once. Source `--equivalence`: recommendation once, strict report twice, explicit witness reconciliation. |
| Integrate agent frameworks | `openai_agents_lending.py`, `google_adk_lending.py`, `claude_agents_lending.py` | Respective framework extra | Mock by default; explicit `--live` requests an external provider and requires credentials. Claude mock replaces its SDK execution boundary. |
| Compare model workflows | `llm_lending.py` | `llm-example` extra | `--provider mock` is local; `--provider openai` is an explicit live request. |
| Test durable restart | `durable_restart.py` | Persistence-enabled native build | Planning waits for host source reconciliation after reopen. |
| Explore reviewed providers | `provider_substitution.py`, `wasmtime_selective.py` | Corresponding native provider features and Wasmtime Python package | Consumed inputs and mandatory controls determine later invalidation; all captured inputs must still pass admission. |
| Inspect lifecycle | `lifecycle_workload.py` | Expression-provider native build | Logical retention and whole-process RSS are different measurements. |
| Compare application scenarios | `use_cases/run.py loan-assessment` | Base SDK | Output hashes, execution counts and synthetic timings for repeat-all versus Co2-directed runs. |
| Run live scenario | `use_cases/live.py loan-assessment --live` | Backend dependencies and credentials | Synthetic prompts are sent to a provider and may incur charges; tools and external actions are disabled. |

Use `python examples/use_cases/run.py --help` for scenario choices. Measurements depend on the workload and environment; they are not a production performance guarantee. Consult [Build](../docs/examples.md), [installation](../docs/installation.md) and the framework/provider guides for setup and operational boundaries.

## Reuse Equal Values

`python examples/lending.py --equivalence` extends the synthetic lending workflow with
trusted ExactBytes and ArtifactVersion inputs. It prints actual execution counts,
continuity support, mandatory-control rejection, human revalidation and funding
escalation. The original three-strategy demonstration remains the default invocation.

For optional durable recovery, build the source SDK with the `persistence` native
feature, create an owner-controlled directory (`mkdir -m 700 ./owned-state`), and run
`python examples/lending.py --durable ./owned-state/authority.db` with a fresh path.
It also demonstrates witness collection and explicit readiness; no automatic replay
or real financial action occurs. See [SDK contracts](../docs/python-sdk.md#configure-dependency-equivalence).
