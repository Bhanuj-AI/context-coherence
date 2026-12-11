"""Optional, in-process OpenAI Agents SDK boundary over the public Co2 SDK.

The host owns agent configuration, execution choices, source versions and effects.
No agent trace, callback or model output establishes dependency completeness.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from typing import Any
from uuid import uuid4
from contextlib import suppress
from co2 import IdentityKind, Co2Error

from agents import Agent, RunConfig, Runner

from co2 import (
    Coherence, ComputationRecord, ContextValidity, CurrentArtifactStatus, Declaration,
    DependencyStrategy, ExecutionKind, Invocation, OutputSubmission, Plan, PlanAction,
    PlanPolicy, PlanStep, ResourceDependency, ResourceRef, ScopedContext,
    SupersededArtifactStatus, UnknownArtifactError, VersionChange,
)


class AgentsIntegrationError(RuntimeError):
    """Base error for this optional integration."""


class SessionMismatchError(AgentsIntegrationError):
    """A session or artifact does not belong to this live adapter."""


class ResourceVersionMismatchError(AgentsIntegrationError):
    """The supplied resource versions differ from the captured snapshot."""


class AgentNotEligibleError(AgentsIntegrationError):
    """The current Co2 plan does not permit this execution or reuse."""


class UnsafeAgentError(AgentsIntegrationError):
    """The adapter does not run effects, decisions, tools or handoffs."""


@dataclass(frozen=True, slots=True)
class AgentResult:
    session_id: str
    agent: str
    computation: str
    attempt: str
    artifact: str
    record: ComputationRecord


InputBuilder = Callable[[ScopedContext, Invocation], str]
OutputEncoder = Callable[[Any], bytes]


class OpenAIAgentsAdapter:
    """One live session and namespace. The host owns agent and source lifecycles.

    Supports one output and one tool-free, handoff-free Runner turn per attempt.
    Sessions are not SDK conversation sessions or recoverable checkpoints.
    """
    def __init__(self, *, coherence: Coherence | None = None) -> None:
        self._core = coherence if coherence is not None else Coherence()
        self._session_id = uuid4().hex
        self._prefix = f"co2.openai-agents/{self._session_id}/"

    @property
    def session_id(self) -> str:
        return self._session_id

    def _assert_session(self, session_id: str) -> None:
        if session_id != self._session_id:
            raise SessionMismatchError("session does not belong to this live Co2 authority")

    def computation_id(self, agent: str) -> str:
        """Return the session-namespaced Co2 computation identifier for a agent."""
        if not isinstance(agent, str) or not agent:
            raise ValueError("agent must be a nonempty string")
        return f"{self._prefix}agent/{agent}"

    def resource_id(self, resource: str) -> str:
        """Return the session-namespaced identifier for a host-owned resource."""
        if not isinstance(resource, str) or not resource:
            raise ValueError("resource must be a nonempty string")
        return f"{self._prefix}resource/{resource}"

    def resource_ref(self, resource: str) -> ResourceRef:
        """Create a declaration reference to the namespaced host resource."""
        return ResourceRef(self.resource_id(resource))

    def register_resource(self, resource: str, version: str) -> VersionChange:
        return self._core.register_resource(self.resource_id(resource), version)

    def plan(self, session_id: str, *, policy: PlanPolicy = PlanPolicy()) -> Plan:
        """Inspect current dispositions for this adapter session; the host chooses what to run."""
        self._assert_session(session_id)
        full = self._core.plan(policy)
        return Plan(tuple(s for s in full.steps if s.computation.startswith(self._prefix + "agent/")))

    def _step(self, session_id: str, agent: str, policy: PlanPolicy) -> PlanStep | None:
        return next((s for s in self.plan(session_id, policy=policy).steps
                     if s.computation == self.computation_id(agent) and s.output == "default"), None)

    def reuse(self, session_id: str, *, agent: str, artifact: str,
              policy: PlanPolicy = PlanPolicy()) -> ComputationRecord:
        """Return a current agent artifact only when ownership, validity, and the plan permit reuse."""
        self._assert_session(session_id)
        try:
            record = self._core.record(artifact)
            status = self._core.artifact_status(artifact)
        except UnknownArtifactError as exc:
            raise SessionMismatchError("artifact is absent from this live authority") from exc
        if record.artifact.computation != self.computation_id(agent) or isinstance(status, SupersededArtifactStatus):
            raise SessionMismatchError("artifact is foreign or superseded")
        step = self._step(session_id, agent, policy)
        if not isinstance(status, CurrentArtifactStatus) or status.validity is not ContextValidity.VALID or step is None or step.artifact != artifact or step.action is not PlanAction.REUSE:
            raise AgentNotEligibleError(f"agent {agent!r} is not reusable")
        return record

    def _prepare(self, session_id: str, agent: str, versions: Mapping[str, str],
                 artifacts: Sequence[tuple[str, str]], execution: ExecutionKind,
                 strategy: DependencyStrategy, policy: PlanPolicy, historical: bool) -> Invocation:
        self._assert_session(session_id)
        if historical:
            if execution not in (ExecutionKind.HUMAN_DECISION, ExecutionKind.SIDE_EFFECTING_OPERATION, ExecutionKind.IRREVERSIBLE_OPERATION):
                raise UnsafeAgentError("historical records require human or effect classification")
        elif execution not in (ExecutionKind.DETERMINISTIC, ExecutionKind.READ_ONLY_OBSERVATION, ExecutionKind.PROBABILISTIC_REASONING):
            raise UnsafeAgentError("the adapter cannot execute unknown, human or effect work")
        step = self._step(session_id, agent, policy)
        if step is not None:
            if historical:
                raise UnsafeAgentError("historical human or effect records cannot be replayed")
            if step.action not in (PlanAction.RECOMPUTE, PlanAction.REFRESH):
                raise AgentNotEligibleError(f"agent {agent!r} has disposition {step.action.value}")
        for upstream, artifact in artifacts:
            self.reuse(session_id, agent=upstream, artifact=artifact, policy=policy)
        namespaced = {self.resource_id(name): value for name, value in dict(versions).items()}
        attempt = self._core.new_identity(IdentityKind.ATTEMPT)
        try:
            invocation = self._core.begin(attempt, self.computation_id(agent), resources=tuple(namespaced),
                                          artifacts=tuple(a for _, a in artifacts), strategy=strategy, execution=execution)
        except BaseException:
            with suppress(Co2Error): self._core.discard_identity(IdentityKind.ATTEMPT,attempt)
            raise
        observed = {d.observation.resource: d.observation.version for d in invocation.dependencies if isinstance(d, ResourceDependency)}
        if observed != namespaced:
            self._core.abandon(invocation.attempt)
            raise ResourceVersionMismatchError("host versions differ from the Co2 invocation snapshot")
        return invocation

    def _finish(self, agent: str, invocation: Invocation, value: bytes, declaration: Declaration | None) -> AgentResult:
        if not isinstance(value, bytes):
            raise TypeError("output encoder must return bytes")
        artifact = self._core.new_identity(IdentityKind.ARTIFACT)
        try:
            record = self._core.complete_outputs(invocation.attempt, [OutputSubmission("default", artifact, value, declaration)])[0]
        except BaseException:
            with suppress(Co2Error): self._core.discard_identity(IdentityKind.ARTIFACT,artifact)
            with suppress(Co2Error): self._core.abandon(invocation.attempt)
            raise
        return AgentResult(self._session_id, agent, invocation.computation, invocation.attempt, artifact, record)

    async def run_agent(self, session_id: str, *, agent: str, sdk_agent: Agent[Any],
                        versions: Mapping[str, str], input_builder: InputBuilder,
                        output_encoder: OutputEncoder, artifacts: Sequence[tuple[str, str]] = (),
                        execution: ExecutionKind = ExecutionKind.UNKNOWN,
                        strategy: DependencyStrategy = DependencyStrategy.INVOCATION_LEVEL,
                        declaration: Declaration | None = None,
                        policy: PlanPolicy = PlanPolicy()) -> AgentResult:
        """Await one SDK run, then atomically publish its successful output.

        Agent definitions must be static and tool-free. This is not an isolation
        boundary; model implementations and host callbacks are trusted code.
        """
        if not isinstance(sdk_agent, Agent):
            raise TypeError("sdk_agent must be an Agents SDK Agent")
        if (sdk_agent.tools or sdk_agent.handoffs or sdk_agent.mcp_servers or sdk_agent.hooks
                or sdk_agent.input_guardrails or sdk_agent.output_guardrails
                or callable(sdk_agent.instructions) or sdk_agent.prompt is not None):
            raise UnsafeAgentError("only static, tool-free, handoff-free agents are supported")
        invocation = self._prepare(session_id, agent, versions, artifacts, execution, strategy, policy, False)
        try:
            input_text = input_builder(self._core.context(invocation.attempt), invocation)
            if not isinstance(input_text, str):
                raise TypeError("input builder must return a string")
            result = await Runner.run(sdk_agent, input_text, max_turns=1, run_config=RunConfig(tracing_disabled=True))
            return self._finish(agent, invocation, output_encoder(result.final_output), declaration)
        except BaseException:
            with suppress(Co2Error): self._core.abandon(invocation.attempt)
            raise

    def record_historical(self, session_id: str, *, agent: str, versions: Mapping[str, str],
                          execution: ExecutionKind, value: bytes,
                          artifacts: Sequence[tuple[str, str]] = ()) -> AgentResult:
        """Record host-supplied historical human/effect output; this does not perform or authorize the action."""
        if not isinstance(value, bytes):
            raise TypeError("historical value must be bytes")
        invocation = self._prepare(session_id, agent, versions, artifacts, execution,
                                   DependencyStrategy.INVOCATION_LEVEL, PlanPolicy(), True)
        return self._finish(agent, invocation, value, None)
