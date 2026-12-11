# Read 0.1.1 Release Notes

[06 — Reference](reference.md) · [Explore documentation](README.md)

**Co2 0.1.1** is a documentation-focused patch. It expands SDK and provider docstrings, explains executable examples and updates release versions; computation behavior and provider SPI 1.0 are unchanged.

## Previous Release: 0.1.0

**Co2 0.1.0** introduced the `context-coherence` Python distribution. Install it with `python -m pip install context-coherence` and import `co2`. The public base package provides in-memory coherence with optional framework dependencies.

## Use Existing Capabilities

The Rust authority tracks resource/artifact dependencies, preserves immutable execution provenance and rejects stale or conflicting publication atomically. The typed Python SDK and optional framework integrations call that same authority. Hosts retain source truth, execution, routing and external effects.

Execution-aware plans distinguish reuse, refresh, recomputation, human revalidation, blocking and escalation. Probabilistic recomputation requires explicit policy permission. Ordinary runtime observation retains conservative fallback; scoped enforcement remains limited to reviewed native providers.

## Compatibility

Detailed plans and artifact explanations now default to a 16 MiB causal-model budget. Oversized calls raise the typed budget error without returning partial detail. Use action plans or targeted inspection, or deliberately increase the allowance with memory headroom. The Rust error enum has an additional variant requiring downstream exhaustive matches to be updated.

Native feature builds use explicit private local versions. Only the lightweight base distribution and source archive belong on the public package index. Extras cannot activate missing native features. See [installation and upgrade contracts](installation.md).

The binding security update uses PyO3 0.29.0; domain contracts, storage schema/codecs and provider SPI 1.0 remain unchanged. Linux durable operation is restricted to the documented native ARM64 or x86_64/glibc/ext4 boundaries, including explicit EBS-backed process-recovery qualification. Other filesystems and unvalidated architectures remain unsupported for durability.

## Confirm Release Gates

Review the [configuration matrix](capabilities.md), [known limitations](known-limitations.md), [security policy](../SECURITY.md), [licence](../LICENSE) and [third-party notices](../THIRD_PARTY_NOTICES.md). Candidate hashes/provenance and actual validation reports must accompany owner review. Configured CI jobs and unexecuted live tests are not passing evidence. Repository provenance, protected review settings and publication approval require separate confirmation.
