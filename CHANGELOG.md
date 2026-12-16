# Track Changes

[06 — Reference](docs/reference.md) · [Explore documentation](docs/README.md)

## 0.2.0

Ordinary constructors remain strict. In-memory equivalence is opt-in; durable
equivalence remains experimental for fresh stores only. No provider SPI 1.0 change,
legacy-store conversion or framework-session restoration is introduced.

### Security

- Retain LangGraph 1.2.24 while updating LangSmith to 0.16.11 and LangGraph SDK to 0.4.16; replace vulnerable transitive orjson with upstream meteorjson.

### Added

- Optional source LangGraph deterministic contract forwarding and host-routed lending reconciliation; focused compatibility coverage for existing model adapters without changing their APIs.

- Typed source Python APIs for opt-in memory and experimental durable dependency equivalence, including frozen contracts, coordinates, witnesses, explicit reconciliation and witness-aware collection.
- Typed continuity explanations and equivalence exceptions, with existing native ownership/GIL and recovery boundaries.

- Explicit `ArtifactVersion` and `ExactBytes` dependency semantics for native Rust in-memory authorities.
- Trusted, frozen dependency contracts for deterministic consumers.
- Independent artifact generation, value revision, continuity epoch and mandatory guard revision coordinates.
- Immutable continuity witnesses and explicit atomic reuse reconciliation.
- Transitive mandatory-control ABA protection across mixed dependency paths.
- Separate context validity, execution disposition and reuse eligibility.
- Witness-aware retention, collection, capacity controls and lifecycle statistics.
- Experimental fresh native SQLite equivalence authorities with versioned contracts, coordinates, captured support and immutable witnesses.
- Atomic durable reconciliation and collection, with explicit source/provider reconciliation and boot-local recovery acknowledgment.

### Changed

- Scope targeted validity checks to complete operation-local prerequisite closures.
- Reduce redundant graph traversal, binding copies, guard allocations and action construction.
- Support direct reconciliation without preliminary reuse assessment.
- Extend native explanations to identify changes in supporting provenance.
- Preserve complete authority audits during planning and collection.

### Validation

- Qualify 57 durable mutation/recovery crash-point pairs twice on each of macOS ARM64/APFS and Linux ARM64/ext4: 228 real SIGKILL runs.
- Validate transaction rollback, uncertain commits, failed installation, native SQLite I/O errors, storage capacity and malformed persistent equivalence state.
- Preserve mandatory history, immutable support and replay fences across collection and repeated boots.

### Performance

- Complete 639 native optimisation benchmark trials, including production-library confirmations.
- Achieve up to 17.78× improvement in equivalence-enabled strict processing against the pre-optimisation implementation.
- Achieve up to 24.42× end-to-end speedup over ordinary strict recomputation in the tested expensive high-fan-in workload.
- Reduce estimated workload-specific reconciliation break-even from 108 µs to 27 µs.
- Reclaim 95.8% of retained continuity witnesses in the tested lifecycle workload.

### Compatibility

- Dependency equivalence remains explicitly opt-in through the native Rust `dependency-equivalence` feature.
- Existing strict dependency semantics remain the default.
- Existing strict durable authorities retain their storage format and behavior; experimental equivalence uses record codec 3 with no strict-store conversion.
- Python SDK, framework adapters, dependency pins and provider SPI 1.0 remain unchanged.
- Durable equivalence requires the separate `experimental-durable-equivalence` feature and remains experimental; bounded macOS and Linux ARM64 process/fault qualification passes, while native x86_64 and supported SDK/release qualification remain pending.
- Performance measurements are workload-specific; no universal throughput, latency or memory guarantees are introduced.


## 0.1.1

- Add public Python SDK and provider API docstrings explaining dependency assurance, planning, lifecycle and host responsibilities.
- Expand comments, setup guidance and expected outcomes across synthetic examples and framework integrations.
- Align package, native crate and release tooling versions for the next patch release. Runtime behavior and provider SPI 1.0 are unchanged.

## 0.1.0

- Provide the authoritative Rust coherence core, typed Python SDK, optional agent-framework integrations and two reviewed native reference providers.
- Preserve explicit dependency provenance, atomic publication, selective execution-aware planning and conservative runtime observation.
- Prevent reproduced deep-chain native stack exhaustion through revision-scoped query verification.
- Bound complete detailed explanations with a default 16 MiB model budget and typed rejection; lightweight action planning remains independent.
- Qualify local durable operation on macOS ARM64/APFS and native Linux ARM64 and x86_64/glibc/ext4 (EBS-backed x86_64 process recovery only), with kernel mount-identity checks and rejection of unsupported storage.
- Validate Rust 1.95 compatibility and native Linux ARM64 and x86_64 memory wheels on CPython 3.11–3.14.
- Update PyO3 to 0.29.0 for published memory-safety/thread-safety advisories and replace a yanked transitive patch with pin-project-lite 0.2.19.
- Distinguish private native-feature wheels through local version labels; keep the default SDK free of mandatory SQLite, providers and frameworks.
- Add audited source/wheel inputs, build provenance, third-party notices, security/contribution guidance and a controlled candidate pipeline.

The Python distribution is `context-coherence`; its import namespace remains `co2`. Install version `0.1.0` with `python -m pip install 'context-coherence==0.1.0'`. Platform and feature claims are limited to the [support matrix](docs/capabilities.md); see [release notes](docs/release-notes.md).
