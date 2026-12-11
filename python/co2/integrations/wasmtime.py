"""Optional fixed, locally trusted Wasmtime reference integration.

Uses the provider-neutral SPI 1.0 host. Enrollment is an explicit authority-owner trust act;
malicious host/runtime/provider code remains outside the guarantee. The native
bridge runs its compiled-in embedding, captures reads in Rust and seals evidence.
No Python manifest, verifier callback or assurance parameter is accepted.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from enum import Enum
import struct
from contextlib import suppress

from co2 import Coherence, ComputationRecord
from co2 import _native
from co2._api import _record


class WasmtimeProfile(str, Enum):
    """Approved profiles for the bounded Wasmtime reference provider."""
    BROKER_I64_V2 = "co2-local-broker-i64/2"
    BROKER_I64_V2_TIGHT = "co2-local-broker-i64/2-tight"


@dataclass(frozen=True, slots=True)
class VersionedInteger:
    """Source owner asserts the value matches the supplied authoritative revision."""
    resource: str
    version: str
    value: int


# These native types have no Python constructor or evidence mutation methods.
PreparedExecution = _native.NativePreparedExecution
ExecutionEvidence = _native.NativeVerifiedExecution


class WasmtimeAuthority:
    """Explicit administrative facade for one existing in-memory Co2 authority.

    There is no user/tenant authentication boundary inside one Python process.
    Give administrative access only to the trusted authority owner. Base SDK
    registration cannot enroll providers or manufacture verified evidence.
    """
    def __init__(self, coherence: Coherence) -> None:
        if not isinstance(coherence, Coherence):
            raise TypeError("coherence must be Coherence")
        self._native = _native.NativeProviderAuthority(coherence._native)
        self._installation = wasmtime_installation()

    def enroll(self, provider: str, *, configuration_version: str,
               profiles: Sequence[WasmtimeProfile] = (WasmtimeProfile.BROKER_I64_V2,)) -> WasmtimeProvider:
        """Enroll the local reference provider with a version and approved profiles."""
        if not all(isinstance(p, WasmtimeProfile) for p in profiles):
            raise TypeError("profiles must be approved WasmtimeProfile values")
        return WasmtimeProvider(self._native.enroll(self._installation, provider, configuration_version, [p.value for p in profiles]))

    def provider(self, provider: str) -> WasmtimeProvider:
        """Return a handle for an already enrolled Wasmtime provider."""
        return WasmtimeProvider(self._native.provider(provider))

    def revoke(self, provider: str) -> None:
        """Revoke a previously enrolled provider through the authority-owner facade."""
        self._native.revoke(provider)

    def admit(self, prepared: PreparedExecution, evidence: ExecutionEvidence) -> ComputationRecord:
        """Atomically commit verified evidence, artifact, edges and replay fence.

        A correctly bound admission that fails validation closes the attempt;
        retry needs a fresh attempt/execution. A mismatched handle does not close
        the legitimate attempt. This never accepts replacement output bytes.
        """
        return _record(self._native.admit(prepared, evidence))


class WasmtimeProvider:
    """Host-invoked execution owner, with no automatic plan execution."""
    def __init__(self, native: _native.NativeEnrolledProvider) -> None:
        if not isinstance(native, _native.NativeEnrolledProvider) or native.implementation != "co2.wasmtime-reference":
            raise TypeError("obtain provider through authority enrollment")
        self._native = native

    def configure(self, computation: str, module: bytes, *, resources: Sequence[str] = (),
                  artifacts: Sequence[str] = (), profile: WasmtimeProfile = WasmtimeProfile.BROKER_I64_V2) -> None:
        """Report the intended workload/mapping/profile change before consulting a plan."""
        if not isinstance(module, bytes) or not isinstance(profile, WasmtimeProfile):
            raise TypeError("module must be bytes and profile must be WasmtimeProfile")
        self._native.configure(computation, module, profile.value, list(resources), list(artifacts))

    def prepare(self, computation: str, module: bytes, *, resources: Sequence[VersionedInteger] = (),
                artifacts: Sequence[str] = (), profile: WasmtimeProfile = WasmtimeProfile.BROKER_I64_V2,
                attempt: str | None = None, execution: str | None = None,
                artifact: str | None = None) -> PreparedExecution:
        """Capture the entire invocation. No external source is read or locked by Co2."""
        if not isinstance(module, bytes) or not isinstance(profile, WasmtimeProfile):
            raise TypeError("module must be bytes and profile must be WasmtimeProfile")
        inputs = []
        for source in resources:
            if not isinstance(source, VersionedInteger) or type(source.value) is not int:
                raise TypeError("resources must contain VersionedInteger values with integer data")
            inputs.append((source.resource, source.version, struct.pack('<q', source.value)))
        allocated: list[tuple[str,str]] = []
        def identity(kind: str, supplied: str | None) -> str:
            if supplied is not None: return supplied
            value = self._native.new_identity(kind)
            allocated.append((kind,value))
            return value
        try:
            return self._native.prepare(identity("attempt",attempt), computation,
                identity("execution",execution), identity("artifact",artifact),
                module, profile.value, inputs, list(artifacts))
        except BaseException:
            for kind,value in allocated:
                with suppress(Exception): self._native.discard_identity(kind,value)
            raise


    def execute(self, prepared: PreparedExecution) -> ExecutionEvidence:
        """Run one approved guest, seal native evidence only on success; no publication."""
        return self._native.execute(prepared)


def wasmtime_installation() -> _native.NativeProviderInstallation:
    """Native reviewed factory; requires the optional wasmtime-provider build feature."""
    factory = getattr(_native, 'wasmtime_installation_v1', None)
    if factory is None:
        raise RuntimeError('Build the native SDK with the wasmtime-provider Cargo feature')
    return factory()  # type: ignore[no-any-return]
