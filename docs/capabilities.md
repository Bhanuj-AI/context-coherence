# Check Supported Configurations

[06 — Reference](reference.md) · [Explore documentation](README.md)

Co2 reports context validity and planning dispositions. The host owns execution, source truth and external effects. This matrix separates implemented interfaces from configurations actually executed on the recorded validation hosts. CI configuration is a validation target, not evidence that a remote job ran.

## Choose Authority Mode

| Configuration | Implemented contract | Executed qualification |
| --- | --- | --- |
| Rust memory | Default; one process; serialized authority operations | Rust 1.95.0 on macOS ARM64 and native Linux ARM64/x86_64. |
| Python memory | Standard GIL-enabled CPython 3.11–3.14 | Native Linux ARM64 and x86_64: 3.11.18, 3.12.16, 3.13.18 and 3.14.6 clean wheels, SDK tests, parity and quickstart. macOS ARM64: 3.14.6 SDK/framework/provider regressions. |
| Rust durable | `persistence-sqlite`; shared domain rules and recovery driver | macOS 26.6.2 ARM64/local APFS; native Linux GNU/glibc 2.36, Debian 12: ARM64 kernel 6.12.76 with ext4; x86_64 EC2 m6i.xlarge, kernel 6.1.0-54-cloud-amd64 with dedicated 20 GiB EBS-backed ext4. |
| Python durable | Native `persistence`; standard CPython 3.14 only | 3.14.6 on the qualified macOS/APFS and Linux/ext4 boundaries. Other minors reject durable builds/construction. |
| Other architectures/platforms | Memory jobs can be configured separately | Native Linux x86_64 qualification passed on the documented EC2 host. Configured CI is not a passing result. Windows, PyPy and free-threaded CPython are unvalidated. |
| Compiler/build | Declared Rust/Cargo minimum 1.95; exact native locks | Clean isolated Rust 1.95.0 qualification; pinned PyO3 0.29.0. Interpreter/platform-specific wheels; no stable native ABI or `abi3` claim. |

Linux ext4 qualification used a native ARM64 VM and a separate native x86_64 EC2 host; neither result is inferred from cross-compilation or emulation. The x86_64 run uses an EBS-backed ext4 filesystem, not instance-local physical storage. Container root overlay and tmpfs were explicitly rejected. Containerisation alone does not qualify storage. Core checks writable filesystem state, the exact kernel mount identity and ext4 type; unsafe/unvalidated journaling options reject. SQLite temporary storage must satisfy the same supported-local-filesystem boundary. Underlying storage-service/device acknowledgements and administrative trust remain deployment responsibilities.

Only the listed configurations were executed on the recorded local/remote hosts. Hosted CI definitions and additional distributions/kernels require independent execution. See [durable requirements](durable-authorities.md) and [installation variants](installation.md). Installing an extra cannot activate a missing native feature.

## Enable Integrations

| Surface | Availability | Boundary |
| --- | --- | --- |
| Base Python SDK | No framework, model-provider, SQLite or runtime-provider dependency required | Immutable snapshots; native operations release the GIL but share an authority mutex. |
| LangGraph | `langgraph` Python extra | Host routing/checkpoints stay separate from Co2 authority. |
| OpenAI Agents SDK | `openai-agents` extra | Bounded attempts; no restoration from agent sessions. |
| Google ADK | `google-adk` extra | Accessible session context must be supplied explicitly. |
| Claude Agent SDK | `claude-agents` extra; documented CLI/runtime requirements | Bounded fresh-session configuration; no isolation claim from subprocess execution. |
| Synthetic LLM experiment | `llm-example` extra | Mock validation is reproducible; live calls require explicit opt-in, credentials and limits. |
| Wasmtime reference | Native `wasmtime-provider` plus `wasmtime-reference` Python extra | Reviewed broker-only Wasm profile; local trusted embedding, no network/LLM execution. |
| Bounded expression reference | Native `expression-provider` | Independently mediated bounded expressions; no Wasmtime dependency. |
| Both reference providers | Native `reference-providers` | Check `co2.runtime.available_provider_implementations()`; a compiled factory does not prove its runtime is available. |
| Provider SPI | Native Rust source contract 1.0 | Privileged reviewed implementation code; no arbitrary Python evidence/plugin admission. |

Extras install Python packages; they cannot enable missing native wheel features. All framework adapters preserve `RuntimeObservedFallback`; hooks, events and state access do not establish complete isolation. Dependency pins and integration-specific assumptions appear in the linked [SDK](python-sdk.md) and framework guides.

## Size Workloads

The native safety regression exercises a 10,000-node chain on a 512 KiB caller stack through construction, cold validation, replacement, collection and planning. A durable reconstruction regression exercises 1,800 chained outputs. These are tested cases, not graph-size or throughput promises. Heap capacity, identifier sizes, retained histories and durable mutation costs still constrain applications.

Detailed plans and individual explanations default to a 16 MiB causal-model budget. Highly connected graphs can have exponentially many explanation paths even when the graph is small. Oversized calls reject before path materialisation; complete successful results retain deterministic ordering. Use lightweight action plans for routing and targeted inspection for diagnosis. See [budget accounting](planning-and-identities.md#budget-explanation-volume).

`LifecycleConfig.bounded()` limits retained authority state and managed reservations, not total process memory. A plan does not reserve inputs. Publication still validates the complete captured snapshot under the authority lock.

## Unsupported Boundaries

Co2 does not provide automatic execution, arbitrary host-code isolation, external model-state completeness, exactly-once effects, framework checkpoint recovery, distributed authority coordination or remote attestation. Durable recovery does not restore provider trust. Stale backups, cloned authority lineages, network filesystems, file-synchronization directories and noncooperating writers are outside the restart guarantee. Physical power loss and untested filesystem/platform behavior are unverified.

Package publication and universal platform readiness are not asserted. Reproduce the commands in the [SDK guide](python-sdk.md), [provider guide](provider-development.md) and [framework test guide](../agent_frameworks_tests/README.md) for your configuration.

The EBS-backed x86_64 qualification validates cooperative ownership, real process death/SIGKILL and recovery, transaction/fault boundaries, reconciliation and replay on the specified filesystem. It does not validate physical power loss, EBS service failure/availability, snapshot rollback, cloned lineages or instance-local physical media. Filesystem/mount checks cannot establish backing-device durability. The private mount namespace used by the validation harness is test infrastructure, not a Co2 runtime or isolation feature.

## Availability

| Distribution | Dependency Equivalence |
|---|---|
| Published Python SDK v0.1.1 | Not available |
|  v0.2.0 Rust/Python memory | Supported opt-in contracts; release candidate not published |
|  v0.2.0 Python SDK | Explicit opt-in memory and experimental durable factories |
| Durable authorities | Experimental native/source SDK factories; optional persistence build |
| Source framework integration | Optional LangGraph contract forwarding; existing model adapters consume injected authorities with host SDK deterministic consumers |

Enable Rust feature `dependency-equivalence` and create a fresh in-memory authority
with `Coherence::with_dependency_equivalence(LifecycleConfig::default(), EquivalenceLimits::default())`.
Ordinary constructors preserve strict defaults. Source Python APIs use explicit factories and the existing optional persistence native build. This is not a provider SPI capability; the  version is 0.2.0, not yet published.

See [dependency equivalence](dependency-equivalence.md) for frozen contracts, revision floors and lifecycle limitations.

Experimental native durable equivalence additionally requires
`experimental-durable-equivalence`, fresh equivalence stores and explicit recovery
acknowledgment. No strict-store conversion or published durable-equivalence package is provided. See
[compatibility and qualification limits](durable-equivalence.md).
