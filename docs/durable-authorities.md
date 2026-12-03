# Recover durable authorities

[05 — Operate](operations.md) · [Supported configurations](capabilities.md)

If a process stops after publishing an assessment, the application needs to distinguish committed history from current source validity. Durable mode preserves authoritative records, then blocks current decisions until source/provider reconciliation completes. Choose memory mode when restart history is unnecessary; durable mode adds synchronous storage costs, ownership rules and recovery administration.

Co2 provides an optional local SQLite authority through the same Rust and Python contracts as its default in-memory mode. The host still owns source observation and every computation. Persistence neither executes a plan nor restores framework orchestration.

## Supported build

| Configuration | Support |
| --- | --- |
| Native durable Rust | macOS ARM64/local APFS or qualified native Linux ARM64 or x86_64 GNU/glibc/ext4; owner-controlled paths. Rust 1.95.0 is validated. |
| Durable Python wheel | Standard GIL-enabled CPython 3.14 on those qualified native platforms; validated with 3.14.6. Other Python minor versions and free-threaded builds reject durable creation/opening. |
| Default Rust/Python build | In-memory behavior; no mandatory SQLite dependency. Existing Python version declarations for memory mode remain unchanged. |
| Other native targets, network filesystems, read-only or ownership-disabled volumes | Durable construction rejects unsupported environments. No cross-platform durability claim. |

Rust enables `persistence-sqlite`. Python requires an explicitly compiled native feature; installing a Python extra does not change a wheel's compiled capabilities:

```sh
python -m pip install maturin==1.10.2
python tools/build_release.py --variant persistence --out wheels/persistence
```

`co2.persistence_available()` reports the native build flag, not filesystem/runtime validation. Runtime providers remain independently optional. Add native `reference-providers` and the pinned Wasmtime Python runtime only when using those providers. A persistence-only wheel needs neither Wasmtime nor an agent framework.

Install the exact compatible local-version wheel using the [installation contract](installation.md); a build command alone does not install it.

The native driver uses pinned bundled SQLite **3.54.1**, DELETE journal mode, synchronous EXTRA and requested fullfsync. It rejects another linked SQLite version. It does not use system SQLite implicitly. Python's own SQLite module can coexist on **separate databases**; never use it or another SQLite library/connection to inspect or modify an active Co2 store. SQLite documents [same-file and locking hazards](https://www.sqlite.org/howtocorrupt.html).

## Create, close and reopen

```python
from pathlib import Path
from co2 import Coherence, ExecutionKind

path = Path("private-store/coherence.db")  # create this private directory first
with Coherence.create_durable(path) as core:
    core.register_resource("customer-status", "revision-17")
    core.begin("attempt-1", "assessment", resources=["customer-status"],
               execution=ExecutionKind.PROBABILISTIC_REASONING)
    core.complete("attempt-1", "assessment-1", b"synthetic result")

with Coherence.open_durable(path) as core:
    status = core.authority_status()
    history = core.historical_artifact("assessment-1")
    # Fetch the real source now and supply the version matching those bytes.
    core.reconcile_source("customer-status", "revision-17")
    plan = core.plan()  # stale probabilistic reasoning remains blocked by default
```

`create_durable` refuses any existing database path, including an empty or invalid file. `open_durable` requires a valid durable image and never imports an in-memory snapshot or resets storage. Opening is not a resumable execution API.

Rust uses the same authority:

```rust
use co2_core::{Coherence, LifecycleConfig};
let core = Coherence::create_durable("private-store/coherence.db", LifecycleConfig::default())?;
core.close()?;
let core = Coherence::open_durable("private-store/coherence.db")?;
# Ok::<(), co2_core::Error>(())
```

Close is idempotent and invalidates **all** retained contexts, adapters and provider handles referring to that instance. It releases ownership even when those references remain alive. Without explicit close, ownership lasts until all authority-retaining references are dropped. Closing does not cancel external work; its late result cannot publish to the closed instance.

## Ownership and paths

A canonical parent path, permanent owner sidecar and database identity establish cooperative ownership before creation/recovery. Nonblocking POSIX record locks and a process registry reject competing owners. Registry checks happen before opening descriptors that could release another same-process record lock. Locks are released on close/process exit and are not inherited as ownership by fork children. These are [cooperative advisory locks](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fcntl.2.html), not protection against administrators or arbitrary native code.

- Relative paths and parent-directory symbolic aliases resolve to the same authority. Database/owner-file symlinks and hard links are rejected. Case aliases are checked through file identity.
- The store parent must belong to the effective user, provide owner access and be unwritable by group/others. Ancestors must be controlled by that user or root; root-owned sticky temporary ancestors are allowed. Existing files must be regular, single-link, owner-controlled and readable/writable by the owner. Newly created files use mode 0600.
- Reserved journal/WAL/shared-memory/owner filenames cannot be database names. WAL/shared-memory sidecars, unsupported mounts and unsafe path replacement are rejected. Do not rename/unlink a live database or its owner sidecar. The permanent sidecar is retained after close to avoid lock-inode races.
- SQLite temporary directories must remain on supported local filesystems. Do not place the store or temporary files under network/synchronized/cloud-managed storage. Transparent third-party synchronization cannot be certified by a filesystem type check; this is an owner deployment responsibility.
- Use one linked Co2 implementation per process. Raw active-store access, alternate library copies, old implementations without this ownership protocol and noncooperating writers are unsupported.

Every Coherence instance is process-affine. Inherited authority calls fail before acquiring its mutex. Native provider-host entry points check authority access before touching runtime/registry objects. Inherited state is deliberately not destroyed through SQLite/Salsa in the child; exec/exit discards it. Use a fresh executable process for durable operation after fork. Inherited memory-mode instances also reject use after fork.

## Recovery and readiness

An owned open validates the schema, record/identity codecs, checksums, references, captured generations, provenance, replay state and capacities. It reconstructs a candidate with a fresh private Salsa engine. One recovery transaction advances the boot incarnation, burns outstanding reservations and abandons pending attempts. Unfinished native runs become explicitly interrupted journal records. No runtime installation, native proof, grant buffer or unadmitted output is restored.

The stable namespace and all issuance, legacy replay, resource/computation/slot/workload/provider floors survive. Reconstruction uses **captured** artifact generations, never current producer generations. Output equality does not erase replacement/provenance history.

```mermaid
stateDiagram-v2
    [*] --> Ready: create new store
    [*] --> Recovering: owned open
    Recovering --> RecoveryRequired: commit recovery
    RecoveryRequired --> Ready: sources and provider decisions complete
    Ready --> Faulted: uncertain commit or installation failure
    RecoveryRequired --> Faulted: storage failure
    Ready --> Closed: close
    RecoveryRequired --> Closed: close
    Faulted --> Closed: close
```

A reopened authority stays behind the readiness gate while any source/provider decision is pending. A store with neither kind of pending input becomes ready after recovery. Closing a faulted authority and opening a **new instance** performs recovery; the old instance never becomes usable again.

Before readiness, labelled historical inspection, status/storage diagnostics, individual source reconciliation, reviewed provider re-enrollment or revocation and close are allowed. Planning, current record/status access, identity issuance, begin/publication, ordinary updates, collection and compaction reject with `RecoveryRequiredError`.

`reconcile_source` requires each registered external resource separately. It is a trusted assertion that the supplied version matches freshly observed source bytes. It always advances the local generation, even for unchanged version strings. There is **no continuity-preserving shortcut**. Equal labels alone do not establish continuity. A source at maximum generation cannot reconcile by wrapping; it remains blocked. Authority-owned mandatory controls are not external sources and cannot be reconciled through this API.

Each generation update commits before its confirmation is acknowledged. Pending confirmations are intentionally boot-local; another restart requires **all sources again**, including previously confirmed ones. Missing sources never silently open the gate.

Active provider metadata also requires an explicit owner decision. Use the existing reviewed SPI installation/`ProviderAuthority.enroll` path, or `core.revoke_provider(name)` when no installation is available. Re-enrollment/revocation advances mandatory controls and invalidates affected artifacts. Previously revoked metadata stays revoked. Historical evidence is data, not a credential; old-boot handles and verification objects cannot admit an output. No trust is restored from stored strings or signatures.

## Inspect interrupted work

`historical_artifact(id)` returns an optional retained immutable record and an identity-fence indicator. `historical_attempt(id)` reports retained attempt state and surviving output IDs. These work before readiness and make no current-validity claim.

| Observation | Meaning |
| --- | --- |
| Retained artifact / completed publication | Publication committed. The store cannot tell whether the caller received its acknowledgement; use the caller's receipt knowledge. |
| No retained artifact | May be uncommitted, collected or never published. It is not proof of absence. |
| Identity fenced | The identifier is consumed/burned; this alone does not prove publication. |
| Abandoned/interrupted or failed execution | No retry permission. External execution/effects may have an unknown outcome. |
| Unknown/collected attempt | History is unavailable under retention; do not infer non-execution. |

There is no automatic replay. Human decisions, side effects and irreversible operations keep their existing revalidation/block/escalation dispositions. A plan never authorizes an external effect. Retain sufficient history and stable attempt/artifact identities for acknowledgement reconciliation.

## Storage lifecycle and faults

Existing reference-aware `collect()` commits logical deletion atomically, retaining current roots, pending full snapshots, transitive captured history, evidence and replay/generation/revocation floors. It does not shrink the file automatically or securely erase data.

`storage_statistics()` reports native SQLite version, encoded logical-image bytes, database/journal/owner-file sizes, page/freelist counts, available primary-volume space and a conservative compaction headroom estimate. Observed store bytes are **not** a complete disk-use bound: temporary files, filesystem allocation/copies, quotas and concurrent disk consumers remain additional costs.

`compact()` explicitly runs VACUUM under the authority mutex while ready. It checks a conservative primary-volume budget of three database lengths plus 8 MiB, preserves the logical image and never runs in ordinary publication/recovery. SQLite's [VACUUM documentation](https://www.sqlite.org/lang_vacuum.html) describes temporary-file/journal requirements. The estimate reserves no space and does not guarantee capacity on another temporary volume. Compaction error faults the authority conservatively; close/reopen is required.

Confirmed precommit rollback returns `StorageRolledBackError` (or `StorageCapacityError` for SQLITE_FULL) and leaves the prior state usable. Uncertain commit or postcommit materialization failure returns `AuthorityFaultedError` and rejects normal decisions/mutations. Safe status and close remain available; historical data must be inspected through a newly recovered instance. Unexpected native failure-fence errors are surfaced rather than hidden by an execution error. A missing success acknowledgement is not proof that nothing committed. There is no compensating deletion or exactly-once external execution guarantee.

Schema version 1 and identity codec 2 remain exact. Record codec 2 adds interrupted native journal status. A valid prior durable record-codec-1 image is read and upgraded only as part of the atomic recovery transaction. Older readers reject codec 2; unsupported versions and in-memory images are refused. No general migration/reset framework exists.

## Storage boundaries

Use a healthy, fully closed store for offline archival copies; never copy a live main file alone or separate a database from a hot journal. Do not inspect active files using another SQLite connection/library. Keep sufficient space for image rewrites, rollback journals, recovery and explicit compaction; collection is not a disk quota. No background maintenance service is introduced.

**Stale-backup rollback, cloned authority lineages and restoring archival copies as new live authorities are outside the supported restart guarantee.** Namespace/checksum checks cannot detect an administrator replacing an entire valid lineage. Do not run independent copies of the same authority. There is no anti-rollback service or supported backup-restore API.

Process-termination tests validate the local old/new transaction boundary. They do not establish physical power-loss, torn-write/VFS, disk-hardware or untested-platform guarantees. Ownership assumes cooperating processes, one implementation/library and an administrator-controlled local filesystem. Source truth, honest complete input capture and external outcomes remain host responsibilities.

Existing framework adapters retain live session/checkpoint checks. Create fresh adapter sessions after recovery; persistence does not restore LangGraph checkpoints, agent sessions or their external ledgers. Old adapter objects still refer to the closed authority. See [the executable restart example](../examples/durable_restart.py).

## Understand Mutation Costs

Atomic managed identity bundles reduce reservation transactions without combining invocation capture or result publication. Native provider preparation batches its missing attempt/execution/artifact IDs; first distinct broker observations remain durably recorded. See [reservation and planning contracts](planning-and-identities.md).

The writer updates only changed complete domain sections and metadata, retaining the existing schema and codecs. It still validates the full candidate and reads, checksums, decodes and validates the complete old store inside each changed transaction, including exact cached-image, lineage/revision, history and generation/replay-floor checks. A record change still rewrites the entire records section. This remains an embedded bounded-state authority; changed-section writes do not provide row-granular storage or an unbounded event-log contract.

Mutable candidate/engine/broker state remains privately owned. Immutable records may share internal read-only ownership without changing public snapshots or stored bytes. Typed identity allocation/discard operations retain the live engine untouched through preparation and transfer it only after known commit; graph-affecting operations keep isolated reconstructed engines.

All paths use the same transaction/fault driver. Rollback confirmation, uncertain-commit faults, recovery reconciliation and synchronous DELETE/EXTRA/fullfsync acknowledgement remain unchanged. Process RSS and temporary serialization/SQLite allocation can substantially exceed retained logical payload; allow operational headroom rather than treating retention as a process-memory quota.

## Qualify Linux Storage

Linux durable operation is limited to native ARM64 or x86_64 GNU/glibc and qualified writable ext4. The implementation combines `statfs`, `statvfs`, kernel `statx` mount identity and `/proc/self/mountinfo`; ext2/3 sharing the same magic value do not qualify. Overlay, tmpfs, network filesystems, missing mount identity and unsafe/unvalidated journaling settings reject before authority publication. Native x86_64 qualification includes the documented EBS-backed ext4 environment.

Tested Linux configurations use Debian 12/glibc 2.36: ARM64 kernel 6.12.76 with a real ext4 volume, and native x86_64 EC2 m6i.xlarge kernel 6.1.0-54-cloud-amd64 with a dedicated 20 GiB EBS-backed ext4 volume. Authority files and SQLite temporary locations must use supported storage; overlay container roots and host-shared source/output mounts are not authority storage. Provision secure directories and temporary storage outside Co2. Co2 neither mounts filesystems nor owns VM/container infrastructure.

DELETE journal mode and synchronous EXTRA remain mandatory, with the same requested fullfsync setting. Linux SQLite uses its native VFS sync behavior; the configuration does not establish identical hardware-flush behavior across operating systems. Tests exercise real ownership, process death, transaction boundaries, recovery, source/provider reconciliation, replay and compaction.

They do not establish physical power-loss or arbitrary backing-device guarantees. Underlying device/service acknowledgements, cloud snapshot/rollback operations and privileged mount changes remain owner trust assumptions. EBS is exposed through the kernel as block storage; a locally mounted ext4 filesystem does not prove instance-local physical storage.

EBS qualification covers process recovery and existing fault tests only, not physical power loss, storage-service outages or snapshot/clone lineage recovery.

[AWS documents EBS as attached block storage](https://docs.aws.amazon.com/ebs/latest/userguide/what-is-ebs.html) and [explains its NVMe presentation](https://docs.aws.amazon.com/ebs/latest/userguide/nvme-ebs-volumes.html). An NVMe device name does not establish instance-local physical media.
