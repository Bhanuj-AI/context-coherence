# 05 — Operate

[Explore documentation](README.md) · Previous: [04 — Build](examples.md) · Next: [06 — Reference](reference.md)

## Results Time-to-Live (TTL)

A short-lived lending demonstration can discard its authority at process exit. A long-running agent needs to manage history and unfinished work. An application that must inspect committed records after a process interruption may need durable storage.

| Need | Choose | Operational cost |
| --- | --- | --- |
| One live process, no restart history | `Coherence()` in memory | Default history is unlimited; the host owns instance lifetime. |
| A fixed workflow running repeatedly | `Coherence(LifecycleConfig.bounded())` | Issued identities, explicit collection and capacity monitoring. |
| Supported single-owner process recovery | A native persistence build with `create_durable` / `open_durable` | Qualified storage, exclusive ownership, disk headroom and reconciliation on every reopen. |

Memory and durable modes use the same coherence rules. Choose storage from the [validated matrix](capabilities.md), not from the mere presence of a compiled flag. A Python extra cannot activate a missing native feature. Installation changes require an [explicit variant upgrade](installation.md#pin-feature-builds--upgrade).

## Failures handling

| Scenario | Safe response | Responsibility that remains outside Co2 |
| --- | --- | --- |
| Status changes while eligibility runs | Treat `StaleDependencyError` as rejected publication; abandon direct-SDK work if it will not complete, capture new inputs and use new identities when eligible. | Cancel/clean up external work separately. |
| An adapter callback or inference fails | No artifact is published for that failure; adapters abandon their captured attempts and burn unused issued IDs. | Retry only known transient failures with fresh context; handle framework state separately. |
| A graph state update fails after Co2 publishes | Reconcile the actual committed artifact and host mapping. | Co2 and framework checkpoints are not one transaction; do not blindly replay. |
| Retained state fills a capacity | Collect eligible history, drop caller-held copies, and evaluate configuration/headroom before retrying. | Current or required historical roots cannot be evicted to satisfy a cap. |
| A detailed plan exceeds its budget | Use `plan_actions()` or explain one current artifact; raise the budget only with deliberate headroom. | The budget is not an RSS quota. |
| Durable mutation confirms rollback | Handle `StorageRolledBackError` or `StorageCapacityError`; prior authority state remains usable. | Domain eligibility and external-effect retry safety still require separate checks. |
| Publication acknowledgement is missing or outcome is uncertain | Stop normal use of a faulted authority, close it and recover a new instance; inspect labelled history. | Missing history is not proof of nonpublication or nonexecution. |
| Reopened sources or providers are unconfirmed | Reconcile every source and re-enroll reviewed providers or explicitly revoke them. | Stored metadata is not fresh source truth or live provider trust. |
| A stale approval or funding record appears | Route `REVALIDATE`, `BLOCK` or `ESCALATE` for explicit handling. | Human decisions and external financial outcomes are never automatically repeated. |

The [error reference](api-reference.md#handle-exceptions) lists typed exceptions. An exception alone does not establish safe retry. Ordinary SDK completion errors leave the invocation pending; direct SDK consumers must decide to keep, correct or abandon it. Native evidence-required failures have different terminal rules in the [admission contract](atomic-evidence-admission.md).

## Manage long-running memory

Use [bounded lifecycle configuration](lifecycle-management.md) for known graph sizes. Reserve identities with `new_identities`, discard unused reservations, abandon unfinished attempts and call `collect()` at explicit application boundaries. Collection retains current artifacts, pending full snapshots and their required transitive history. It is synchronous and serialized with mutations; no background collector or scheduler is supplied.

Track `lifecycle_statistics()` alongside application process RSS. `logical_payload_bytes` and engine diagnostics measure selected logical state, not exact heap use. Caller-held records, model clients, framework histories, native compilation and temporary serialization allocations need separate limits and headroom. Adding unbounded resource/computation names eventually reaches bounded safety metadata caps even when artifacts are collected.

ADK adds `collect_sessions` at quiescent boundaries and optional session/version/byte caps. Other framework checkpoints and sessions remain host-owned. Dropping Core history cannot release caller copies or external histories.

## Process interruption recovery

```mermaid
flowchart TD
    O[Open owned durable store] --> V[Validate and reconstruct committed state]
    V --> F[Fence unfinished work and advance boot]
    F --> R[Reconcile each source and provider decision]
    R --> Q{All decisions complete?}
    Q -->|No| W[Keep planning and publication blocked]
    W --> R
    Q -->|Yes| H[Host inspects plan and chooses new work]
```

Recovery retains a stable authority namespace and generation/replay floors, while burning outstanding reservations and abandoning unfinished attempts. A source reconciliation advances its generation even when its version label is unchanged. Another reopen requires all confirmations again. The [durable guide](durable-authorities.md) defines ownership, readiness, schemas and fault handling precisely.

Durable process recovery is distinct from physical power-loss safety, external execution guarantees and framework checkpoint recovery. EBS-backed ext4 qualification covers the documented process-recovery boundary; it does not establish EBS service availability, physical-local storage, power-loss behavior or snapshot/clone lineage safety.

## Provision and upgrade

Use one cooperating authority owner and one linked implementation per process. Keep store paths and parent directories private, SQLite temporary storage on qualified filesystems, and enough space for candidate images, rollback journals and explicit compaction. Co2 does not provision mounts or operate sandbox/cloud infrastructure. Containers alone do not qualify storage. Network/synchronized storage, stale backup rollback and cloned live authorities are unsupported.

Stop application processes and close authorities before replacing a native extension. Install the exact variant into a clean environment, verify compiled capabilities, restart and reconcile. Do not hot-reload native variants. `compact()` is explicit physical maintenance; logical collection does not shrink files, securely erase data or impose a disk quota.

## Observe and troubleshoot

Record safe correlation IDs, source versions, selected native variant, authority readiness, plan dispositions/reasons, rejection counts and collection/storage statistics. Avoid logging credentials, sensitive prompts, artifact payloads or raw provider errors. Persisted artifacts and snapshots may contain sensitive data; access control, encryption, retention policy and secure disposal are deployment responsibilities.

When reuse looks unexpected, compare the captured invocation, effective provenance and latest resource/artifact versions. When an artifact is stale, inspect its targeted causes. When no output appears, distinguish failed publication, collected history and unknown external outcome. Do not turn missing evidence into replay permission.

Co2 provides SDK diagnostics rather than a monitoring service. See [supported deployments](capabilities.md), [limitations](known-limitations.md), [security policy](../SECURITY.md) and [performance/headroom guidance](performance.md).
