"""Provider-neutral SPI 1.0 consumer/admin facade.

Provider implementation is privileged native Rust code, installed by a reviewed
factory. Ordinary consumers cannot upload evidence, callbacks or assurance flags.
"""
from __future__ import annotations
from collections.abc import Sequence
from dataclasses import dataclass
from contextlib import suppress
from co2 import Coherence, ComputationRecord, _native
from co2._api import _record

SPI_VERSION = (1, 0)
ProviderInstallation = _native.NativeProviderInstallation
PreparedExecution = _native.NativePreparedExecution
ExecutionEvidence = _native.NativeVerifiedExecution

@dataclass(frozen=True, slots=True)
class ResourceSnapshot:
    resource: str
    version: str
    value: bytes

class ProviderAuthority:
    """Authority-owner trust facade; no isolation/authentication from host code."""
    def __init__(self, coherence: Coherence) -> None:
        if not isinstance(coherence, Coherence):
            raise TypeError('coherence must be Coherence')
        self._native = _native.NativeProviderAuthority(coherence._native)

    def enroll(self, installation: ProviderInstallation, provider: str, *,
               configuration_version: str, profiles: Sequence[str]) -> EnrolledProvider:
        return EnrolledProvider(self._native.enroll(installation, provider, configuration_version, list(profiles)))

    def provider(self, provider: str) -> EnrolledProvider:
        return EnrolledProvider(self._native.provider(provider))

    def revoke(self, provider: str) -> None:
        self._native.revoke(provider)

    def admit(self, prepared: PreparedExecution, evidence: ExecutionEvidence) -> ComputationRecord:
        return _record(self._native.admit(prepared, evidence))

class EnrolledProvider:
    def __init__(self, native: _native.NativeEnrolledProvider) -> None:
        if not isinstance(native, _native.NativeEnrolledProvider):
            raise TypeError('obtain provider through authority enrollment')
        self._native = native

    def configure(self, computation: str, workload: bytes, *, profile: str,
                  resources: Sequence[str] = (), artifacts: Sequence[str] = ()) -> None:
        if not isinstance(workload, bytes):
            raise TypeError('workload must be bytes')
        self._native.configure(computation, workload, profile, list(resources), list(artifacts))

    def prepare(self, computation: str, workload: bytes, *, profile: str,
                resources: Sequence[ResourceSnapshot] = (), artifacts: Sequence[str] = (),
                attempt: str | None = None, execution: str | None = None,
                artifact: str | None = None) -> PreparedExecution:
        if not isinstance(workload, bytes):
            raise TypeError('workload must be bytes')
        snapshots = []
        for snapshot in resources:
            if not isinstance(snapshot, ResourceSnapshot) or not isinstance(snapshot.value, bytes):
                raise TypeError('resources must be immutable ResourceSnapshot bytes')
            snapshots.append((snapshot.resource, snapshot.version, snapshot.value))
        supplied = {"attempt": attempt, "execution": execution, "artifact": artifact}
        missing = [kind for kind, value in supplied.items() if value is None]
        allocated: list[tuple[str, str]] = []
        try:
            allocated = list(zip(missing, self._native.new_identities(missing), strict=True))
            identities = {kind: value for kind, value in supplied.items() if value is not None}
            identities.update(allocated)
            return self._native.prepare(identities["attempt"], computation,
                identities["execution"], identities["artifact"],
                workload, profile, snapshots, list(artifacts))
        except BaseException:
            for kind, value in allocated:
                with suppress(Exception): self._native.discard_identity(kind, value)
            raise



    def execute(self, prepared: PreparedExecution) -> ExecutionEvidence:
        return self._native.execute(prepared)

def available_provider_implementations() -> tuple[str, ...]:
    """Compiled factories; actual runtime availability is checked on installation."""
    return tuple(_native.available_provider_implementations())
