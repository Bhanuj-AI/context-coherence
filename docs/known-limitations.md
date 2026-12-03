# Recognize Operational Limits

[06 — Reference](reference.md) · [Explore documentation](README.md)

Co2 depends on honest ordered source versions, complete accessible inputs and accurate execution classifications supplied by the host. It cannot detect unreported source changes, omitted semantic inputs or external model-provider state. Trusted structured declarations remain host assertions. Ordinary runtime reads do not establish arbitrary host-code isolation.

Plans are point-in-time classifications. They reserve no input revision, execute no work and authorize no side effect. Publication revalidates the complete captured snapshot. Historical records do not prove current validity or external execution outcomes. Exactly-once external effects and semantic equivalence are not provided.

Detailed explanations can grow quadratically or exponentially. The default 16 MiB causal-model budget rejects oversized detail before path materialisation; it is not an allocator/RSS quota. Explicitly enormous allowances can still exhaust memory. Lifecycle retention bounds Core-owned retained state, not caller/framework histories or total process memory. Default retention is unlimited.

Durability is a single-owner filesystem contract restricted to validated configurations. SQLite configuration alone does not qualify storage. Kernel/filesystem/administrator trust, secure paths and operational headroom remain necessary. Physical power loss, torn-write hardware behavior, stale-backup rollback, cloned authority lineages and noncooperating writers remain excluded. Recovery neither restores framework sessions nor recreates live provider installations/evidence.

Only standard GIL-enabled CPython builds are qualified. Native wheels are interpreter/platform specific; no stable binary ABI, `abi3`, free-threaded CPython or PyPy support is claimed. An available compiled feature does not prove its runtime or deployment is supported. See the [actual support matrix](capabilities.md).

EBS-backed x86_64 ext4 is qualified for the documented process-recovery tests. EBS storage is not instance-local physical media. Storage-service failure, physical power loss, cloud snapshot rollback and cloned authorities remain outside the qualified guarantee.
