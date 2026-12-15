# Bound retained state

[05 — Operate](operations.md) · [Configuration and model reference](api-reference.md)

A lending service can keep producing new assessments long after the first request. Without collection, superseded artifacts and unfinished attempts accumulate. Use bounded retention for a known workflow when required history can fit; retain unlimited history only as a deliberate choice. Collection is explicit and may stop new work at capacity when required roots cannot be removed.

This is the single-authority lifecycle contract. Default instances use memory; [durable authorities](durable-authorities.md) persist the same domain transitions. Cleanup is explicit and synchronous. It does not cancel execution, authorize effects or restore checkpoints.

## Inspect state ownership

Lengths below describe logical owned payload and cardinality, not exact allocator consumption. Let R=resources, C=successful computation IDs, O=output slots, A=retained attempts, H=retained records, X=private provider runs, D=dependencies per snapshot, P=provider IDs, G=grants, B=byte payload, T=broker trace length. Snapshot/provenance clones own their strings and vectors; shared Python references do not necessarily share these individual Rust allocations.

| State | Owner/references | Memory shape | Reclamation and required preservation |
| --- | --- | --- | --- |
| Resource observations and reserved controls | Core; snapshots/engine refer to IDs and generations | O(R), variable identity/version text | Retain the current observation indefinitely within the authority. Forgetting generation permits ABA; capped by max_resources and identifier bytes. No resource-forget API. |
| Latest artifacts/output slots | Core latest pointers, slot generations, engine keys | O(O) | Every current artifact is a root, including stale human/effect records. No implicit deletion of a current slot. |
| Computation generation/classification | Core generation map + latest records | O(C) | Retain to reject competing old attempts and classification changes. New distinct identities eventually hit capacity. |
| Pending ordinary invocation | Core Attempt::Pending; scoped contexts carry authority+attempt ID | O(A*D) plus observed refs | Root every captured artifact, including inputs omitted from effective edges. Abandon explicitly; no timeout/TTL or external cancellation inferred. |
| Pending provider invocation | Core Pending.required + run + immutable grants | O(X*(G*B+T)) | Prepared/running/verified runs are active until admission/failure/abandonment. Full snapshot stays live. |
| Completed attempts | Core terminal marker and begin-order index | O(A) | Removable under retention policy; identity rejection survives independently. Successful records do not require the terminal marker. |
| Failed attempts | Core terminal marker; a private failed run can retain grants/output until collection | O(A)+O(X) | Removable after terminal transition. Original error remains the caller's responsibility; Historical attempt diagnostics do not prove external failure or nonexecution. |
| Abandoned attempts | Core marker; provider run becomes failed under the same mutex | O(A) | No publication thereafter. Marker may be collected; lookup then returns UnknownAttempt rather than an abandonment-specific error. |
| Current/historical artifact records | Core records, latest pointers, invocation/provenance references | O(H*(B+D+T)) | Mark from current artifacts and active snapshots, then follow **full captured artifact dependencies recursively**. Keep policy-selected history too. Age/supersession alone is insufficient. |
| Provenance/declarations/observed/effective dependencies | Immutable record | O(H*D) | Retained with record. No payload stripping or mutation of a retained record; full invocation history remains inspectable. |
| Published scoped evidence | Immutable record; provider/profile/workload controls | O(H*T) | Retained with record and all required bindings. Assurance/fallback semantics do not change. |
| Private verified/consumed evidence | Core run grants/output/trace and native handles | O(X*(G*B+T)) | Verified remains active; admitted/failed private runs are collected. Published provenance is independent of private run retention. |
| Provider enrollment and profile map | Core latest enrollment, active/revoked flag and generation | O(P*profiles) | Retain revoked entries/generation. Old profile controls remain resource observations, bounded by resource capacity. No revival through forgetting. |
| Opaque workload bindings | Core latest full framed identity per computation + monotonic revision | O(C*workload bytes) | Retain latest binding; changes still advance protected workload generation. Different workload identities eventually hit capacity. |
| Legacy replay identities | Core identity ledger for accepted attempts/artifacts/executions | O(total distinct accepted legacy IDs) | Never collected. A configured cap rejects further use; this is not a compact indefinitely running mode. |
| Authority-issued replay state | Core: three u64 issuance counters + outstanding (kind,serial) reservations | O(outstanding reservations), fixed counters | Consumed/burned serials are absent from outstanding and remain rejected. No per-terminal-ID tombstone. Counter exhaustion fails closed. |
| Salsa inputs, node edges and query memos | Private adapter owns one DB, no external DB handles | O(R+O+effective edges), engine allocation details vary | On enabled collection, rebuild a new DB from retained authoritative state and drop the old one. Captured upstream generations must be preserved. |
| Python/native handles and returned model copies | Caller owns handles; Arc retains authority; prepared runs also retain intent/workload, verified wrappers retain output | Potentially unbounded outside the authority | Host must drop references. Core collection cannot reclaim caller-held clones, native handles, Python records, model clients or arbitrary framework histories. |
| Provider-host registry/installations | Each administrative facade's native registry and external handles | At most enrolled provider keys per registry, plus caller-held clones | Re-enrollment replaces that registry's entry. Dropping owners/handles releases them; arbitrarily many facades remain host-owned. |
| LangGraph/OpenAI adapter state | Adapter namespace and caller-owned graph/runner/checkpoints | Constant per live adapter, host graph/session history independent | No scheduler/checkpointer cleanup. Failed callbacks/inference/registration abandon the captured Co2 attempt and burn unused issued IDs. |
| ADK session state | Adapter-owned InMemorySessionService, completed bindings, accessible state snapshots and version-content ledger | Sessions/history and registered versions can grow | Explicit collect_sessions at a quiescent boundary deletes superseded completed sessions. Failure/cancellation deletes the fresh session. Current sessions/version ledger persist; optional caps reject further work. |
| Claude worker/external resources | Adapter/SDK/OS; one fresh worker/session per execution | Per-call process and temporary directories; key string is adapter-owned | Existing finally process-group/wait and TemporaryDirectory cleanup remain; failed/cancelled calls abandon Co2 snapshots. No claim of remote cancellation or billing reversal. |

## Configure lifecycle

Rust exports LifecycleConfig, RetentionPolicy, IdentityKind, LifecycleStatistics, EngineStatistics and CapacityUsage. `Coherence::with_lifecycle(config)` creates the authority; `new_identity`, `discard_identity`, `abandon`, `collect`, `lifecycle_statistics` operate under its existing mutex. Python exposes matching immutable typed models and methods. Typed exceptions include CapacityExceededError, InvalidIdentityError and AbandonedAttemptError. Rust returns the corresponding `Error` variants. The private engine's three-operation abstraction and provider SPI **1.0 trait/types are unchanged**.

```python
from co2 import Coherence, LifecycleConfig, IdentityKind, ExecutionKind
c = Coherence(LifecycleConfig.bounded())
c.register_resource('source', 'v1')
attempt = c.new_identity(IdentityKind.ATTEMPT)
artifact = c.new_identity(IdentityKind.ARTIFACT)
c.begin(attempt, 'assessment', resources=['source'], execution=ExecutionKind.DETERMINISTIC)
c.complete(attempt, artifact, b'synthetic')
state = c.collect()  # current record survives; terminal marker can be reclaimed
assert state.current_artifacts == 1
```

Use `dataclasses.replace` to tune the preset. Default `Coherence()` preserves unlimited legacy behavior and disables reclamation; enabling retention does not silently impose a different identity format. Custom configurations with None limits are potentially unbounded. Statistics describe current retained state, not external handles or process-global live objects.

```mermaid
stateDiagram-v2
 [*] --> Pending: successful begin/capture
 Pending --> Completed: atomic publication
 Pending --> Pending: rejected ordinary publication
 Pending --> Failed: native execution/admission failure
 Pending --> Abandoned: explicit abandon or adapter failure
 Completed --> Collected: enabled collect
 Failed --> Collected: enabled collect
 Abandoned --> Collected: enabled collect
 Collected --> Collected: old identity remains rejected
```

For scoped work, pending contains a prepared/running/verified sub-lifecycle. `abandon` and admission serialize: if abandonment wins, no result can publish; if admission wins, abandon rejects the completed attempt. Abandonment fences publication and future broker delivery; it does not kill external inference or provider execution. Already returned bytes cannot be recalled. A retained abandoned marker makes repeated abandon idempotent; after collection it returns UnknownAttempt. Ordinary failed completion remains pending for compatibility; direct SDK users must retry, abandon or keep it intentionally. Adapters abandon on failure/cancellation.

`RetentionPolicy(historical_artifacts=K, terminal_attempts=N)` keeps up to K newest non-root record candidates by publication order, plus their closure; required records are never evicted to meet that target. It retains N newest terminal attempts by **begin order**, separately from active attempts. Collection always removes admitted/failed private runs once retention is enabled. There is no wall-clock age policy, scheduler or implicit expiration. Drop unused identity reservations explicitly; ordinary SDK users own them. Provider facades/agent adapters burn their automatically allocated reservations after failure.

## Preserve identity fences

The authority reserves the `\0co2-id:` prefix. Managed identities bind authority, identity kind and serial. Only issued outstanding serials can be accepted.

Begin consumes an attempt reservation, successful publication consumes artifact reservations, and provider preparation consumes execution reservations. Consume/burn removes a reservation without recording a terminal tombstone. Old serials remain below the issuance counter and absent from outstanding forever.

Reservations allow concurrent **out-of-order** completion; there is no requirement to publish serials in order. Kind/authority mismatch, fabricated future serials and noncanonical forms reject. IDs are cooperative uniqueness, not authentication secrets.

Issuance and authority-counter exhaustion fail closed; no epoch-reset API exists.

For legacy IDs, a full accepted-ID ledger preserves rejection after history disappears. A finite max_legacy_identities caps this memory and eventually rejects further arbitrary IDs. Managed-only mode rejects legacy strings explicitly; it never silently reinterprets old IDs as new.

Existing default caller IDs remain supported. A capture rejected before identity reservation still leaves that unused ID eligible for an explicit retry, preserving the earlier begin contract; cleanup never reopens a consumed/burned ID or an earlier duplicate/replay rejection. An old result may become UnknownAttempt/UnknownArtifact after collection, but cannot be registered again under the same identity.

Issued IDs reserved but never used must be burned, or the reservation cap will stop issuance.

## Collect required history

1. Under the authority mutex, mark latest artifact IDs and artifact IDs in every pending full snapshot.
2. Include configured historical candidates; transitively follow full captured artifact dependencies, even when developer/scoped effective edges omit an accessible upstream artifact. Preserve entire immutable retained records.
3. Remove unreachable records and associated order/generation metadata, policy-expired terminal attempt markers, and terminal private provider runs/grants/outputs.
4. Build a fresh private Salsa database. Restore all current resource generations. Seed all slot nodes, then restore effective edges. Resource edges use their captured observation generation; artifact edges use the generation **of the captured artifact**, not the current producer slot. Finally replace the old engine. This preserves stale/equal-byte/ABA behavior across rebuilds.
5. Return statistics while still serialized. No caller callback/execution occurs in this operation.

Admission still validates the **full** snapshot before atomic artifact/evidence/edge/fence publication. Consumed-plus-mandatory dependencies still govern subsequent validity. Replay, revocation, provider/profile/workload invalidation and RuntimeObservedFallback are unchanged. Collect/admit/update races have one mutex order. Default memory mode provides cooperative in-process atomicity. Durable mode adds the [owned recovery and fault boundary](durable-authorities.md); neither mode promises continued operation after arbitrary allocation/native failure. A current history chain may pin most/all retained records; capacity then stops new work instead of deleting evidence.

## Set capacities

The bounded preset sets all count/entry limits: resources 1024, successful computation identities 256, current output slots 512, retained attempts 128, records 256, private provider runs 128, provider IDs 16, legacy IDs 0, outstanding reservations 256. Entry limits are identifier/version text 4096 bytes, values 1 MiB each, captured dependencies 256 including mandatory controls, outputs per registration 64, broker accesses per run 4096, profiles per enrollment 32, opaque framed workload binding 65536 bytes. A smaller custom limit may need additional publication headroom; even a single replacement temporarily needs capacity for its old and new records.

Values, captured grants, control text and trace entries are checked at their owning native boundary.

Every retained collection is bounded **in the preset**, including bookkeeping, revoked-provider entries, resource generation floors, workloads and identity reservations. The constant counters eventually exhaust rather than wrap. Long-running fixed graphs can continue with periodic collection.

Arbitrarily many distinct resources/computations/output/profile/provider names cannot continue indefinitely: their safety metadata is intentionally not forgotten. A necessary current/history closure can fill the cap. Legacy ID ledgers, partially specified custom configurations and the default unlimited configuration remain potentially unbounded.

Caller-held handles/records/clients, independently owned framework checkpoints, arbitrariness in trusted provider code, transient argument conversions, allocator/page slack, compilation/OS resources and multiple authority instances are outside Core's retained-state bound. This is not a global process RSS limit or an adversarial allocation sandbox.

Capacity violations raise explicit domain errors and increment capacity_rejections. They do not publish outputs or consume ordinary publication identities. A failed scoped admission still closes the attempt under the existing failure rule. Preflighted enrollment controls prevent partial enrollment on capacity failure. Reporting a workload selection remains a real control update even if a later prepare/begin fails. Cleanup is not automatically scheduled at a cap: call collect before retrying. Removing a limit opts that category out of boundedness.

## Observe Retained State

`lifecycle_statistics()` reports active/completed/failed/abandoned attempts, current/history records, retained full snapshots, published/private output evidence, active/terminal private runs, provider enrollment state, workload count, legacy fences, outstanding/issued IDs, retained provenance edges, reclamation/collection/rebuild/rejection counters and count capacity utilization. `engine.edges` is the **current engine graph**; effective_edges counts effective provenance across retained records. retained_evidence counts published evidence plus private runs with sealed outputs; it can count two retained copies of the same execution.

`logical_payload_bytes` is a deterministic **approximate logical payload measure**: selected owned UTF-8/byte contents of records, snapshots, controls, identity/order metadata, grants, workloads, evidence, latest/generation keys and required admission metadata. It excludes integer/tag storage, map nodes, Vec/String spare capacity, allocator metadata/slack, native/Python external clones and engine internals. Do not interpret it as heap size, RSS or a hard byte budget.

Engine diagnostics measure selected slots, memo fields and metadata, not allocator-exact heap usage or all adapter scratch state. Collection reconstructs the private engine from retained captured generations. Monitor process RSS separately from logical payload and configure both counts and entry sizes.

## Framework Responsibilities

LangGraph/OpenAI/Claude adapters have no internal append-only completed-artifact ledger. They use issued attempt/artifact identities, burn unused IDs after errors and abandon captured work on callback, encoder, inference, cancellation or publication failure. Framework runners/checkpoints/history remain host-owned. Claude's existing process cleanup remains in place; execution-boundary cancellation tests are distinct from actual CLI/runtime tests and do not establish isolation.

ADK additionally exposes `await adapter.collect_sessions(session_id)` for a **quiescent** boundary. It rejects active execution cleanup, deletes superseded completed sessions through public InMemorySessionService.delete_session, and retains current session bindings for validation. Failed/cancelled runs delete their fresh sessions.

Optional max_sessions/max_session_versions/max_session_state_bytes bound the service/binding/byte and version-content ledger scope. A repeated version with changed contents still rejects after session cleanup; the version ledger cannot be discarded safely and rejects at its cap. Without these optional limits ADK state remains potentially unbounded.

Limits cover adapter-created sessions; direct session_service writes, additional adapters and arbitrary service use remain host-owned and outside those caps. Dropping an adapter does not operate arbitrary external session infrastructure. Host code must serialize its own direct service access and handle cleanup/service errors.

## Run Bounded Workload

```sh
maturin develop --locked --features expression-provider
python examples/lifecycle_workload.py --attempts 100 --interval 16 --output lifecycle-output.json
```

The synthetic workload uses the real expression interpreter and compares explicit collection with retained history. It reports executions, source changes, replay rejection, state counts and process RSS. Its output describes that invocation, not a library memory or throughput guarantee.

With [durable authorities](durable-authorities.md), lifecycle changes and logical collection commit through the same native mutation driver. Reopening abandons unfinished work; explicit close invalidates retained contexts and provider handles. Physical compaction is a separate explicit operation and is never part of ordinary collection.

## Reserve Atomic Bundles

`new_identities([IdentityKind.ATTEMPT, IdentityKind.ARTIFACT])` reserves all requested identities in one mutation and returns ordered typed reservations. Capacity, canonical length and every per-kind counter are checked before issuance; an unsuccessful bundle publishes no reservations. Durable acknowledgement waits for commitment. Existing individual allocation, discard, burning and recovery semantics remain. See [the complete contract](planning-and-identities.md#reserve-identities-together).

## Collect Native Continuity Support

The opt-in Rust in-memory [dependency equivalence](dependency-equivalence.md) mode
extends this collector. Original invocation snapshots remain strong roots even when
current validity uses a newer continuity witness. Pending invocations pin captured
historical witness epochs; current witnesses pin their resolved support. Earlier
witnesses linked only by `previous_epoch` can be reclaimed. Collection preserves
revision floors and reconstructs the existing engine before deletion.

`collect_with_witness_budget` rejects an impossible target without partial reclamation.
Missing required support fails closed. Records and witnesses can remain pinned despite
retention targets, so capacity rejection remains possible. Returned record/witness
copies are owned snapshots and do not retain internal history. Native equivalence is
not exposed through Python or durable authorities. See the native guide for statistics
and historical explanation behaviour.
