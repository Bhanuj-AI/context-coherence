"""Optional Claude Agent SDK integration; cooperative configuration, not isolation."""
from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from typing import cast, Any
from uuid import uuid4
from contextlib import suppress
from co2 import IdentityKind, Co2Error

import asyncio
import hashlib
import json
import math
import os
from pathlib import Path
import signal
import sys
from tempfile import TemporaryDirectory
from threading import RLock
from urllib.parse import urlparse

from ._claude_worker import SDK_VERSION, CLI_VERSION

from co2 import (
    Coherence, ComputationRecord, ContextValidity, CurrentArtifactStatus, Declaration,
    DependencyStrategy, ExecutionKind, Invocation, OutputSubmission, Plan, PlanAction,
    PlanPolicy, PlanStep, ResourceDependency, ResourceRef, ScopedContext,
    SupersededArtifactStatus, UnknownArtifactError, VersionChange,
)


class ClaudeIntegrationError(RuntimeError):
    """Base error for this optional integration."""


class SessionMismatchError(ClaudeIntegrationError):
    """A session or artifact does not belong to this live adapter."""


class ResourceVersionMismatchError(ClaudeIntegrationError):
    """The supplied resource versions differ from the captured snapshot."""


class AgentNotEligibleError(ClaudeIntegrationError):
    """The current Co2 plan does not permit this execution or reuse."""


class UnsafeAgentError(ClaudeIntegrationError):
    """The adapter does not run effects, decisions, tools or handoffs."""


@dataclass(frozen=True, slots=True)
class AgentResult:
    session_id: str
    agent: str
    computation: str
    attempt: str
    artifact: str
    claude_session_id: str | None
    record: ComputationRecord


InputBuilder = Callable[[ScopedContext, Invocation], str]
OutputEncoder = Callable[[Any], bytes]


@dataclass(frozen=True, slots=True)
class ClaudeExecution:
    instructions: str
    model: str = 'claude-haiku-4-5'
    timeout_seconds: float = 60
    max_budget_usd: float = 0.05
    base_url: str | None = None

    def __post_init__(self) -> None:
        if not isinstance(self.instructions, str) or not self.instructions or not isinstance(self.model, str) or not self.model or self.model.startswith('-') or any(c in self.model for c in ('\x00','\n','\r')):
            raise ValueError('explicit instructions and model are required')
        if (not math.isfinite(self.timeout_seconds) or not 0 < self.timeout_seconds <= 120
            or not math.isfinite(self.max_budget_usd) or not 0 < self.max_budget_usd <= 0.10):
            raise ValueError('timeout must be (0,120], budget must be (0,0.10]')
        if self.base_url:
            u = urlparse(self.base_url)
            if u.username or u.password or u.query or u.fragment or not u.hostname or not (u.scheme == 'https' or (u.scheme == 'http' and u.hostname in ('127.0.0.1','localhost','::1'))):
                raise ValueError('endpoint must be HTTPS or loopback HTTP without credentials')

    def dependency_version(self) -> str:
        """Return the configuration fingerprint used for dependency versioning."""
        from dataclasses import asdict
        return hashlib.sha256(json.dumps({'configuration':asdict(self), 'sdk':SDK_VERSION, 'cli':CLI_VERSION,
            'boundary':'fresh-empty-cwd-clean-environment-tools-disabled-v1'},sort_keys=True).encode()).hexdigest()


class ClaudeAgentsAdapter:
    """One local Co2 namespace. Each execution uses a fresh SDK/CLI session.

    POSIX process-group cleanup is required. No arbitrary SDK options, ambient
    environment, working directory, restoration, tools or callbacks are accepted.
    """
    def __init__(self, *, coherence: Coherence | None = None, api_key: str | None = None) -> None:
        self._core = coherence if coherence is not None else Coherence()
        self._session_id = uuid4().hex
        self._prefix = f"co2.claude-agents/{self._session_id}/"
        self._api_key = api_key
        self._lock = RLock()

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

    def configuration_id(self, agent: str) -> str:
        """Return the namespaced resource identifier for an agent configuration."""
        self.computation_id(agent)
        return f'{self._prefix}configuration/{agent}'

    def configuration_ref(self, agent: str) -> ResourceRef:
        """Create a dependency reference to an agent configuration."""
        return ResourceRef(self.configuration_id(agent))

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
                 strategy: DependencyStrategy, policy: PlanPolicy, historical: bool,
                 config: ClaudeExecution | None = None) -> Invocation:
        self._assert_session(session_id)
        if historical:
            if execution not in (ExecutionKind.HUMAN_DECISION, ExecutionKind.SIDE_EFFECTING_OPERATION, ExecutionKind.IRREVERSIBLE_OPERATION):
                raise UnsafeAgentError("historical records require human or effect classification")
        elif execution not in (ExecutionKind.DETERMINISTIC, ExecutionKind.READ_ONLY_OBSERVATION, ExecutionKind.PROBABILISTIC_REASONING):
            raise UnsafeAgentError("the adapter cannot execute unknown, human or effect work")
        if config is not None:
            with self._lock:
                self._core.register_resource(self.configuration_id(agent), config.dependency_version())
        step = self._step(session_id, agent, policy)
        if step is not None:
            if historical:
                raise UnsafeAgentError("historical human or effect records cannot be replayed")
            if step.action not in (PlanAction.RECOMPUTE, PlanAction.REFRESH):
                raise AgentNotEligibleError(f"agent {agent!r} has disposition {step.action.value}")
        for upstream, artifact in artifacts:
            self.reuse(session_id, agent=upstream, artifact=artifact, policy=policy)
        namespaced = {self.resource_id(name): value for name, value in dict(versions).items()}
        with self._lock:
            if config is not None:
                config_id = self.configuration_id(agent)
                version = config.dependency_version()
                namespaced[config_id] = version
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

    def _finish(self, agent: str, invocation: Invocation, value: bytes, declaration: Declaration | None, claude_session_id: str | None = None) -> AgentResult:
        if not isinstance(value, bytes):
            raise TypeError("output encoder must return bytes")
        artifact = self._core.new_identity(IdentityKind.ARTIFACT)
        try:
            record = self._core.complete_outputs(invocation.attempt, [OutputSubmission("default", artifact, value, declaration)])[0]
        except BaseException:
            with suppress(Co2Error): self._core.discard_identity(IdentityKind.ARTIFACT,artifact)
            with suppress(Co2Error): self._core.abandon(invocation.attempt)
            raise
        return AgentResult(self._session_id, agent, invocation.computation, invocation.attempt, artifact, claude_session_id, record)

    async def _execute(self, config: ClaudeExecution, prompt: str, claude_session_id: str) -> dict[str, Any]:
        if os.name != 'posix': raise UnsafeAgentError('POSIX process cleanup is required by this adapter')
        if not self._api_key: raise ClaudeIntegrationError('explicit API key required for the SDK runtime')
        from dataclasses import asdict
        with TemporaryDirectory(prefix='co2-claude-') as root:
            root_path = Path(root)
            for name in ('work','home','config','tmp'): (root_path / name).mkdir()
            env = {'PATH':os.defpath, 'LANG':'C.UTF-8', 'HOME':str(root_path/'home'),
                   'TMPDIR':str(root_path/'tmp'), 'CLAUDE_CONFIG_DIR':str(root_path/'config'),
                   'ANTHROPIC_API_KEY':self._api_key, 'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC':'1'}
            if config.base_url: env['ANTHROPIC_BASE_URL'] = config.base_url
            request = {**asdict(config),'prompt':prompt,'claude_session_id':claude_session_id}
            process = await asyncio.create_subprocess_exec(sys.executable, str(Path(__file__).with_name('_claude_worker.py')),
                stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
                cwd=root_path/'work', env=env, start_new_session=True)
            try:
                stdout, _ = await process.communicate(json.dumps(request).encode())
                if process.returncode or len(stdout) > 100000: raise ClaudeIntegrationError('Claude worker failed')
                return cast(dict[str, Any], json.loads(stdout))
            finally:
                # Also kill any CLI descendant left after worker exit. This is
                # lifecycle cleanup, not an OS security or isolation guarantee.
                try: os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError: pass
                await process.wait()

    async def run_agent(self, session_id: str, *, agent: str, config: ClaudeExecution,
                        versions: Mapping[str, str], input_builder: InputBuilder,
                        output_encoder: OutputEncoder, artifacts: Sequence[tuple[str, str]] = (),
                        execution: ExecutionKind = ExecutionKind.UNKNOWN,
                        strategy: DependencyStrategy = DependencyStrategy.INVOCATION_LEVEL,
                        declaration: Declaration | None = None, policy: PlanPolicy = PlanPolicy()) -> AgentResult:
        if type(config) is not ClaudeExecution: raise UnsafeAgentError('only ClaudeExecution configuration is supported')
        invocation = self._prepare(session_id, agent, versions, artifacts, execution, strategy, policy, False, config)
        try:
            context = self._core.context(invocation.attempt)
            context.resource(self.configuration_id(agent))
            prompt = input_builder(context, invocation)
            if not isinstance(prompt, str): raise TypeError('input builder must return a string')
            claude_sid = str(uuid4())
            async with asyncio.timeout(config.timeout_seconds):
                result = await self._execute(config, prompt, claude_sid)
            if (not isinstance(result,dict) or result.get('session_id') != claude_sid or (type(result.get('num_turns')) is not int or result.get('num_turns') != 1)
                or type(result.get('total_cost_usd')) not in (float,int) or not math.isfinite(result['total_cost_usd'])
                or not 0 <= result['total_cost_usd'] <= config.max_budget_usd
                or not isinstance(result.get('result'),str) or not result['result'].strip()):
                raise ClaudeIntegrationError('malformed or incomplete runtime result')
            return self._finish(agent, invocation, output_encoder(result['result']), declaration, claude_sid)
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
