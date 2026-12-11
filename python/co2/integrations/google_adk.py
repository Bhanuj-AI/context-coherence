"""Optional Google ADK boundary using the public Co2 SDK.

ADK sessions are fresh per attempt. The host owns source/version reporting,
execution choices and all behavior outside this cooperative in-process adapter.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
import json
from threading import RLock
from typing import Any
from uuid import uuid4
from contextlib import suppress
from co2 import IdentityKind, Co2Error

from google.adk.agents import LlmAgent
from google.adk.agents.run_config import RunConfig
from google.adk.events import Event
from google.adk.runners import Runner
from google.adk.sessions import InMemorySessionService
from google.genai import types

from co2 import (Coherence, ComputationRecord, ContextValidity, CurrentArtifactStatus,
    Declaration, DependencyStrategy, ExecutionKind, Invocation, OutputSubmission, Plan,
    PlanAction, PlanPolicy, PlanStep, ResourceDependency, ResourceRef, ScopedContext,
    SupersededArtifactStatus, UnknownArtifactError, VersionChange)


class ADKIntegrationError(RuntimeError):
    """Base error for this optional integration."""


class SessionMismatchError(ADKIntegrationError):
    """The session, artifact, or session snapshot is inconsistent."""


class UnsupportedRecoveryError(SessionMismatchError):
    """The adapter cannot recover or resume an ADK/Co2 session."""


class ResourceVersionMismatchError(ADKIntegrationError):
    """Host versions do not match the captured Co2 snapshot."""


class AgentNotEligibleError(ADKIntegrationError):
    """The current Co2 plan does not permit execution or reuse."""


class UnsafeAgentError(ADKIntegrationError):
    """The adapter cannot execute this agent or effect classification."""


@dataclass(frozen=True, slots=True)
class ADKResult:
    session_id: str
    agent: str
    computation: str
    attempt: str
    artifact: str
    adk_app_name: str | None
    adk_user_id: str | None
    adk_session_id: str | None
    adk_invocation_id: str | None
    record: ComputationRecord


@dataclass(frozen=True, slots=True)
class _SessionSnapshot:
    version: str
    content: bytes


def _state_bytes(state: Mapping[str, Any]) -> bytes:
    if not isinstance(state, Mapping) or any(not isinstance(k, str) or k.startswith(('app:', 'user:', 'temp:')) for k in state):
        raise ValueError("session state must use unprefixed string keys")
    try:
        # Do not coerce tuples, custom objects or non-finite numbers silently.
        def check(value: Any) -> None:
            if value is None or type(value) in (str, bool, int): return
            if type(value) is float:
                import math
                if math.isfinite(value): return
            if type(value) is list:
                for item in value: check(item)
                return
            if type(value) is dict and all(type(k) is str for k in value):
                for item in value.values(): check(item)
                return
            raise ValueError("session state must contain JSON values only")
        clean = dict(state)
        check(clean)
        return json.dumps(clean, sort_keys=True, separators=(',', ':'), ensure_ascii=False, allow_nan=False).encode()
    except (TypeError, ValueError) as exc:
        raise ValueError("session state must contain JSON values only") from exc


class GoogleADKAdapter:
    """One Co2 namespace, one in-memory ADK service, fresh ADK session per run.

    A new adapter cannot attach to or restore another adapter's ADK sessions.
    Session snapshots and source versions are host assertions, not isolation.
    """
    def __init__(self, *, coherence: Coherence | None = None, max_sessions: int | None = None, max_session_versions: int | None = None, max_session_state_bytes: int | None = None) -> None:
        self._core = coherence if coherence is not None else Coherence()
        self._session_id = uuid4().hex
        self._prefix = f"co2.google-adk/{self._session_id}/"
        self._app = f"co2-{self._session_id}"
        self._user = f"user-{self._session_id}"
        self._sessions = InMemorySessionService()
        self._lock = RLock()
        self._session_snapshots: dict[str, _SessionSnapshot] = {}
        self._session_versions: dict[tuple[str, str], bytes] = {}
        self._completed: dict[str, tuple[str, bytes]] = {}
        for limit in (max_sessions,max_session_versions,max_session_state_bytes):
            if limit is not None and (type(limit) is not int or limit < 0): raise ValueError("session limits must be nonnegative integers or None")
        self._max_sessions,self._max_session_versions,self._max_session_state_bytes = max_sessions,max_session_versions,max_session_state_bytes
        self._active_sessions: set[str] = set()
        self._cleaning_sessions = False

    @property
    def session_id(self) -> str: return self._session_id

    @property
    def session_service(self) -> InMemorySessionService:
        """ADK service for inspection; out-of-band mutations are unsupported."""
        return self._sessions

    def _check_session(self, session_id: str) -> None:
        if self._cleaning_sessions: raise ADKIntegrationError("session cleanup requires a quiescent adapter")
        if session_id != self._session_id:
            raise UnsupportedRecoveryError("foreign session or recovery is unsupported")

    def computation_id(self, agent: str) -> str:
        """Return the session-namespaced Co2 computation identifier for a agent."""
        if not isinstance(agent, str) or not agent: raise ValueError("agent must be nonempty")
        return f"{self._prefix}agent/{agent}"

    def resource_id(self, resource: str) -> str:
        """Return the session-namespaced identifier for a host-owned resource."""
        if not isinstance(resource, str) or not resource or resource.startswith("@session/"):
            raise ValueError("resource must be nonempty and outside the reserved session namespace")
        return f"{self._prefix}resource/{resource}"

    def resource_ref(self, resource: str) -> ResourceRef:
        """Create a declaration reference to the namespaced host resource."""
        return ResourceRef(self.resource_id(resource))

    def session_resource_id(self, agent: str) -> str:
        """Return the namespaced resource identifier for an agent's accessible session state."""
        self.computation_id(agent)
        return f"{self._prefix}session-state/{agent}"

    def session_ref(self, agent: str) -> ResourceRef:
        """Create a dependency reference to an agent's registered session state."""
        return ResourceRef(self.session_resource_id(agent))

    def register_resource(self, resource: str, version: str) -> VersionChange:
        return self._core.register_resource(self.resource_id(resource), version)

    def register_session_state(self, agent: str, version: str, state: Mapping[str, Any]) -> VersionChange:
        """Register versioned JSON-compatible session state for subsequent agent runs.

        Reusing a version with different content is rejected; the host owns the
        correctness and completeness of the session snapshot.
        """
        content = _state_bytes(state)
        with self._lock:
            if self._max_session_state_bytes is not None and len(content) > self._max_session_state_bytes: raise ADKIntegrationError("session state byte capacity exhausted")
            if (agent,version) not in self._session_versions and self._max_session_versions is not None and len(self._session_versions) >= self._max_session_versions: raise ADKIntegrationError("session version ledger capacity exhausted")
            previous_content = self._session_versions.get((agent, version))
            if previous_content is not None and previous_content != content:
                raise SessionMismatchError("same session-state version supplied for different content")
            change = self._core.register_resource(self.session_resource_id(agent), version)
            self._session_snapshots[agent] = _SessionSnapshot(version, content)
            self._session_versions[(agent, version)] = content
            return change

    def plan(self, session_id: str, *, policy: PlanPolicy = PlanPolicy()) -> Plan:
        """Inspect current dispositions for this adapter session; the host chooses what to run."""
        self._check_session(session_id)
        return Plan(tuple(s for s in self._core.plan(policy).steps if s.computation.startswith(self._prefix + 'agent/')))

    def _step(self, session_id: str, agent: str, policy: PlanPolicy) -> PlanStep | None:
        return next((s for s in self.plan(session_id, policy=policy).steps
                     if s.computation == self.computation_id(agent) and s.output == 'default'), None)

    def reuse(self, session_id: str, *, agent: str, artifact: str, policy: PlanPolicy = PlanPolicy()) -> ComputationRecord:
        """Return a current agent artifact only when ownership, validity, and the plan permit reuse."""
        self._check_session(session_id)
        try:
            record, status = self._core.record(artifact), self._core.artifact_status(artifact)
        except UnknownArtifactError as exc:
            raise SessionMismatchError("artifact absent from this live authority") from exc
        if record.artifact.computation != self.computation_id(agent) or isinstance(status, SupersededArtifactStatus):
            raise SessionMismatchError("artifact is foreign or superseded")
        step = self._step(session_id, agent, policy)
        if not isinstance(status, CurrentArtifactStatus) or status.validity is not ContextValidity.VALID or step is None or step.artifact != artifact or step.action is not PlanAction.REUSE:
            raise AgentNotEligibleError(f"agent {agent!r} is not reusable")
        return record

    def _prepare(self, session_id: str, agent: str, versions: Mapping[str, str],
                 artifacts: Sequence[tuple[str, str]], execution: ExecutionKind,
                 strategy: DependencyStrategy, policy: PlanPolicy, historical: bool,
                 session_state_version: str | None = None) -> tuple[Invocation, bytes | None]:
        self._check_session(session_id)
        allowed = ((ExecutionKind.HUMAN_DECISION, ExecutionKind.SIDE_EFFECTING_OPERATION, ExecutionKind.IRREVERSIBLE_OPERATION)
                   if historical else (ExecutionKind.DETERMINISTIC, ExecutionKind.READ_ONLY_OBSERVATION, ExecutionKind.PROBABILISTIC_REASONING))
        if execution not in allowed: raise UnsafeAgentError("unsupported execution classification")
        step = self._step(session_id, agent, policy)
        if step is not None:
            if historical: raise UnsafeAgentError("historical effects and decisions cannot be replayed")
            if step.action not in (PlanAction.RECOMPUTE, PlanAction.REFRESH):
                raise AgentNotEligibleError(f"agent {agent!r} has disposition {step.action.value}")
        for upstream, artifact in artifacts: self.reuse(session_id, agent=upstream, artifact=artifact, policy=policy)
        namespaced = {self.resource_id(name): value for name, value in dict(versions).items()}
        with self._lock:
            snapshot = None if historical else self._session_snapshots.get(agent)
            if not historical:
                if snapshot is None or snapshot.version != session_state_version:
                    raise SessionMismatchError("missing or mismatched registered session-state version")
                namespaced[self.session_resource_id(agent)] = snapshot.version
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
                raise ResourceVersionMismatchError("host versions differ from Co2 snapshot")
            return invocation, snapshot.content if snapshot else None

    def _finish(self, agent: str, invocation: Invocation, value: bytes, declaration: Declaration | None,
                adk_session_id: str | None = None, adk_invocation_id: str | None = None) -> ADKResult:
        if not isinstance(value, bytes): raise TypeError("output encoder must return bytes")
        artifact = self._core.new_identity(IdentityKind.ARTIFACT)
        try:
            record = self._core.complete_outputs(invocation.attempt, [OutputSubmission('default', artifact, value, declaration)])[0]
        except BaseException:
            with suppress(Co2Error): self._core.discard_identity(IdentityKind.ARTIFACT,artifact)
            with suppress(Co2Error): self._core.abandon(invocation.attempt)
            raise
        return ADKResult(self._session_id, agent, invocation.computation, invocation.attempt, artifact,
                         self._app if adk_session_id else None, self._user if adk_session_id else None,
                         adk_session_id, adk_invocation_id, record)

    async def _check_adk_state(self, session_id: str, expected: bytes) -> None:
        state = await self._sessions.get_session(app_name=self._app, user_id=self._user, session_id=session_id)
        if state is None:
            raise SessionMismatchError("ADK session is missing or its state changed outside the supported boundary")
        try:
            actual = _state_bytes(state.state)
        except ValueError as exc:
            raise SessionMismatchError("ADK session contains unsupported state") from exc
        if actual != expected:
            raise SessionMismatchError("ADK session is missing or its state changed outside the supported boundary")

    async def run_agent(self, session_id: str, *, agent: str, adk_agent: LlmAgent,
                        versions: Mapping[str, str], session_state_version: str,
                        input_builder: Callable[[ScopedContext, Invocation], str],
                        output_encoder: Callable[[Event], bytes], artifacts: Sequence[tuple[str, str]] = (),
                        execution: ExecutionKind = ExecutionKind.UNKNOWN,
                        strategy: DependencyStrategy = DependencyStrategy.INVOCATION_LEVEL,
                        declaration: Declaration | None = None, policy: PlanPolicy = PlanPolicy()) -> ADKResult:
        """Run one tool-free ADK invocation in a new session; publish atomically."""
        if not isinstance(adk_agent, LlmAgent): raise TypeError("adk_agent must be an ADK LlmAgent")
        callbacks = (adk_agent.before_agent_callback, adk_agent.after_agent_callback, adk_agent.before_model_callback,
                     adk_agent.after_model_callback, adk_agent.on_model_error_callback, adk_agent.before_tool_callback,
                     adk_agent.after_tool_callback, adk_agent.on_tool_error_callback)
        if (adk_agent.tools or adk_agent.sub_agents or adk_agent.output_key or adk_agent.planner or adk_agent.code_executor or adk_agent.retry_config
                or any(callbacks) or callable(adk_agent.instruction) or callable(adk_agent.global_instruction)
                or (adk_agent.generate_content_config is not None and (adk_agent.generate_content_config.tools or adk_agent.generate_content_config.tool_config))):
            raise UnsafeAgentError("only static tool-free, callback-free, single-agent runs are supported")
        invocation, state = self._prepare(session_id, agent, versions, artifacts, execution, strategy, policy, False, session_state_version)
        adk_sid: str | None = None
        succeeded = False
        try:
            assert state is not None
            context = self._core.context(invocation.attempt)
            context.resource(self.session_resource_id(agent))
            text = input_builder(context, invocation)
            if not isinstance(text, str): raise TypeError("input builder must return a string")
            adk_sid, adk_iid = uuid4().hex, f"e-{uuid4().hex}"
            with self._lock:
                if self._cleaning_sessions or (self._max_sessions is not None and len(self._completed)+len(self._active_sessions) >= self._max_sessions):
                    raise ADKIntegrationError("session capacity exhausted; collect at a quiescent boundary")
                self._active_sessions.add(adk_sid)
            await self._sessions.create_session(app_name=self._app, user_id=self._user, session_id=adk_sid, state=json.loads(state))
            await self._check_adk_state(adk_sid, state)
            final: Event | None = None
            async with Runner(app_name=self._app, agent=adk_agent, session_service=self._sessions) as runner:
                async for event in runner.run_async(user_id=self._user, session_id=adk_sid, invocation_id=adk_iid,
                        new_message=types.Content(role='user', parts=[types.Part(text=text)]), run_config=RunConfig(max_llm_calls=1)):
                    if event.invocation_id != adk_iid: raise ADKIntegrationError("ADK event belongs to a different invocation")
                    if event.error_code or event.error_message: raise ADKIntegrationError("ADK returned an error event")
                    if (event.actions.state_delta or event.actions.artifact_delta or event.actions.transfer_to_agent
                            or event.actions.escalate or event.actions.requested_auth_configs or event.actions.requested_tool_confirmations
                            or event.long_running_tool_ids or event.get_function_calls() or event.get_function_responses()):
                        raise UnsafeAgentError("ADK state changes, effects, tool calls and transfers are unsupported")
                    if event.is_final_response() and event.content is not None:
                        if final is not None: raise ADKIntegrationError("multiple final responses are unsupported")
                        final = event
            if final is None: raise ADKIntegrationError("ADK did not produce a final output")
            await self._check_adk_state(adk_sid, state)
            result = self._finish(agent, invocation, output_encoder(final), declaration, adk_sid, adk_iid)
            with self._lock: self._completed[result.artifact] = (adk_sid, state)
            succeeded = True
            return result
        except BaseException:
            with suppress(Co2Error): self._core.abandon(invocation.attempt)
            raise
        finally:
            if adk_sid is not None:
                try:
                    if not succeeded: await self._sessions.delete_session(app_name=self._app,user_id=self._user,session_id=adk_sid)
                finally:
                    with self._lock: self._active_sessions.discard(adk_sid)

    async def collect_sessions(self, session_id: str) -> int:
        """Delete this adapter's superseded completed sessions at a quiescent boundary.

        Current sessions and the version/content ledger are retained. No external
        service/checkpoint/session manager is operated by Co2.
        """
        self._check_session(session_id)
        with self._lock:
            if self._active_sessions: raise ADKIntegrationError("cannot clean active ADK executions")
            self._cleaning_sessions = True
            current = {s.artifact for s in self._core.plan().steps}
            obsolete = [(a,sid) for a,(sid,_) in self._completed.items() if a not in current]
        removed = 0
        try:
            for artifact,sid in obsolete:
                await self._sessions.delete_session(app_name=self._app,user_id=self._user,session_id=sid)
                with self._lock: self._completed.pop(artifact,None)
                removed += 1
            return removed
        finally:
            with self._lock: self._cleaning_sessions = False

    def record_historical(self, session_id: str, *, agent: str, versions: Mapping[str, str],
                          execution: ExecutionKind, value: bytes, artifacts: Sequence[tuple[str, str]] = ()) -> ADKResult:
        """Record host-supplied historical human/effect output; this does not perform or authorize the action."""
        if not isinstance(value, bytes): raise TypeError("historical value must be bytes")
        invocation, _ = self._prepare(session_id, agent, versions, artifacts, execution, DependencyStrategy.INVOCATION_LEVEL, PlanPolicy(), True)
        return self._finish(agent, invocation, value, None)

    async def validate_snapshot(self, session_id: str, artifacts: Mapping[str, str]) -> None:
        """Check a complete host snapshot at a quiescent boundary; never restore it."""
        self._check_session(session_id)
        prefix = self._prefix + 'agent/'
        steps = self.plan(session_id).steps
        if any(step.output != 'default' for step in steps): raise UnsupportedRecoveryError("multi-output session recovery is unsupported")
        expected = {step.computation.removeprefix(prefix): step.artifact for step in steps}
        if dict(artifacts) != expected: raise UnsupportedRecoveryError("host artifact bindings differ from live Co2 state")
        for artifact in artifacts.values():
            with self._lock: binding = self._completed.get(artifact)
            if binding is not None: await self._check_adk_state(*binding)
