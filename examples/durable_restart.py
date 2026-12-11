"""Reopen durable records and reconcile sources before planning.

Run: python examples/durable_restart.py using a persistence-enabled Co2 build.
A temporary database stores synthetic records across a close/reopen. Planning
is blocked after restart until the host reaffirms the current source version;
historical records remain inspectable. No framework or external effect runs.
"""
from __future__ import annotations
import json
from pathlib import Path
import tempfile

from co2 import Coherence, ExecutionKind, RecoveryRequiredError

def demonstrate(path: Path) -> dict[str, object]:
    # The first process lifetime writes records and records the authority namespace.
    """Create, reopen, and reconcile an authority at ``path``.

    Return recovery status, historical-record visibility, planned dispositions,
    and database size. The caller supplies a fresh path for the durable store.
    """
    with Coherence.create_durable(path) as core:
        core.register_resource("status", "active-v1")
        for name, kind in [("assessment", ExecutionKind.PROBABILISTIC_REASONING), ("approval", ExecutionKind.HUMAN_DECISION), ("funding", ExecutionKind.IRREVERSIBLE_OPERATION)]:
            core.begin(name, name, resources=["status"], execution=kind)
            core.complete(name, name, b"synthetic historical result")
        namespace = core.authority_status().namespace
    # Opening persisted state is distinct from confirming current external inputs.
    with Coherence.open_durable(path) as core:
        status = core.authority_status()
        assert status.namespace == namespace
        # Recovered history is not yet a current-world decision: external
        # sources must first be reconciled with their authoritative versions.
        try: core.plan()
        except RecoveryRequiredError: blocked = True
        else: blocked = False
        # Historical inspection remains separate from current validity.
        historical = core.historical_artifact("approval")
        # In production, obtain the authoritative current version from the source.
        core.reconcile_source("status", "active-v1")
        return {"boot": status.boot, "planning_blocked_before_reconciliation": blocked,
                "historical_approval_retained": historical.record is not None,
                "actions": {s.computation: s.action.value for s in core.plan().steps},
                "storage": {"database_bytes": core.storage_statistics().database_bytes}}

if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        print(json.dumps(demonstrate(Path(directory) / "coherence.db"), indent=2))
