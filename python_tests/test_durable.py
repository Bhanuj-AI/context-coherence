"""Actual native SQLite lifecycle; also run against an installed durable wheel."""
from __future__ import annotations
import gc
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import threading
import unittest
from collections.abc import Callable
from contextlib import closing
from concurrent.futures import ThreadPoolExecutor
import co2

@unittest.skipUnless(co2.persistence_available(), "native persistence feature")
class DurableTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.path = Path(self.temp.name) / "state.db"
        self.authorities: list[co2.Coherence] = []
    def tearDown(self) -> None:
        for core in reversed(self.authorities):
            core.close()
        self.temp.cleanup()
    def create(self, config: co2.LifecycleConfig | None = None) -> co2.Coherence:
        core = co2.Coherence.create_durable(self.path, config)
        self.authorities.append(core)
        return core
    def open(self) -> co2.Coherence:
        core = co2.Coherence.open_durable(self.path)
        self.authorities.append(core)
        return core
    def publish(self, core: co2.Coherence, attempt: str = "a", artifact: str = "out") -> None:
        core.begin(attempt, "c", resources=["r"], execution=co2.ExecutionKind.DETERMINISTIC)
        core.complete(attempt, artifact, b"\0\xff\x80")
    def test_typed_recovery_and_conservative_same_label(self) -> None:
        core = self.create(); core.register_resource("r", "1"); self.publish(core)
        initial = core.authority_status(); core.close(); core = self.open()
        status = core.authority_status()
        self.assertEqual((status.namespace, status.boot), (initial.namespace, 2))
        self.assertIs(status.readiness, co2.AuthorityReadiness.RECOVERY_REQUIRED)
        operations: tuple[Callable[[], object], ...] = (core.plan, lambda: core.record("out"), lambda: core.new_identity(co2.IdentityKind.ATTEMPT), lambda: core.register_resource("x", "1"), core.collect)
        for operation in operations:
            with self.assertRaises(co2.RecoveryRequiredError): operation()
        history = core.historical_artifact("out")
        assert history.record is not None
        self.assertEqual(history.record.artifact.value, b"\0\xff\x80")
        self.assertTrue(history.identity_fenced)
        self.assertEqual(core.reconcile_source("r", "1").generation, 2)
        self.assertIs(core.plan().steps[0].action, co2.PlanAction.RECOMPUTE)
        with self.assertRaises(co2.InvalidReconciliationError): core.reconcile_source("r", "1")
    def test_close_releases_owner_while_contexts_live(self) -> None:
        core = self.create(); core.register_resource("r", "1"); core.begin("a", "c", resources=["r"])
        context = core.context("a")
        with self.assertRaises(co2.StoreInUseError): co2.Coherence.open_durable(self.path)
        core.close()
        with self.assertRaises(co2.AuthorityClosedError): context.resource("r")
        reopened = self.open()
        self.assertIs(reopened.historical_attempt("a").state, co2.HistoricalAttemptState.ABANDONED)
        self.assertIs(core.authority_status().readiness, co2.AuthorityReadiness.CLOSED)
    def test_context_manager_and_final_reference_release(self) -> None:
        with co2.Coherence.create_durable(self.path) as core:
            self.assertIs(core.authority_status().readiness, co2.AuthorityReadiness.READY)
        with self.assertRaises(co2.AuthorityClosedError): core.plan()
        recovered = co2.Coherence.open_durable(self.path)
        del recovered
        gc.collect()
        self.open()
    def test_multiple_sources_partial_reconciliation_is_boot_local(self) -> None:
        core = self.create(); core.register_resource("r", "same"); core.register_resource("s", "same"); core.close()
        core = self.open(); core.reconcile_source("r", "same")
        self.assertEqual(core.authority_status().pending_sources, ("s",))
        core.close(); core = self.open()
        self.assertEqual(core.authority_status().pending_sources, ("r", "s"))
        self.assertEqual(core.reconcile_source("r", "same").generation, 3)
        core.reconcile_source("s", "same")
    def test_owned_controls_are_not_external_sources(self) -> None:
        core = self.create(); core.register_resource("r", "1"); core.close(); core = self.open()
        with self.assertRaises(co2.InvalidReconciliationError): core.reconcile_source("\0co2-control:provider:1:p", "1")
        self.assertEqual(core.authority_status().pending_sources, ("r",))
    def test_aliases_and_hard_links(self) -> None:
        core = self.create()
        alias = self.path.parent / "alias"
        alias.symlink_to(self.path.parent, target_is_directory=True)
        with self.assertRaises(co2.StoreInUseError): co2.Coherence.open_durable(alias / self.path.name)
        core.close()
        hard = self.path.parent / "hard.db"; os.link(self.path, hard)
        with self.assertRaises(co2.UnsupportedStorageError): co2.Coherence.open_durable(hard)
        hard.unlink()
        link = self.path.parent / "link.db"; link.symlink_to(self.path)
        with self.assertRaises(co2.UnsupportedStorageError): co2.Coherence.open_durable(link)
    def test_competing_threads_and_independent_stores(self) -> None:
        core = self.create()
        def contender(_: int) -> bool:
            try: co2.Coherence.open_durable(self.path)
            except co2.StoreInUseError: return True
            return False
        with ThreadPoolExecutor(max_workers=4) as pool:
            self.assertTrue(all(pool.map(contender, range(8))))
        other = co2.Coherence.create_durable(self.path.parent / "other.db")
        self.assertNotEqual(other.authority_status().namespace, core.authority_status().namespace)
        other.close()
    def test_shared_python_callers_commit_through_native_mutex(self) -> None:
        core = self.create(); core.register_resource("r", "1")
        def issue(_: int) -> str: return core.new_identity(co2.IdentityKind.ATTEMPT)
        with ThreadPoolExecutor(max_workers=4) as pool: ids = list(pool.map(issue, range(16)))
        self.assertEqual(len(set(ids)), 16)
        core.close(); core = self.open(); core.reconcile_source("r", "1")
        for identity in ids:
            with self.assertRaises(co2.InvalidIdentityError): core.discard_identity(co2.IdentityKind.ATTEMPT, identity)
    def test_sqlite_stdlib_coexists_on_separate_database(self) -> None:
        core = self.create(); core.register_resource("r", "1")
        self.assertEqual(core.storage_statistics().sqlite_version, "3.54.1")
        with closing(sqlite3.connect(self.path.parent / "python.db")) as db, db:
            db.execute("CREATE TABLE x(value BLOB)"); db.execute("INSERT INTO x VALUES(?)", (b"\0\xff",))
            self.publish(core)
            self.assertEqual(db.execute("SELECT value FROM x").fetchone()[0], b"\0\xff")
        core.close(); core = self.open()
        self.assertIsNotNone(core.historical_artifact("out").record)
    @unittest.skipUnless(hasattr(os, "fork"), "fork unavailable")
    def test_fork_rejects_inherited_authority_and_parent_keeps_ownership(self) -> None:
        core = self.create()
        child = os.fork()
        if child == 0:
            try: core.close()
            except co2.ForkedAuthorityError: os._exit(0)
            os._exit(1)
        _, status = os.waitpid(child, 0)
        self.assertEqual(status, 0)
        with self.assertRaises(co2.StoreInUseError): co2.Coherence.open_durable(self.path)
    def test_cross_process_open_rejected(self) -> None:
        core = self.create()
        text = "import co2,sys\ntry: co2.Coherence.open_durable(sys.argv[1])\nexcept co2.StoreInUseError: sys.exit(0)\nsys.exit(1)"
        self.assertEqual(subprocess.run([sys.executable, "-c", text, str(self.path)], check=False).returncode, 0)
    def test_history_missing_is_ambiguous_after_collection(self) -> None:
        core = self.create(co2.LifecycleConfig(retention=co2.RetentionPolicy()))
        core.register_resource("r", "1"); self.publish(core, "a", "old"); self.publish(core, "b", "new"); core.collect(); core.close()
        core = self.open(); history = core.historical_artifact("old")
        self.assertIsNone(history.record); self.assertTrue(history.identity_fenced)
        self.assertIs(core.historical_attempt("a").state, co2.HistoricalAttemptState.UNKNOWN_OR_COLLECTED)
    def test_compaction_and_storage_accounting(self) -> None:
        core = self.create(); core.register_resource("r", "1"); self.publish(core)
        before = core.storage_statistics(); after = core.compact()
        self.assertEqual(before.logical_image_bytes, after.logical_image_bytes)
        self.assertGreater(after.available_bytes, 0)
        self.assertGreaterEqual(after.observed_store_bytes, after.database_bytes)
        self.assertGreater(after.compaction_headroom_bytes, after.database_bytes)
    def test_invalid_input_and_corruption_translation(self) -> None:
        with self.assertRaises(TypeError): co2.Coherence.create_durable(123)  # type: ignore[arg-type]
        self.path.write_bytes(b"not sqlite")
        with self.assertRaises(co2.StorageError): self.open()
        self.assertEqual(self.path.read_bytes(), b"not sqlite")
    def test_human_and_irreversible_dispositions_survive_recovery(self) -> None:
        core = self.create(); core.register_resource("r", "1")
        for name, kind in [("human", co2.ExecutionKind.HUMAN_DECISION), ("funding", co2.ExecutionKind.IRREVERSIBLE_OPERATION)]:
            core.begin(name, name, resources=["r"], execution=kind); core.complete(name, name, b"historical")
        core.close(); core = self.open(); core.reconcile_source("r", "1")
        actions = {s.computation: s.action for s in core.plan().steps}
        self.assertIs(actions["human"], co2.PlanAction.REVALIDATE); self.assertIs(actions["funding"], co2.PlanAction.ESCALATE)
    def test_langgraph_checkpoint_does_not_restore_adapter_session(self) -> None:
        try:
            from co2.integrations.langgraph import LangGraphAdapter, UnsupportedRecoveryError
        except ImportError:
            self.skipTest("optional LangGraph dependency")
        core = self.create()
        old = LangGraphAdapter("thread", coherence=core)
        old.register_resource("r", "1")
        session = old.session_id
        core.close(); recovered = self.open()
        for source in recovered.authority_status().pending_sources:
            recovered.reconcile_source(source, "1")
        new = LangGraphAdapter("thread", coherence=recovered)
        with self.assertRaises(UnsupportedRecoveryError):
            new.validate_snapshot(session, {"configurable": {"thread_id": "thread"}}, {})
    def test_installed_wheel_matches_public_rust_restart_fixture(self) -> None:
        executable = os.environ.get("CO2_DURABLE_PARITY_BIN")
        if not executable: self.skipTest("set CO2_DURABLE_PARITY_BIN to the built native fixture")
        result = subprocess.run([executable, str(self.path)], text=True, capture_output=True, check=True)
        actual = json.loads(result.stdout)
        self.assertEqual(actual, {"boot": 2, "planning_blocked_before_reconciliation": True,
                                 "historical_approval_retained": True,
                                 "actions": {"assessment": "block", "approval": "revalidate", "funding": "escalate"}})
        core = self.open()
        self.assertEqual(core.authority_status().boot, 3)
        self.assertIsNotNone(core.historical_artifact("approval").record)

    def test_typed_provider_owner_recovery_and_closed_handles(self) -> None:
        from co2.runtime import ProviderAuthority, ResourceSnapshot, available_provider_implementations
        if "co2.bounded-expression" not in available_provider_implementations():
            self.skipTest("expression provider native feature")
        from co2.integrations.bounded_expression import expression_installation, PROFILE
        core = self.create(); core.register_resource("r", "1")
        owner = ProviderAuthority(core)
        provider = owner.enroll(expression_installation(), "provider", configuration_version="v1", profiles=[PROFILE])
        prepared = provider.prepare("c", b"(read 0)", profile=PROFILE, resources=[ResourceSnapshot("r", "1", b"7")])
        evidence = provider.execute(prepared); record = owner.admit(prepared, evidence)
        core.close()
        with self.assertRaises(co2.AuthorityClosedError): provider.execute(prepared)
        core = self.open(); core.reconcile_source("r", "1")
        self.assertEqual(core.authority_status().pending_providers, ("provider",))
        owner = ProviderAuthority(core)
        owner.enroll(expression_installation(), "provider", configuration_version="reviewed-again", profiles=[PROFILE])
        with self.assertRaises(co2.EvidenceAdmissionError): owner.admit(prepared, evidence)
        self.assertIsNotNone(core.historical_artifact(record.artifact.id).record)
        self.assertIs(core.authority_status().readiness, co2.AuthorityReadiness.READY)


class OptionalPersistenceTests(unittest.TestCase):
    def test_default_constructor_and_close_work_in_every_build(self) -> None:
        core = co2.Coherence()
        self.assertFalse(core.authority_status().durable)
        core.close()
        with self.assertRaises(co2.AuthorityClosedError): core.plan()
    def test_base_build_reports_explicit_native_feature_requirement(self) -> None:
        if co2.persistence_available(): self.skipTest("persistence-enabled build")
        with self.assertRaises(co2.PersistenceUnavailableError): co2.Coherence.open_durable("never-created.db")
