"""Typed translation layer; the Rust core owns all decisions and mutable state."""
from __future__ import annotations

from collections.abc import Mapping, Sequence
from typing import Any, Self
from os import PathLike, fspath
from dataclasses import fields
from types import MappingProxyType

from . import _native
from ._models import (
    AuthorityReadiness, AuthorityStatus, HistoricalArtifact, HistoricalAttempt, HistoricalAttemptState, StorageStatistics,
    IdentityKind, ReservedIdentity, RetentionPolicy, LifecycleConfig, EngineStatistics, LifecycleStatistics, CapacityUsage,
    BrokerAccess, ExecutionEvidenceProvenance, Artifact, ArtifactDependency, ArtifactRef, ArtifactStatus, ArtifactSuperseded,
    ComputationRecord, ContextValidity, CurrentArtifactStatus, Declaration, DeclarationSource,
    Dependency, DependencyAssurance, DependencyProvenance, DependencyRef, DependencyStrategy,
    ExecutionKind, InvalidationCause, InvalidationReason, Invocation, Observation, OutputSubmission, Plan,
    ActionPlan, ActionPlanStep, ExplanationBudget, PlanAction, PlanPolicy, PlanReason, PlanReasonKind, PlanStep, Prerequisite,
    ResourceChanged, ResourceDependency, ResourceRef, SupersededArtifactStatus, VersionChange,
)


def _observation(value: Mapping[str, Any]) -> Observation:
    return Observation(value["resource"], value["version"], value["generation"])


def _ref(value: Mapping[str, Any]) -> DependencyRef:
    if value["kind"] == "resource":
        return ResourceRef(value["id"])
    if value["kind"] == "artifact":
        return ArtifactRef(value["id"])
    raise RuntimeError("Unknown dependency reference returned by the native core")


def _dep(value: Mapping[str, Any]) -> Dependency:
    if value["kind"] == "resource":
        return ResourceDependency(_observation(value["observation"]))
    if value["kind"] == "artifact":
        return ArtifactDependency(value["id"])
    raise RuntimeError("Unknown dependency returned by the native core")


def _declaration(value: Mapping[str, Any]) -> Declaration:
    return Declaration(DeclarationSource(value["source"]), tuple(_ref(x) for x in value["dependencies"]))


def _invocation(value: Mapping[str, Any]) -> Invocation:
    return Invocation(
        execution=ExecutionKind(value["execution"]), strategy=DependencyStrategy(value["strategy"]),
        attempt=value["attempt"], computation=value["computation"],
        dependencies=tuple(_dep(x) for x in value["dependencies"]),
    )


def _artifact(value: Mapping[str, Any]) -> Artifact:
    return Artifact(value["output"], value["id"], value["computation"], value["attempt"], value["value"])


def _evidence(value: Mapping[str, Any]) -> ExecutionEvidenceProvenance:
    return ExecutionEvidenceProvenance(
        value["provider"], value["enrollment_generation"], value["profile"], value["profile_version"],
        value["execution"], value["scope"], tuple(_ref(x) for x in value["mandatory"]),
        tuple(BrokerAccess(a["phase"], _ref(a["dependency"])) for a in value["accesses"]),
    )


def _record(value: Mapping[str, Any]) -> ComputationRecord:
    p = value["provenance"]
    provenance = DependencyProvenance(
        strategy=DependencyStrategy(p["strategy"]), assurance=DependencyAssurance(p["assurance"]),
        declaration=_declaration(p["declaration"]) if p["declaration"] is not None else None,
        observed=tuple(_ref(x) for x in p["observed"]), effective=tuple(_dep(x) for x in p["effective"]),
        evidence=_evidence(p["evidence"]) if p.get("evidence") is not None else None,
    )
    return ComputationRecord(_invocation(value["invocation"]), _artifact(value["artifact"]), provenance)


def _reason(value: Mapping[str, Any]) -> PlanReason:
    kind = PlanReasonKind(value["kind"])
    prereq = None
    if kind is PlanReasonKind.PREREQUISITE_NOT_READY:
        prereq = Prerequisite(value["computation"], value["output"], value["artifact"], PlanAction(value["action"]))
    return PlanReason(kind, prereq)


def _cause(value: Mapping[str, Any]) -> InvalidationCause:
    reason: InvalidationReason
    if value["kind"] == "resource_changed":
        reason = ResourceChanged(_observation(value["observed"]), _observation(value["current"]))
    elif value["kind"] == "artifact_superseded":
        reason = ArtifactSuperseded(value["artifact"], value["current"])
    else:
        raise RuntimeError("Unknown invalidation cause returned by the native core")
    return InvalidationCause(tuple(value["path"]), tuple(value["artifact_path"]), reason)


def _step(value: Mapping[str, Any]) -> PlanStep:
    return PlanStep(
        execution=ExecutionKind(value["execution"]), validity=ContextValidity(value["validity"]),
        reasons=tuple(_reason(x) for x in value["reasons"]), output=value["output"],
        assurance=DependencyAssurance(value["assurance"]), computation=value["computation"],
        artifact=value["artifact"], action=PlanAction(value["action"]),
        causes=tuple(_cause(x) for x in value["causes"]),
    )


def _serialize_declaration(value: Declaration | None) -> tuple[str, list[tuple[str, str]]] | None:
    if value is None:
        return None
    if not isinstance(value, Declaration) or not isinstance(value.source, DeclarationSource):
        raise TypeError("declaration must have a DeclarationSource")
    refs: list[tuple[str, str]] = []
    for ref in value.dependencies:
        if isinstance(ref, ResourceRef):
            refs.append(("resource", ref.id))
        elif isinstance(ref, ArtifactRef):
            refs.append(("artifact", ref.id))
        else:
            raise TypeError("declaration dependencies must be ResourceRef or ArtifactRef")
    return value.source.value, refs


class ScopedContext:
    """Controlled reads for an attempt; this does not isolate host code.

    The context retains the same authority as its parent even if the parent
    Python object is collected. It becomes unusable when the attempt completes.
    """

    def __init__(self, native: _native.NativeContext) -> None:
        self._native = native

    def resource(self, resource: str) -> Observation:
        """Record and return the captured observation; the host owns its data."""
        return _observation(self._native.resource(resource))

    def artifact(self, artifact: str) -> Artifact:
        """Read and record a captured, currently valid artifact."""
        return _artifact(self._native.artifact(artifact))


def _encode_config(config: LifecycleConfig | None) -> dict[str, Any] | None:
    encoded = None
    if config is not None:
        if not isinstance(config, LifecycleConfig) or type(config.managed_identities) is not bool:
            raise TypeError("config must be LifecycleConfig")
        encoded = {f.name: getattr(config, f.name) for f in fields(config)}
        for name, value in encoded.items():
            if name.startswith("max_") and value is not None and (type(value) is not int or value < 0):
                raise ValueError("capacity limits must be nonnegative integers or None")
        if config.retention is not None:
            if not isinstance(config.retention, RetentionPolicy) or any(type(x) is not int or x < 0 for x in (config.retention.historical_artifacts, config.retention.terminal_attempts)):
                raise ValueError("retention counts must be nonnegative integers")
            encoded["retention"] = (config.retention.historical_artifacts, config.retention.terminal_attempts)
    return encoded


class Coherence:
    """One isolated in-process authority, backed by one shared Rust instance.

    Instances have independent state. Threads may share an instance. State
    exists until all Python authority and scoped context references are gone;
    explicit closure invalidates every retained authority reference. Default instances are in-memory; optional durable creation/opening uses the same Rust authority. External work remains host-owned.
    """

    def __init__(self, config: LifecycleConfig | None = None) -> None:
        self._native = _native.NativeCoherence(_encode_config(config))

    @classmethod
    def create_durable(cls, path: str | PathLike[str], config: LifecycleConfig | None = None) -> Self:
        """Exclusively create a new local store; never reset an existing path."""
        instance = cls.__new__(cls)
        instance._native = _native.NativeCoherence.create_durable(fspath(path), _encode_config(config))
        return instance

    @classmethod
    def open_durable(cls, path: str | PathLike[str]) -> Self:
        """Recover an existing store; current decisions await explicit reconciliation."""
        instance = cls.__new__(cls)
        instance._native = _native.NativeCoherence.open_durable(fspath(path))
        return instance

    def close(self) -> None:
        """Release ownership and invalidate all contexts/provider references."""
        self._native.close()

    def __enter__(self) -> Self:
        if self.authority_status().readiness is AuthorityReadiness.CLOSED:
            raise _native.AuthorityClosedError("authority is closed")
        return self

    def __exit__(self, *args: object) -> None:
        self.close()

    def authority_status(self) -> AuthorityStatus:
        """Return readiness and any sources or providers awaiting recovery reconciliation."""
        value = self._native.authority_status()
        return AuthorityStatus(AuthorityReadiness(value["readiness"]), value["durable"], value["namespace"], value["boot"], tuple(value["pending_sources"]), tuple(value["pending_providers"]))

    def revoke_provider(self, provider: str) -> None:
        """Explicit owner decision; no runtime installation is restored."""
        self._native.revoke_provider(provider)

    def reconcile_source(self, resource: str, version: str) -> Observation:
        """Confirm matching source bytes/version and conservatively advance its generation."""
        return _observation(self._native.reconcile_source(resource, version))

    def historical_artifact(self, artifact: str) -> HistoricalArtifact:
        """Inspect committed retained history, including before recovery readiness."""
        value = self._native.historical_artifact(artifact)
        return HistoricalArtifact(_record(value["record"]) if value["record"] is not None else None, value["identity_fenced"])

    def historical_attempt(self, attempt: str) -> HistoricalAttempt:
        """Inspect retained attempt state, including during recovery.

        UNKNOWN_OR_COLLECTED does not prove that external work never ran.
        """
        value = self._native.historical_attempt(attempt)
        return HistoricalAttempt(HistoricalAttemptState(value["state"]), tuple(value["retained_artifacts"]))

    def storage_statistics(self) -> StorageStatistics:
        """Return durable storage measurements without requesting compaction."""
        return StorageStatistics(**self._native.storage_statistics(False))

    def compact(self) -> StorageStatistics:
        """Explicit VACUUM, while ready; needs additional disk and memory headroom."""
        return StorageStatistics(**self._native.storage_statistics(True))

    def new_identity(self, kind: IdentityKind) -> str:
        """Allocate an authority-bound, single-use identity; discard unused reservations."""
        if not isinstance(kind, IdentityKind): raise TypeError("kind must be IdentityKind")
        return self._native.new_identity(kind.value)

    def new_identities(self, kinds: Sequence[IdentityKind]) -> tuple[ReservedIdentity, ...]:
        """Reserve all requested kinds atomically, or none; empty requests are no-ops.

        Existing per-kind counters, capacity diagnostics and durable acknowledgement
        apply. Discard each unused reservation through ``discard_identity``.
        """
        requested = tuple(kinds)
        if any(not isinstance(kind, IdentityKind) for kind in requested):
            raise TypeError("every kind must be IdentityKind")
        values = self._native.new_identities([kind.value for kind in requested])
        return tuple(ReservedIdentity(kind, value) for kind, value in zip(requested, values, strict=True))

    def discard_identity(self, kind: IdentityKind, identity: str) -> None:
        """Release an unused reservation of the specified kind; do not discard an identity in use."""
        if not isinstance(kind, IdentityKind): raise TypeError("kind must be IdentityKind")
        self._native.discard_identity(kind.value, identity)

    def abandon(self, attempt: str) -> None:
        """Fence publication, without cancelling external inference or execution."""
        self._native.abandon(attempt)

    def collect(self) -> LifecycleStatistics:
        """Reclaim unreachable history/terminal state under the authority lock."""
        return _statistics(self._native.collect())

    def lifecycle_statistics(self) -> LifecycleStatistics:
        """Logical payload accounting and measured private-engine state, not process RSS."""
        return _statistics(self._native.lifecycle_statistics())

    def register_resource(self, resource: str, version: str) -> VersionChange:
        """Register the authoritative version supplied by the host."""
        return VersionChange(self._native.register_resource(resource, version))

    def begin(
        self, attempt: str, computation: str, *, resources: Sequence[str] = (),
        artifacts: Sequence[str] = (), strategy: DependencyStrategy = DependencyStrategy.INVOCATION_LEVEL,
        execution: ExecutionKind = ExecutionKind.UNKNOWN,
    ) -> Invocation:
        """Capture every accessible input; execution is unknown unless supplied."""
        if not isinstance(strategy, DependencyStrategy) or not isinstance(execution, ExecutionKind):
            raise TypeError("strategy and execution must be their enum types")
        if isinstance(resources, (str, bytes)) or isinstance(artifacts, (str, bytes)):
            raise TypeError("resources and artifacts must be sequences of identifiers")
        return _invocation(self._native.begin(attempt, computation, list(resources), list(artifacts), (strategy.value, execution.value)))

    def context(self, attempt: str) -> ScopedContext:
        """Return scoped access for an active attempt; this is not a sandbox."""
        return ScopedContext(self._native.context(attempt))

    def complete(self, attempt: str, artifact: str, value: bytes) -> ComputationRecord:
        """Atomically publish the default output after validating the snapshot."""
        if not isinstance(value, bytes):
            raise TypeError("artifact value must be bytes")
        return _record(self._native.complete(attempt, artifact, value))

    def complete_outputs(self, attempt: str, outputs: Sequence[OutputSubmission]) -> tuple[ComputationRecord, ...]:
        """Atomically validate and register all outputs of an invocation."""
        encoded: list[tuple[str, str, bytes, tuple[str, list[tuple[str, str]]] | None]] = []
        for output in outputs:
            if not isinstance(output, OutputSubmission) or not isinstance(output.value, bytes):
                raise TypeError("outputs must be OutputSubmission values containing bytes")
            encoded.append((output.output, output.artifact, output.value, _serialize_declaration(output.declaration)))
        return tuple(_record(value) for value in self._native.complete_outputs(attempt, encoded))

    def record(self, artifact: str) -> ComputationRecord:
        """Return an immutable historical record; this is not a validity check."""
        return _record(self._native.record(artifact))

    def artifact_status(self, artifact: str) -> ArtifactStatus:
        """Return the current validity or supersession of a historical artifact."""
        value = self._native.artifact_status(artifact)
        if value["kind"] == "current":
            return CurrentArtifactStatus(ContextValidity(value["validity"]))
        if value["kind"] == "superseded":
            return SupersededArtifactStatus(value["current"])
        raise RuntimeError("Unknown artifact status returned by the native core")

    def plan(self, policy: PlanPolicy = PlanPolicy(), *, budget: ExplanationBudget = ExplanationBudget()) -> Plan:
        """Return a point-in-time plan; the default forbids probabilistic replay."""
        if not isinstance(policy, PlanPolicy) or type(policy.allow_probabilistic_recomputation) is not bool:
            raise TypeError("policy must be a PlanPolicy with a boolean option")
        return Plan(tuple(_step(value) for value in self._native.plan(policy.allow_probabilistic_recomputation, _budget_bytes(budget))))

    def plan_actions(self, policy: PlanPolicy = PlanPolicy()) -> ActionPlan:
        """Return dispositions with the same validity/policy checks, without causal path vectors.

        Use ``explain_artifact`` for complete causes of a current output or ``plan``
        for all detailed paths. No inspection or plan grants execution permission.
        """
        if not isinstance(policy, PlanPolicy) or type(policy.allow_probabilistic_recomputation) is not bool:
            raise TypeError("policy must be a PlanPolicy with a boolean option")
        return ActionPlan(tuple(ActionPlanStep(
            execution=ExecutionKind(v["execution"]), validity=ContextValidity(v["validity"]),
            reasons=tuple(_reason(r) for r in v["reasons"]), output=v["output"],
            assurance=DependencyAssurance(v["assurance"]), computation=v["computation"],
            artifact=v["artifact"], action=PlanAction(v["action"])
        ) for v in self._native.plan_actions(policy.allow_probabilistic_recomputation)))

    def explain_artifact(self, artifact: str, policy: PlanPolicy = PlanPolicy(), *, budget: ExplanationBudget = ExplanationBudget()) -> PlanStep:
        """Inspect complete causes for one current output. Superseded IDs raise StaleDependencyError."""
        if not isinstance(policy, PlanPolicy) or type(policy.allow_probabilistic_recomputation) is not bool:
            raise TypeError("policy must be a PlanPolicy with a boolean option")
        return _step(self._native.explain_artifact(artifact, policy.allow_probabilistic_recomputation, _budget_bytes(budget))[0])


def _budget_bytes(budget: ExplanationBudget) -> int:
    if not isinstance(budget, ExplanationBudget):
        raise TypeError("budget must be ExplanationBudget")
    if type(budget.max_bytes) is not int or not 0 <= budget.max_bytes <= (1 << 64) - 1:
        raise ValueError("max_bytes must be an unsigned 64-bit integer")
    return budget.max_bytes


def _statistics(value: Mapping[str, Any]) -> LifecycleStatistics:
    data = dict(value)
    data["engine"] = EngineStatistics(**data["engine"])
    data["capacities"] = MappingProxyType({k: CapacityUsage(*v) for k,v in data["capacities"].items()})
    return LifecycleStatistics(**data)
