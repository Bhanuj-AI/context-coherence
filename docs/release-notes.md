# Review Release Notes

[06 — Reference](reference.md) · [Explore documentation](README.md)

## 0.2.0 — Proposed, Unpublished

Proposed `context-coherence` 0.2.0 adds explicit dependency equivalence while retaining
`co2` imports, strict ordinary constructors and host-owned execution. Published
v0.1.1 remains unchanged; installing it does not provide these APIs. Release approval
and the existing exact-commit qualification/publication gates remain separate.

- Opt-in `ArtifactVersion` and trusted deterministic `ExactBytes` contracts.
- Separate generation/value/continuity/mandatory-guard revisions (G/V/C/M), immutable
  witnesses, full capture validation and explicit atomic reuse reconciliation.
- Witness-aware retention, capacity controls and typed Python inspection/errors.
- LangGraph deterministic contract forwarding; existing OpenAI, ADK and Claude
  adapters consume injected authorities with host-owned deterministic SDK consumers.
- Experimental fresh-store durable equivalence through the existing optional native
  persistence build. Strict durable authorities retain their format and semantics.

Ordinary `Coherence()`, `begin`, publication and planning remain strict. Planning
never reconciles automatically. ExactBytes applies only to trusted deterministic
consumers; published probabilistic outputs may be inputs, but inference remains
probabilistic. Human approvals, effects, blocked prerequisites and mandatory history
retain their restrictions. RuntimeObservedFallback is unchanged.

Memory equivalence is included in the SQLite-free base build. Private variants keep
PEP 440 local versions, for example `0.2.0+native.persistence.expression`; they are
not public-index artifacts. LangGraph remains 1.2.24; the LangSmith 0.16.11 and LangGraph SDK 0.4.16
security updates replace vulnerable orjson with upstream meteorjson. Other Python
pins, native dependencies and provider SPI remain unchanged. Co2-owned Rust package versions align to 0.2.0; SPI contract
version remains 1.0. Existing strict stores are not converted to equivalence stores.

The codec-3 equivalence store is explicitly experimental and requires matching
readers, source/provider reconciliation and boot-local recovery acknowledgment.
Bounded actual process-kill qualification on macOS ARM64/APFS and Linux ARM64/ext4
is reused unchanged. Earlier strict x86_64/EBS-ext4 evidence is accepted supporting
evidence; an equivalence-specific x86_64 fault campaign was not run and is not a
release blocker. Physical power loss, storage-service failure, cloned lineages and
framework-session recovery remain outside the guarantee.

See [equivalence contracts](dependency-equivalence.md), [Python API](python-sdk.md),
[framework boundaries](framework-equivalence.md), [durable limits](durable-equivalence.md)
and [configuration matrix](capabilities.md). Historical benchmarks retain their original
source/build cohorts and are not presented as measurements of 0.2.0 wheels.

## 0.1.1 — Published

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
