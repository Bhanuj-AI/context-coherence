"""Optional LangGraph node boundary using only Co2's public Python SDK.

The host owns graph routing, resource reads, node execution and decisions. This
module does not create or run a graph, discover dependencies, or restore state.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from uuid import uuid4
from contextlib import suppress
from co2 import IdentityKind, Co2Error

from langchain_core.runnables import RunnableConfig

from co2 import (
    Coherence, ComputationRecord, ContextValidity, CurrentArtifactStatus,
    Declaration, DependencyStrategy, ExecutionKind, Invocation, OutputSubmission, Plan,
    PlanAction, PlanPolicy, PlanStep, ResourceDependency, ResourceRef, ScopedContext,
    SupersededArtifactStatus, TrustedOutputContract, UnknownArtifactError, VersionChange,
)


class LangGraphIntegrationError(RuntimeError):
    """Base class for adapter boundary errors."""


class UnsupportedRecoveryError(LangGraphIntegrationError):
    """Graph state is not bound to this live authority/session, or is obsolete."""


class ResourceVersionMismatchError(LangGraphIntegrationError):
    """A host-provided source version differs from the Co2 invocation snapshot."""


class NodeNotEligibleError(LangGraphIntegrationError):
    """Co2's current plan does not permit this graph node to run or reuse."""


class UnsafeExecutionError(LangGraphIntegrationError):
    """The adapter does not execute side effects, human decisions or unknown work."""


@dataclass(frozen=True, slots=True)
class NodeResult:
    """Mapping of a graph-node run to its immutable Co2 execution record."""
    session_id: str
    thread_id: str
    node: str
    computation: str
    attempt: str
    artifact: str
    record: ComputationRecord


NodeWork = Callable[[ScopedContext, Invocation], bytes]


class LangGraphAdapter:
    """One graph thread and one live Co2 namespace; the host owns orchestration.

    An optional shared Coherence may be supplied, but each adapter namespaces
    resource and computation IDs and generates authority-issued single-use attempt/artifact IDs.
    A session cannot be reconstructed from a LangGraph checkpoint.
    """

    def __init__(self, thread_id: str, *, coherence: Coherence | None = None) -> None:
        if not isinstance(thread_id, str) or not thread_id:
            raise ValueError("thread_id must be a nonempty string")
        self._thread_id = thread_id
        self._session_id = uuid4().hex
        self._prefix = f"co2.langgraph/{self._session_id}/"
        self._core = coherence if coherence is not None else Coherence()

    @property
    def session_id(self) -> str:
        """Store this opaque token in graph state; it is not a security token."""
        return self._session_id

    @property
    def thread_id(self) -> str:
        return self._thread_id

    def _assert_binding(self, session_id: str, config: RunnableConfig) -> None:
        configurable = config.get("configurable") or {}
        if session_id != self._session_id or configurable.get("thread_id") != self._thread_id:
            raise UnsupportedRecoveryError("graph state or thread is not bound to this live Co2 session")

    def computation_id(self, node: str) -> str:
        """Return the session-namespaced Co2 computation identifier for a node."""
        if not isinstance(node, str) or not node:
            raise ValueError("node must be a nonempty string")
        return f"{self._prefix}node/{node}"

    def resource_id(self, resource: str) -> str:
        """Return the session-namespaced identifier for a host-owned resource."""
        if not isinstance(resource, str) or not resource:
            raise ValueError("resource must be a nonempty string")
        return f"{self._prefix}resource/{resource}"

    def resource_ref(self, resource: str) -> ResourceRef:
        """Create a declaration reference to the namespaced host resource."""
        return ResourceRef(self.resource_id(resource))

    def register_resource(self, resource: str, version: str) -> VersionChange:
        """Host reports a source version in authoritative order; no discovery occurs."""
        return self._core.register_resource(self.resource_id(resource), version)

    def _owned_record(self, node: str, artifact: str) -> ComputationRecord:
        try:
            record = self._core.record(artifact)
            status = self._core.artifact_status(artifact)
        except UnknownArtifactError as exc:
            raise UnsupportedRecoveryError("artifact is absent from this live Co2 authority") from exc
        if record.artifact.computation != self.computation_id(node):
            raise UnsupportedRecoveryError("artifact does not belong to the expected node and session")
        if isinstance(status, SupersededArtifactStatus):
            raise UnsupportedRecoveryError("graph state references a superseded artifact")
        return record

    def validate_snapshot(self, session_id: str, config: RunnableConfig, artifacts: Mapping[str, str]) -> None:
        """Check graph-state bindings at host-selected safe boundaries.

        Stale current artifacts are permitted for planning. Unknown, cross-session
        and superseded records are rejected. This does not restore missing state.
        """
        self._assert_binding(session_id, config)
        # Call only at a quiescent graph boundary. A missing or older graph
        # update must not be mistaken for a recovered Co2 authority.
        prefix = self._prefix + "node/"
        steps = self.plan(session_id, config).steps
        if any(step.output != "default" for step in steps):
            raise UnsupportedRecoveryError("multi-output state is outside this adapter's supported boundary")
        expected = {step.computation.removeprefix(prefix): step.artifact for step in steps}
        if dict(artifacts) != expected:
            raise UnsupportedRecoveryError("graph artifact bindings do not match this live Co2 session")
        for node, artifact in artifacts.items():
            self._owned_record(node, artifact)

    def plan(self, session_id: str, config: RunnableConfig, *, policy: PlanPolicy = PlanPolicy()) -> Plan:
        """Inspect current dispositions for this adapter session; the host chooses what to run."""
        self._assert_binding(session_id, config)
        plan = self._core.plan(policy)
        return Plan(tuple(step for step in plan.steps if step.computation.startswith(self._prefix + "node/")))

    def _step(self, node: str, session_id: str, config: RunnableConfig, policy: PlanPolicy) -> PlanStep | None:
        # A single default output per graph node is supported by this adapter.
        return next((step for step in self.plan(session_id, config, policy=policy).steps
                     if step.computation == self.computation_id(node) and step.output == "default"), None)

    def reuse(self, session_id: str, config: RunnableConfig, *, node: str, artifact: str, policy: PlanPolicy = PlanPolicy()) -> ComputationRecord:
        """Return a current reusable artifact, without executing its node."""
        self._assert_binding(session_id, config)
        record = self._owned_record(node, artifact)
        status = self._core.artifact_status(artifact)
        step = self._step(node, session_id, config, policy)
        if not isinstance(status, CurrentArtifactStatus) or status.validity is not ContextValidity.VALID or step is None or step.artifact != artifact or step.action is not PlanAction.REUSE:
            raise NodeNotEligibleError(f"node {node!r} is not reusable")
        return record

    def _prepare(self, session_id: str, config: RunnableConfig, *, node: str,
                 versions: Mapping[str, str], artifacts: Sequence[tuple[str, str]],
                 execution: ExecutionKind, strategy: DependencyStrategy,
                 policy: PlanPolicy, historical: bool, contract: TrustedOutputContract | None = None) -> Invocation:
        self._assert_binding(session_id, config)
        if historical:
            if execution not in (ExecutionKind.HUMAN_DECISION, ExecutionKind.SIDE_EFFECTING_OPERATION, ExecutionKind.IRREVERSIBLE_OPERATION):
                raise UnsafeExecutionError("historical-only registration requires a human or effect classification")
        elif execution not in (ExecutionKind.DETERMINISTIC, ExecutionKind.READ_ONLY_OBSERVATION, ExecutionKind.PROBABILISTIC_REASONING):
            raise UnsafeExecutionError("the adapter cannot execute human decisions, effects, or unknown work")
        current = self._step(node, session_id, config, policy)
        if current is not None:
            if historical:
                raise UnsafeExecutionError("historical effect or decision records cannot be replayed by the adapter")
            if current.action not in (PlanAction.RECOMPUTE, PlanAction.REFRESH):
                raise NodeNotEligibleError(f"node {node!r} has disposition {current.action.value}")
        for upstream, artifact in artifacts:
            self.reuse(session_id, config, node=upstream, artifact=artifact, policy=policy)
        version_snapshot = dict(versions)
        namespaced = {self.resource_id(name): value for name, value in version_snapshot.items()}
        if contract is not None and contract.output != "default":
            raise ValueError("LangGraph nodes support only the default output contract")
        attempt = self._core.new_identity(IdentityKind.ATTEMPT)
        try:
            inputs = tuple(artifact for _, artifact in artifacts)
            if contract is None:
                invocation = self._core.begin(attempt, self.computation_id(node), resources=tuple(namespaced),
                    artifacts=inputs, strategy=strategy, execution=execution)
            else:
                invocation = self._core.begin_contracted(attempt, self.computation_id(node), resources=tuple(namespaced),
                    artifacts=inputs, strategy=strategy, execution=execution, contracts=(contract,))
        except BaseException:
            with suppress(Co2Error): self._core.discard_identity(IdentityKind.ATTEMPT,attempt)
            raise
        observed = {dep.observation.resource: dep.observation.version for dep in invocation.dependencies if isinstance(dep, ResourceDependency)}
        if observed != namespaced:
            self._core.abandon(invocation.attempt)
            raise ResourceVersionMismatchError("host resource versions do not match the Co2 invocation snapshot")
        return invocation

    def _finish(self, node: str, invocation: Invocation, value: bytes, declaration: Declaration | None) -> NodeResult:
        artifact = self._core.new_identity(IdentityKind.ARTIFACT)
        try:
            record = self._core.complete_outputs(invocation.attempt, [OutputSubmission("default", artifact, value, declaration)])[0]
        except BaseException:
            with suppress(Co2Error): self._core.discard_identity(IdentityKind.ARTIFACT,artifact)
            with suppress(Co2Error): self._core.abandon(invocation.attempt)
            raise
        return NodeResult(self._session_id, self._thread_id, node, invocation.computation, invocation.attempt, artifact, record)

    def run_node(self, session_id: str, config: RunnableConfig, *, node: str,
                 versions: Mapping[str, str], artifacts: Sequence[tuple[str, str]] = (),
                 execution: ExecutionKind = ExecutionKind.UNKNOWN,
                 strategy: DependencyStrategy = DependencyStrategy.INVOCATION_LEVEL,
                 declaration: Declaration | None = None, policy: PlanPolicy = PlanPolicy(),
                 contract: TrustedOutputContract | None = None, work: NodeWork) -> NodeResult:
        """Run host-supplied safe work and atomically register its successful output.

        An optional contract is forwarded unchanged to the native authority.
        It requires an equivalence-enabled authority and deterministic consumer;
        use actual artifact IDs and namespaced mandatory resource IDs. The host
        owns assessment and reconciliation through its injected Coherence.
        A failed callback or stale registration is propagated; a graph retry
        must call this method again, which creates fresh attempt/artifact IDs.
        """
        invocation = self._prepare(session_id, config, node=node, versions=versions, artifacts=artifacts,
            execution=execution, strategy=strategy, policy=policy, historical=False, contract=contract)
        try:
            value = work(self._core.context(invocation.attempt), invocation)
            if not isinstance(value, bytes):
                raise TypeError("node work must return bytes")
            return self._finish(node, invocation, value, declaration)
        except BaseException:
            with suppress(Co2Error): self._core.abandon(invocation.attempt)
            raise

    def record_historical(self, session_id: str, config: RunnableConfig, *, node: str,
                          versions: Mapping[str, str], artifacts: Sequence[tuple[str, str]] = (),
                          execution: ExecutionKind, value: bytes) -> NodeResult:
        """Register one host-supplied historical decision/effect; execute nothing.

        This records the host's assertion, not proof that an external effect ran.
        Re-registration through this convenience method is deliberately denied.
        """
        if not isinstance(value, bytes):
            raise TypeError("historical result must be bytes")
        invocation = self._prepare(session_id, config, node=node, versions=versions, artifacts=artifacts,
            execution=execution, strategy=DependencyStrategy.INVOCATION_LEVEL, policy=PlanPolicy(), historical=True)
        return self._finish(node, invocation, value, None)
