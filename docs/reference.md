# 06 — Reference

[Explore documentation](README.md) · Previous: [05 — Operate](operations.md)

Use these contracts after the [concepts](concepts.md) and [tutorials](examples.md) establish the application problem. Technical names here describe the current implementation, without requiring its engineering history.

| Find | Authoritative reference |
| --- | --- |
| Python signatures, models, enumerations and defaults | [Complete Python API](api-reference.md); [SDK ownership and threads](python-sdk.md) |
| Rust APIs and generated local documentation | [Rust API](rust-api.md); [public exports](../src/lib.rs) |
| Cross-language behavior and error families | [Public contracts](public-api.md); [exception catalogue](api-reference.md#handle-exceptions) |
| Dependency strategies, assurance and execution dispositions | [Concepts and decision table](concepts.md); [atomic architecture](../ARCHITECTURE.md) |
| Identity reservations and explanation accounting | [Planning and identity contracts](planning-and-identities.md) |
| Component ownership, concurrency and correctness | [Architecture](../ARCHITECTURE.md); [repository structure](repository-structure.md) |
| Native Runtime Enforcement Provider SPI 1.0 | [Provider development and enrollment](provider-development.md) |
| Evidence binding, replay protection and failure rules | [Atomic evidence admission](atomic-evidence-admission.md) |
| Retention defaults, capacities and collection | [Lifecycle reference](lifecycle-management.md) |
| Durable ownership, recovery and storage compatibility | [Durable authorities](durable-authorities.md) |
| Platform/interpreter matrix | [Supported configurations](capabilities.md) |
| Distribution identities, supported wheels and release security | [Distribution contracts](distribution.md) |
| Native variants, extras and upgrades | [Installation](installation.md); [distribution contracts](distribution.md) |
| Performance costs, measured conditions and headroom | [Performance characteristics](performance.md) |
| Known limitations and unsupported guarantees | [Operational limits](known-limitations.md) |
| Security reporting and deployment trust | [Security policy](../SECURITY.md) |
| Contributions, test boundaries and CI | [Contributing](../CONTRIBUTING.md); [framework tests](../agent_frameworks_tests/README.md); [CI scope](../ARCHITECTURE.md#continuous-integration) |
| Proposed release behavior and compatibility | [Release notes](release-notes.md); [changelog](../CHANGELOG.md) |
| Terminology | [Glossary](concepts.md#terms) |
| Licensing and redistribution | [License](../LICENSE); [notice](../NOTICE); [third-party notices](../THIRD_PARTY_NOTICES.md) |

Install the Python SDK with `python -m pip install context-coherence`. Reference availability does not constitute universal platform readiness, an external-effect guarantee or approval to publish packages. Validate the exact native variant and deployment boundary you intend to use.
