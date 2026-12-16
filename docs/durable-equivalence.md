# Durable Dependency Equivalence

Durable dependency equivalence extends Co2's dependency tracking and provenance continuity capabilities to persistent authorities using SQLite.

Available through explicit opt-in constructors and the optional persistence build, it preserves immutable execution records, continuity witnesses, revision coordinates and recovery guarantees across process restarts.

In v0.2.0, durable dependency equivalence remains an experimental capability. Existing strict durable authorities retain their established compatibility guarantees.

Bounded process-crash and fault qualification has passed on macOS ARM64/APFS and
Linux ARM64/ext4 in the existing local VM. Previous strict x86_64 persistence
qualification remains supporting evidence; the equivalence-specific native x86_64
campaign was not run. These results do not establish physical power-loss guarantees.
Source/framework recovery follows the [existing recovery boundary](framework-equivalence.md#preserve-recovery--lifecycle).

## Enable Fresh Authorities

Build with `--features experimental-durable-equivalence`. This explicitly enables
`dependency-equivalence` and the existing `persistence-sqlite` feature. Default Rust
builds require neither. The source Python base bridge includes memory equivalence
without SQLite; its optional `persistence` feature forwards durable equivalence.

```rust
use co2_core::{Coherence, LifecycleConfig};
use co2_core::equivalence::EquivalenceLimits;

let core = Coherence::create_durable_with_dependency_equivalence(
    "authority.db",
    LifecycleConfig::bounded(),
    EquivalenceLimits::default(),
)?;
```

Use the existing native `register_mandatory_resource`, `begin_contracted`,
`complete_outputs`, `assess_reuse`, `reconcile_reuse`, `collect` and
`collect_with_witness_budget` APIs. Contracts remain trusted deterministic byte-only
assertions, frozen before capture. [Native equivalence contracts](dependency-equivalence.md)
define their semantics. No computation, provider or external effect runs inside SQLite.

Only fresh stores can enable this mode. `open_durable_with_dependency_equivalence`
requires an existing equivalence store. Ordinary `create_durable` and `open_durable`
remain strict. Neither open method converts the other store type. In-memory authorities
cannot be imported or retrofitted into an equivalence store.

## Storage Compatibility

| Contract | Strict stores | Experimental equivalence stores |
|---|---|---|
| SQLite schema version | 1 | 1 |
| Record codec | Existing 1/2 reading; writes 2 | 3 |
| Identity codec | 2 | 2 |
| Equivalence subcodec | Absent | 1 |
| Domain sections | Existing ten sections | Existing ten plus `equivalence` |
| Older or non-experimental readers | Existing behavior | Reject unsupported record codec |

The physical two-table SQLite schema is unchanged. Record codec 3 explicitly fences
the extended section inventory; the equivalence payload begins with unsigned version 1.
Full-image checksum encoding appends that version and payload to the unchanged strict
prefix. Strict encoding has no appended empty option, so existing image checksums and
legacy recovery upgrades retain their meaning. Unsupported versions, enum tags,
trailing bytes, missing sections, missing required references and checksum mismatches
are errors. Invalid storage is never treated as an empty authority.

Coordinates and floors use exact big-endian unsigned 64-bit encoding. Artifact values
remain opaque bytes. Identity namespaces, serials and boot incarnation retain their
existing meaning. No historical V/M coordinates or witnesses are inferred for strict
records. There is no strict-to-equivalence migration or rollback format.

## Authoritative Facts

The private versioned equivalence section stores:

- Frozen output contracts, artifact semantics and mandatory consumer controls.
- Per-slot G/V/C/M floors and immutable per-publication coordinates.
- Full original artifact-coordinate captures and effective original bindings.
- Pending invocation captures and frozen contracts.
- Immutable continuity witnesses with resolved artifact bindings and current support.
- Mandatory resource roles, inherited guard sets and reclaimed-witness count.
- Equivalence capacity configuration.

Current validity basis is represented by authoritative facts: a head C equal to its
publication C means original support; an advanced head C requires its immutable witness.
No persisted validity Boolean, Salsa state, operation-local view, runtime credential,
provider installation or live native evidence handle is encoded. `previous_epoch` is
a weak historical reference; its absent predecessor is permitted. Missing full-capture,
current or pending support is rejected.

Stored fact validation checks resource and producer-slot bindings, contract references,
exact byte/value/mandatory continuity and guard-closure consistency. It does not create
a separate planner. Current validity and eligibility still use the native checker and
private Salsa cross-check. Storage hashes detect accidental corruption; they do not
authenticate a hostile owner who can rewrite the database and its hashes.

## Commit Authoritative Mutations

The existing authority mutex spans owned-candidate preparation, domain validation,
SQLite transaction/commit and installation. Contract capture, publication, witness
creation, head replacement, guard propagation and collection use that driver.

Mutable equivalence maps are deeply owned by the candidate; immutable artifact records
retain existing shared ownership. Reconciliation changes support and C without rewriting
execution history. Full invocation checks and multi-output preflight precede publication.
The experimental durable candidate receives a full native/Salsa audit before admission;
scoped semantic operations retain their existing prerequisite checks. No validation view
survives a mutation. Lifecycle-only durable equivalence mutations use the complete
candidate path; strict authorities retain their narrower lifecycle optimization.

Changed sections, identity revision and full-image checksum commit in one transaction.
SQLite remains bundled 3.54.1 with DELETE journal, synchronous EXTRA and existing
full-fsync configuration. Success is acknowledged only after known commit and installation.
Confirmed precommit rollback installs nothing; uncertain commit or failed installation
faults the authority. Domain errors retain the existing rules for legitimate diagnostic,
identity or failure-state changes. Ineligible reuse does not publish a witness.

Retained execution records, publication metadata, witnesses and pending contracts cannot
be rewritten. G/V/C/M and mandatory roles never regress or disappear. Collected witness
identities cannot be reintroduced at or below the retained slot continuity floor.

## Collect Required History

Collection uses the existing lifecycle authority. Current effective support, immutable
original full snapshots, pending bindings and referenced historical witnesses remain
roots. Required capacity is validated before deletion. Impossible witness budgets reject
atomically. Optional intermediate witnesses and unreachable metadata can be reclaimed;
weak predecessor references do not retain chains. Floors and replay fences remain.

The reconstructed engine and independent native checker are compared before collection
installs its candidate. Collection persists artifact, attempt, metadata and witness
reclamation together. No automatic collection or reconciliation is introduced.

## Recover & Reconcile

```rust
let core = Coherence::open_durable_with_dependency_equivalence("authority.db")?;
let status = core.authority_status()?;
// Host must inspect real source truth and explicitly reconcile each pending source.
// Active providers require fresh enrollment or explicit revocation.
// After all decisions are complete:
core.acknowledge_durable_equivalence_recovery()?;
```

Open validates the image, advances boot/revision in the existing recovery transaction,
burns outstanding reservations, abandons unfinished attempts and interrupts unfinished
provider runs. Pending equivalence captures are fenced with those attempts. Published
snapshots and witnesses survive unchanged. The private engine is rebuilt from captured
C coordinates; structure and full native/Salsa validity are audited before recovery commits.

The authority remains `RecoveryRequired`, including when it has no external sources.
Existing source reconciliation advances resource generations even for matching labels;
active providers require reenrollment or revocation. The final acknowledgment verifies
those decisions and performs another full audit. This readiness decision is boot-local,
not a persisted validity cache, and must be repeated on every restart.

Acknowledgment does not reconcile witnesses, recompute artifacts, refresh human approval
or authorize effects. Resource reconciliation normally makes previous resource-dependent
results stale. The host must obtain a fresh execution-aware plan and explicitly execute
or reconcile permitted work. Old-boot reservations and unfinished attempts stay fenced.

## Qualify Operations

The native source qualification covers all operations below on macOS 26.6.2 ARM64
with local APFS and Linux ARM64/glibc 2.36 with ext4 in the existing local VM. Both use
bundled SQLite 3.54.1, DELETE journal, synchronous EXTRA and configured fullfsync.
Each profile runs two repetitions of 57 operation/boundary pairs: 114 real SIGKILLs
per profile, 228 total.
All recovered images match a complete committed old or new image; reconstruction
then passes the existing full native/Salsa audit.

| Operations | Real process-kill boundaries | Transaction fault checks |
|---|---|---|
| Contract capture; single/multi-output publication; reconciliation | First changed section, precommit, postcommit, before/after installation | Confirmed rollback, ambiguous committed result, failed installation, SQLite COMMIT rejection |
| Resource/control update; witness collection | Same five boundaries | Same four checks |
| Identity reservation/burning; attempt abandonment | Same five boundaries | Same four checks |
| Recovery transaction | First changed section, precommit, postcommit, before/after installation | Corrupt images rejected before readiness; boot and replay fences checked |
| Readiness acknowledgment | Before/after boot-local installation | No SQLite transaction: acknowledgment changes no persistent domain fact |

Storage cases include SQLite page-limit SQLITE_FULL, injected native main-file write
and fsync errors, and 18 malformed or incompatible storage scenarios. The I/O errors
exercise SQLite's error path through test callbacks; they are not physical device
failures. An uncertain result faults the authority even when later inspection finds
an unchanged database. Corruption tests include recomputed checksums to exercise
required-witness, captured-binding, coordinate and mandatory-history validation.

Multiple boots preserve G/V/C/M floors and mandatory add/remove history. Recovery
retains original records and witnesses, abandons unfinished captures, burns outstanding
reservations, and keeps source/provider/acknowledgment gates. Collection can remove
optional terminal attempt history: `UnknownOrCollected` does not restore an identity
or authorize replay. A missing required witness remains invalid storage.

| Persistence environment | Equivalence qualification |
|---|---|
| macOS 26.6.2 ARM64 / local APFS | Passed the bounded native process/fault campaign |
| Linux GNU ARM64 / existing local VM / ext4 | Passed the bounded native process/fault campaign |
| Linux GNU x86_64 / EBS-backed ext4 | Unverified in this phase; existing SSH host unreachable |
| Other platforms/filesystems | No qualification or support extension |

The Linux container mounts the existing ext4 volume at both the authority directory
and `/var/tmp`, with TMPDIR and SQLITE_TMPDIR on that volume. An initial overlay-backed
fallback directory was correctly rejected before authority creation; no guard was relaxed.
VM ext4 is a guest filesystem qualification, not physical ext4 media or VM power-loss evidence.
Previous strict x86_64 Linux qualification does not establish equivalence qualification.
The native experimental feature remains separate from supported durable SDK paths.

## Handle Failures

- `StorageCapacity` or `StorageRolledBack`: publication was not installed. Resolve the
  storage condition; any explicit retry still performs current full-snapshot checks.
- `AuthorityFaulted`: stop using that authority for domain operations, release all
  owners, reopen the existing store, inspect committed history, reconcile real sources
  and make explicit provider decisions before acknowledgment. An error is not proof
  that a mutation failed to commit. Co2 never repeats external work during recovery.
- Invalid or unsupported storage: preserve it and investigate. Do not reset it to an
  empty authority, downgrade its codec or silently restore an old backup lineage.
- Collected optional history: consult identity/replay fences and retained support.
  Missing optional history is not permission to rerun a human decision or external action.

Acknowledgment does not perform value-equivalent reconciliation. After readiness,
request a fresh execution-aware plan; stale human decisions require revalidation,
side effects remain blocked and irreversible operations escalate.

## Bound Qualification

The implementation reuses existing local ownership, namespace, transaction, fault and
recovery controls. Fault injection and operational diagnostics are native test code;
there is no production fault API or relaxed durability. Source contracts and reported
versions remain trusted host responsibilities; provider trust is explicitly reestablished.

The campaign is bounded: it covers the named operations and schedules, not every
instruction interleaving, journal/directory I/O failure or hardware behavior. Main-file
I/O injection does not establish coverage of all VFS or filesystem failures. Ordinary
storage hashes do not authenticate an owner who can rewrite the database and hashes.

Existing strict storage requirements still apply: cooperative single-process ownership,
owner-controlled supported local filesystem and truthful reported sources. Snapshot/backup
rollback, cloned lineages, hostile storage owners, distributed coordination, remote
storage and physical power-loss guarantees are excluded. APFS or EBS-backed ext4 process
recovery does not prove hardware durability. No stronger dependency assurance follows
from persistence.

Durable measurements remain separate from [in-memory performance](performance.md).
The native `durable_equivalence_performance` example requires both
`experimental-durable-equivalence` and `durable-authority-tests`; it performs synthetic
work only. The fault campaign's debug/test timings are operational diagnostics and
are not pooled with accepted release-library benchmark results.

## Recover Through Python

Build the matching source SDK with `maturin develop --locked --features persistence`.
Use standard GIL-enabled CPython 3.14 and an owner-controlled supported local directory.
These experimental factories preserve the same Rust codecs, transactions and failure
contracts; the existing strict factories remain strict.

```python
from co2 import Coherence, EquivalenceLimits, LifecycleConfig, RetentionPolicy

core = Coherence.create_durable_with_dependency_equivalence(
    "./owned-state/authority.db",
    LifecycleConfig(retention=RetentionPolicy()),
    limits=EquivalenceLimits(max_witnesses=1024, max_guard_entries=4096),
)
core.close()
core = Coherence.open_durable_with_dependency_equivalence("./owned-state/authority.db")
# Inspect authority_status().pending_sources and reconcile their real current versions.
# Re-enroll or revoke every pending provider through the existing owner facade.
core.acknowledge_durable_equivalence_recovery()
core.close()
```

The empty-store example needs no source/provider decisions, but still requires explicit
acknowledgment. Stores with sources/providers reject early acknowledgment. Recovery
never creates continuity witnesses or restores live provider installations. Old-boot
attempts and reservations stay fenced. Read retained original records with
`historical_artifact`; new current-support operations remain readiness-gated.

The in-memory and durable SDK APIs return the same frozen snapshots and precise native
exceptions. No strict-store conversion, Python persistence engine or durability setting
change is introduced. See [API and adoption guidance](python-sdk.md#configure-dependency-equivalence).
