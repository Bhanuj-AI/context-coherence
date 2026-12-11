# Track Changes

[06 — Reference](docs/reference.md) · [Explore documentation](docs/README.md)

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
