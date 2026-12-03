"""Synthetic restart demo; no framework, provider or external effect."""
from __future__ import annotations
import json
from pathlib import Path
import tempfile

from co2 import Coherence, ExecutionKind, RecoveryRequiredError

def demonstrate(path: Path) -> dict[str, object]:
    with Coherence.create_durable(path) as core:
        core.register_resource("status", "active-v1")
        for name, kind in [("assessment", ExecutionKind.PROBABILISTIC_REASONING), ("approval", ExecutionKind.HUMAN_DECISION), ("funding", ExecutionKind.IRREVERSIBLE_OPERATION)]:
            core.begin(name, name, resources=["status"], execution=kind)
            core.complete(name, name, b"synthetic historical result")
        namespace = core.authority_status().namespace
    with Coherence.open_durable(path) as core:
        status = core.authority_status()
        assert status.namespace == namespace
        try: core.plan()
        except RecoveryRequiredError: blocked = True
        else: blocked = False
        historical = core.historical_artifact("approval")
        core.reconcile_source("status", "active-v1")
        return {"boot": status.boot, "planning_blocked_before_reconciliation": blocked,
                "historical_approval_retained": historical.record is not None,
                "actions": {s.computation: s.action.value for s in core.plan().steps},
                "storage": {"database_bytes": core.storage_statistics().database_bytes}}

if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        print(json.dumps(demonstrate(Path(directory) / "coherence.db"), indent=2))
