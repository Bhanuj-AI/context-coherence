# Report Security Issues

[06 — Reference](docs/reference.md) · [Explore documentation](docs/README.md)

Report suspected vulnerabilities privately to **contact@bhanuj.ai**, the maintainer contact in NOTICE. Include the affected source/artifact version, native features, platform, minimal synthetic reproduction and expected versus observed behavior. Do not send API keys, customer data, database contents or raw model conversations. Coordinate a safe exchange if additional evidence is needed.

The project currently has unpublished release candidates. A support commitment for published versions will be stated when a release is approved. No response-time or remediation SLA is promised.

## Understand Trust Boundaries

Co2 is a single-process coherence authority. Hosts supply complete accessible context, honest source versions and execution classifications. Reviewed native providers and the local kernel/filesystem are trusted within their documented boundaries. Co2 does not isolate arbitrary host code, authenticate remote evidence, discover hidden source changes or authorize external effects.

Runtime observation keeps conservative fallback. Stronger scoped assurance requires the existing native admission path; tracing, hooks, hashes or caller-provided completeness flags do not establish it. Native dependency updates require renewed compatibility and boundary tests.

Durability assumes one cooperating implementation/owner, qualified mounted storage, secure parent paths and explicit reconciliation. Overlay and network filesystems, file-synchronization directories, stale backups, cloned lineages and physical power loss are outside the supported guarantee. The documented EBS-backed ext4 qualification covers process recovery only; filesystem checks do not certify physical-local storage or power-loss/service-failure behavior. See [supported configurations](docs/capabilities.md) and [durable operations](docs/durable-authorities.md).

## Review Release Evidence

Release candidates require reviewed source inputs, locked dependencies, native-feature identity, clean installed-wheel tests, dependency/licence checks, archive audits and owner review. Automated checks are bounded evidence; passing them does not prove the absence of vulnerabilities, secrets or malicious dependencies.

Do not publish private design documents, execution transcripts, credentials or raw experimental archives. Publishing requires a separate owner decision and protected release process. See [distribution review](docs/distribution.md).
