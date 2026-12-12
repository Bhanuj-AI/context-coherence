"""Behavioral routing, Git diff, stable-status and full-qualification contracts."""
from __future__ import annotations

import copy
from pathlib import Path
import subprocess
import tempfile
import unittest
from tools.ci_changes import SUITES, PYTHON_SUITES, WORKFLOWS, affected, detect, check_needs

ROOT = Path(__file__).resolve().parents[1]
PYPROJECT = '''[build-system]
requires = ["maturin==1.10.2"]
build-backend = "maturin"
[project]
name = "context-coherence"
version = "0.1.1"
requires-python = ">=3.11,<3.15"
dependencies = []
description = "original"
readme = "README.md"
classifiers = ["Typing :: Typed"]
authors = [{name = "original"}]
maintainers = [{name = "original"}]
keywords = ["original"]
[project.urls]
Homepage = "https://example.invalid"
[project.optional-dependencies]
langgraph = ["langgraph==1.2.24"]
[tool.maturin]
features = ["extension-module"]
'''


class PathSelection(unittest.TestCase):
    def test_representative_direct_and_transitive_consumers(self) -> None:
        cases = {
            "docs/concepts.md": {"artifacts"},
            "README.md": {"artifacts"},
            "assets/provider-host.png": {"artifacts"},
            "LICENSES/SQLite.txt": {"artifacts"},
            "release-manifest.txt": {"artifacts"},
            "src/domain.rs": set(SUITES),
            "Cargo.lock": set(SUITES),
            ".cargo/config.toml": set(SUITES),
            "bindings/python/src/lib.rs": PYTHON_SUITES,
            "crates/provider-spi/src/lib.rs": PYTHON_SUITES,
            "providers/bounded-expression/src/lib.rs": PYTHON_SUITES,
            "pyproject.toml": PYTHON_SUITES,
            "uv.lock": PYTHON_SUITES,
            "python/co2/_models.py": PYTHON_SUITES,
            "python/co2/integrations/langgraph.py": {"sdk", "langgraph", "artifacts"},
            "python/co2/integrations/openai_agents.py": {"openai_agents", "artifacts"},
            "python/co2/integrations/google_adk.py": {"google_adk", "artifacts"},
            "python/co2/integrations/_claude_worker.py": {"claude_agents", "artifacts"},
            "python/co2/integrations/__init__.py": PYTHON_SUITES,
            "python_tests/test_hardening.py": {"sdk", "langgraph", "artifacts"},
            "agent_frameworks_tests/openai_agents/test_openai_agents.py": {"openai_agents", "artifacts"},
            "agent_frameworks_tests/google_adk/test_adk_lifecycle.py": {"google_adk", "artifacts"},
            "agent_frameworks_tests/claude_agents/test_claude_lifecycle.py": {"claude_agents", "artifacts"},
            "agent_frameworks_tests/langgraph_tests/test_integration.py": {"langgraph", "artifacts"},
            "tests/hardening.rs": {"core", "sdk", "artifacts"},
            "examples/python_sdk_parity.rs": {"core", "sdk", "artifacts"},
            "examples/quickstart.py": {"sdk", "langgraph", "artifacts"},
            "examples/claude_agents_lending.py": {"claude_agents", "artifacts"},
            "examples/llm_lending.py": {"langgraph", "artifacts"},
            "llm_tests/test_llm_lending.py": {"langgraph", "artifacts"},
            "provider_tests/test_spi.py": {"sdk", "langgraph", "artifacts"},
            "tools/audit_dependencies.py": {"artifacts"},
            "tools/ci_changes.py": set(SUITES),
            ".github/workflows/ci.yml": set(SUITES),
            ".github/workflows/release.yml": {"artifacts"},
            "requirements/audit.txt": {"artifacts"},
            "requirements/test.txt": {"langgraph", "artifacts"},
            "new-runtime/config.toml": set(SUITES),
            "tools/new_build_helper.py": set(SUITES),
            "examples/new_shared_helper.py": set(SUITES),
        }
        for path, suites in cases.items():
            with self.subTest(path=path):
                self.assertEqual(affected([path]), suites)
        for suite, name in WORKFLOWS.items():
            with self.subTest(workflow=name):
                self.assertEqual(affected([".github/workflows/" + name]), {suite, "artifacts"})

    def test_combined_changes_union_consumers_and_empty_diff_runs_no_suite(self) -> None:
        self.assertEqual(affected([]), set())
        paths = ["python/co2/integrations/openai_agents.py", "python/co2/integrations/google_adk.py", "docs/concepts.md"]
        self.assertEqual(affected(paths), {"openai_agents", "google_adk", "artifacts"})

    def test_invalid_paths_cannot_silently_skip_validation(self) -> None:
        for path in ["../README.md", "/README.md", "docs\\readme.md", ""]:
            with self.subTest(path=path):
                self.assertEqual(affected([path]), set(SUITES))


class GitDiff(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(); self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.name", "Co2 CI test")
        self.git("config", "user.email", "ci@example.invalid")
        self.base = self.commit({"README.md": "base"})

    def git(self, *args: str) -> str:
        return subprocess.check_output(["git", *args], cwd=self.root, stderr=subprocess.DEVNULL, text=True).strip()

    def commit(self, files: dict[str, str | None]) -> str:
        for name, value in files.items():
            p = self.root / name
            if value is None: p.unlink()
            else: p.parent.mkdir(parents=True, exist_ok=True); p.write_text(value)
        self.git("add", "."); self.git("commit", "--allow-empty", "-qm", "fixture")
        return self.git("rev-parse", "HEAD")

    def test_push_uses_entire_push_range_not_only_last_commit(self) -> None:
        self.commit({"src/domain.rs": "changed"})
        head = self.commit({"README.md": "docs"})
        plan = detect(self.root, {"before": self.base}, "push", head)
        self.assertEqual(set(plan["suites"]), set(SUITES))
        self.assertTrue(plan["full"]); self.assertFalse(plan["full_matrix"])

    def test_documentation_only_push_is_packaging_only(self) -> None:
        head = self.commit({"docs/spacing and unicode é.md": "public"})
        plan = detect(self.root, {"before": self.base}, "push", head)
        self.assertEqual(plan["suites"], ["artifacts"]); self.assertFalse(plan["full"])
        self.assertTrue(plan["source_only"])

    def test_source_only_requires_markdown_and_no_other_changes(self) -> None:
        for path in ["Cargo.lock", "docs/helper.py", "assets/logo.png", "tools/audit_dependencies.py",
                     "THIRD_PARTY_NOTICES.md", ".github/workflows/release-artifacts.yml"]:
            with self.subTest(path=path):
                base = self.git("rev-parse", "HEAD")
                head = self.commit({"README.md": path, path: "changed"})
                self.assertFalse(detect(self.root, {"before": base}, "push", head)["source_only"])
        plan = self.pyproject_plan(PYPROJECT.replace('description = "original"', 'description = "updated"'))
        self.assertFalse(plan["source_only"])

    def test_documentation_inventory_changes_must_match_same_diff(self) -> None:
        base = self.commit({"release-manifest.txt": "README.md\nrelease-manifest.txt\n"})
        head = self.commit({"docs/new.md": "public", "release-manifest.txt": "README.md\ndocs/new.md\nrelease-manifest.txt\n"})
        self.assertTrue(detect(self.root, {"before": base}, "push", head)["source_only"])
        invalid = self.commit({"docs/new.md": "updated", "release-manifest.txt": "README.md\ndocs/new.md\nrelease-manifest.txt\nsrc/lib.rs\n"})
        self.assertFalse(detect(self.root, {"before": head}, "push", invalid)["source_only"])
        deleted = self.commit({"docs/new.md": None, "release-manifest.txt": "README.md\nrelease-manifest.txt\n"})
        self.assertFalse(detect(self.root, {"before": invalid}, "push", deleted)["source_only"])
        deleted_from_valid = self.commit({"docs/new.md": "public", "release-manifest.txt": "README.md\ndocs/new.md\nrelease-manifest.txt\n"})
        head = self.commit({"docs/new.md": None, "release-manifest.txt": "README.md\nrelease-manifest.txt\n"})
        self.assertTrue(detect(self.root, {"before": deleted_from_valid}, "push", head)["source_only"])

    def pyproject_plan(self, content: str, other_files: dict[str, str] | None = None) -> dict:
        base = self.commit({"pyproject.toml": PYPROJECT})
        head = self.commit({"pyproject.toml": content, **(other_files or {})})
        return detect(self.root, {"before": base}, "push", head)

    def test_descriptive_metadata_only_avoids_framework_and_sdk_jobs(self) -> None:
        changes = {
            'description = "original"': 'description = "updated"',
            'readme = "README.md"': 'readme = {file = "docs/package-description.md", content-type = "text/markdown"}',
            'classifiers = ["Typing :: Typed"]': 'classifiers = ["Typing :: Typed", "Intended Audience :: Developers"]',
            'authors = [{name = "original"}]': 'authors = [{name = "updated"}]',
            'maintainers = [{name = "original"}]': 'maintainers = [{name = "updated"}]',
            'keywords = ["original"]': 'keywords = ["updated"]',
            'Homepage = "https://example.invalid"': 'Homepage = "https://updated.invalid"\nDocumentation = "https://docs.invalid"',
        }
        for old, new in changes.items():
            with self.subTest(field=old):
                self.assertEqual(self.pyproject_plan(PYPROJECT.replace(old, new))["suites"], ["artifacts"])
        combined = PYPROJECT
        for old, new in changes.items():
            combined = combined.replace(old, new)
        self.assertEqual(self.pyproject_plan(combined)["suites"], ["artifacts"])
        self.assertEqual(self.pyproject_plan(PYPROJECT + "\n# formatting only\n")["suites"], ["artifacts"])

    def test_dependency_identity_build_and_unknown_metadata_changes_keep_python_consumers(self) -> None:
        changes = {
            'name = "context-coherence"': 'name = "changed-package"',
            'version = "0.1.1"': 'version = "0.2.0"',
            'requires-python = ">=3.11,<3.15"': 'requires-python = ">=3.12,<3.15"',
            'dependencies = []': 'dependencies = ["example-package==1.0"]',
            'langgraph==1.2.24': 'langgraph==1.2.25',
            'maturin==1.10.2': 'maturin==1.10.3',
            'build-backend = "maturin"': 'build-backend = "another_backend"',
            'features = ["extension-module"]': 'features = ["extension-module", "persistence"]',
            '[project]\n': '[project]\nunknown-setting = true\n',
        }
        for old, new in changes.items():
            with self.subTest(field=old):
                content = PYPROJECT.replace(old, new).replace('description = "original"', 'description = "updated"')
                self.assertEqual(set(self.pyproject_plan(content)["suites"]), PYTHON_SUITES)

    def test_metadata_exception_preserves_consumers_of_other_changed_files(self) -> None:
        metadata = PYPROJECT.replace('description = "original"', 'description = "updated"')
        plan = self.pyproject_plan(metadata, {"python/co2/integrations/google_adk.py": "changed"})
        self.assertEqual(set(plan["suites"]), {"google_adk", "artifacts"})
        plan = self.pyproject_plan(metadata, {"src/domain.rs": "changed"})
        self.assertEqual(set(plan["suites"]), set(SUITES))

    def test_missing_malformed_and_type_changed_pyproject_cannot_claim_metadata_exception(self) -> None:
        for content in ['[project]\nname = [', '[project]\nname = "duplicate"\nname = "duplicate"', 'project = "wrong type"']:
            with self.subTest(content=content):
                self.assertEqual(set(self.pyproject_plan(content)["suites"]), PYTHON_SUITES)
        for old, new in [(None, PYPROJECT), (PYPROJECT, None), ('[project]\nname = [', PYPROJECT)]:
            with self.subTest(old=old, new=new):
                base = self.commit({"pyproject.toml": old})
                head = self.commit({"pyproject.toml": new})
                self.assertEqual(set(detect(self.root, {"before": base}, "push", head)["suites"]), PYTHON_SUITES)
        base = self.commit({"pyproject.toml": PYPROJECT + 'unknown-setting = true\n'})
        head = self.commit({"pyproject.toml": PYPROJECT + 'unknown-setting = 1\n'})
        self.assertEqual(set(detect(self.root, {"before": base}, "push", head)["suites"]), PYTHON_SUITES)

    def test_metadata_selection_uses_pr_history_and_full_qualification_stays_unfiltered(self) -> None:
        base = self.commit({"pyproject.toml": PYPROJECT})
        head = self.commit({"pyproject.toml": PYPROJECT.replace('description = "original"', 'description = "updated"')})
        event = {"pull_request": {"base": {"sha": base}, "head": {"sha": head}}}
        self.assertEqual(detect(self.root, event, "pull_request", head)["suites"], ["artifacts"])
        for name, force in [("workflow_dispatch", False), ("workflow_call", False), ("push", True)]:
            with self.subTest(event=name):
                self.assertEqual(set(detect(self.root, {"before": base}, name, head, force)["suites"]), set(SUITES))

    def test_rename_and_deletion_route_both_old_and_new_consumers(self) -> None:
        old = "python/co2/integrations/openai_agents.py"
        base = self.commit({old: "module"})
        head = self.commit({old: None, "python/co2/integrations/google_adk.py": "module"})
        self.assertEqual(set(detect(self.root, {"before": base}, "push", head)["suites"]), {"openai_agents", "google_adk", "artifacts"})
        deleted = self.commit({"python/co2/integrations/google_adk.py": None})
        self.assertEqual(set(detect(self.root, {"before": head}, "push", deleted)["suites"]), {"google_adk", "artifacts"})

    def test_large_diff_does_not_truncate_after_github_path_filter_limit(self) -> None:
        head = self.commit({**{f"docs/{n}.md": "public" for n in range(401)}, "src/store.rs": "changed"})
        self.assertEqual(set(detect(self.root, {"before": self.base}, "push", head)["suites"]), set(SUITES))

    def test_pr_merge_base_excludes_unrelated_base_branch_changes(self) -> None:
        self.git("checkout", "-qb", "feature")
        branch = self.commit({"docs/concepts.md": "changed"})
        self.git("checkout", "-q", "main")
        base = self.commit({"src/domain.rs": "base branch change"})
        self.git("merge", "--no-ff", "feature", "-m", "merge fixture")
        merge = self.git("rev-parse", "HEAD")
        event = {"pull_request": {"base": {"sha": base}, "head": {"sha": branch}}}
        plan = detect(self.root, event, "pull_request", merge)
        self.assertEqual(plan["suites"], ["artifacts"]); self.assertEqual(plan["sha"], merge)

    def test_new_branch_missing_history_and_bad_events_default_to_full(self) -> None:
        for event in [{}, {"before": "0" * 40}, {"before": "b" * 40}, {"before": "--bad"}]:
            with self.subTest(event=event):
                plan = detect(self.root, event, "push", self.base)
                self.assertTrue(plan["full"]); self.assertTrue(plan["full_matrix"])
                self.assertFalse(plan["source_only"])
                self.assertEqual(set(plan["suites"]), set(SUITES))

    def test_manual_and_release_calls_are_unfiltered_even_for_empty_diff(self) -> None:
        for name, force in [("workflow_dispatch", False), ("workflow_call", False), ("push", True)]:
            with self.subTest(name=name, force=force):
                plan = detect(self.root, {"before": self.base}, name, self.base, force)
                self.assertTrue(plan["full"]); self.assertTrue(plan["full_matrix"])
                self.assertFalse(plan["source_only"])
                self.assertEqual(set(plan["suites"]), set(SUITES))

    def test_dirty_checkout_cannot_claim_the_committed_source_identity(self) -> None:
        (self.root / "README.md").write_text("uncommitted changes")
        with self.assertRaisesRegex(ValueError, "exact source commit"):
            detect(self.root, {}, "workflow_dispatch", self.base, True)

    def test_source_checkout_mismatch_rejects_instead_of_reusing_other_commit(self) -> None:
        with self.assertRaisesRegex(ValueError, "exact source commit"):
            detect(self.root, {}, "workflow_dispatch", "a" * 40, True)


class RequiredStatus(unittest.TestCase):
    def needs(self, selected: set[str]) -> dict:
        outputs = {suite: str(suite in selected).lower() for suite in SUITES}
        outputs.update(sha="a" * 40, full=str(selected == set(SUITES)).lower(), full_matrix="false", source_only="false")
        return {"changes": {"result": "success", "outputs": outputs}, **{suite: {"result": "success" if suite in selected else "skipped"} for suite in SUITES}}

    def test_unaffected_skips_do_not_block_required_status(self) -> None:
        for suites in [set(), {"artifacts"}, {"sdk", "langgraph", "artifacts"}, set(SUITES)]:
            check_needs(self.needs(suites), "a" * 40)

    def test_needed_failure_cancellation_or_skip_cannot_turn_green(self) -> None:
        for result in ["failure", "cancelled", "skipped"]:
            data = self.needs({"artifacts"}); data["artifacts"]["result"] = result
            with self.subTest(result=result), self.assertRaisesRegex(ValueError, "did not pass"):
                check_needs(data, "a" * 40)

    def test_failed_detection_missing_outputs_wrong_sha_and_partial_full_reject(self) -> None:
        data = self.needs(set(SUITES))
        for mutate in [lambda d:d["changes"].update(result="failure"), lambda d:d["changes"]["outputs"].pop("sdk"), lambda d:d["changes"]["outputs"].update(sha="b" * 40), lambda d:d["changes"]["outputs"].update(sdk="false"), lambda d:d["changes"]["outputs"].update(full="false"), lambda d:d.pop("core")]:
            modified = copy.deepcopy(data); mutate(modified)
            with self.assertRaises(ValueError): check_needs(modified, "a" * 40)

    def test_full_matrix_requires_all_suites_and_explicit_depth(self) -> None:
        data = self.needs(set(SUITES))
        data["changes"]["outputs"]["full_matrix"] = "true"
        check_needs(data, "a" * 40)
        for depth in ("true", "unknown", None):
            partial = self.needs({"sdk", "artifacts"})
            partial["changes"]["outputs"]["full_matrix"] = depth
            with self.subTest(depth=depth), self.assertRaisesRegex(ValueError, "compatibility-matrix"):
                check_needs(partial, "a" * 40)

    def test_source_only_evidence_must_be_explicit_and_artifact_only(self) -> None:
        data = self.needs({"artifacts"})
        data["changes"]["outputs"]["source_only"] = "true"
        check_needs(data, "a" * 40)
        for selected in [set(), {"sdk", "artifacts"}, set(SUITES)]:
            invalid = self.needs(selected)
            invalid["changes"]["outputs"]["source_only"] = "true"
            with self.subTest(selected=selected), self.assertRaisesRegex(ValueError, "source-only"):
                check_needs(invalid, "a" * 40)
        for value in (None, "unknown"):
            data["changes"]["outputs"]["source_only"] = value
            with self.assertRaisesRegex(ValueError, "source-only"):
                check_needs(data, "a" * 40)

    def test_unselected_job_failure_is_never_hidden(self) -> None:
        data = self.needs({"artifacts"}); data["core"]["result"] = "failure"
        with self.assertRaises(ValueError): check_needs(data, "a" * 40)


class WorkflowBoundaries(unittest.TestCase):
    def test_only_main_pushes_and_all_pull_requests_trigger_routine_ci(self) -> None:
        text = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("on:\n  push:\n    branches: [main]\n  pull_request:\n  workflow_dispatch:\n  workflow_call:", text)

    def test_ci_always_reports_one_stable_status_and_reuses_existing_suites(self) -> None:
        text = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertNotIn("paths-ignore:", text); self.assertNotIn("paths:", text)
        self.assertIn("name: CI\n    if: always()", text)
        self.assertIn("fetch-depth: 0", text); self.assertIn("--check-needs", text)
        for name in WORKFLOWS.values():
            self.assertIn("uses: ./.github/workflows/" + name, text)
            workflow = (ROOT / ".github/workflows" / name).read_text()
            if name == "release-artifacts.yml":
                self.assertIn("workflow_call:\n    inputs:\n      source_only:\n        type: boolean\n        default: false", workflow)
                self.assertIn("workflow_dispatch:", workflow)
            elif name == "rust-core.yml":
                self.assertIn("on: [workflow_call, workflow_dispatch]", workflow)
            else:
                self.assertIn("workflow_call:\n    inputs:\n      full:\n        type: boolean\n        default: true", workflow)
                self.assertIn("workflow_dispatch:", workflow)
                self.assertIn("full: ${{ needs.changes.outputs.full_matrix == 'true' }}", text)

    def test_documentation_fast_path_preserves_full_artifact_job(self) -> None:
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        artifacts = (ROOT / ".github/workflows/release-artifacts.yml").read_text()
        self.assertIn("source_only: ${{ needs.changes.outputs.source_only == 'true' }}", ci)
        self.assertIn("  source-and-wheel:\n", artifacts)
        self.assertIn("if: inputs.source_only\n        run: python tools/prepare_source.py", artifacts)
        guard = "        if: ${{ !inputs.source_only }}"
        for step in ('run: python tools/check_release.py --stage "$RUNNER_TEMP/co2-release"',
                     "name: Build reviewed sources", "name: Validate installed base wheel"):
            self.assertIn("      - " + step + "\n" + guard, artifacts)

    def test_compatibility_matrices_preserve_release_depth(self) -> None:
        prefix = "        python: ${{ fromJSON((inputs.full || github.event_name == 'workflow_dispatch') && "
        for suite, name in WORKFLOWS.items():
            if suite in {"core", "artifacts"}:
                continue
            workflow = (ROOT / ".github/workflows" / name).read_text()
            full = '["3.11","3.12","3.13","3.14"]' if suite == "sdk" else '["3.11","3.14"]'
            routine = '["3.11","3.14"]' if suite == "sdk" else '["3.11"]'
            expected = prefix + repr(full) + " || " + repr(routine) + ") }}"
            with self.subTest(suite=suite):
                self.assertIn(expected, workflow)
        sdk = (ROOT / ".github/workflows/python-sdk.yml").read_text()
        guard = "        if: inputs.full || github.event_name == 'workflow_dispatch' || matrix.python == '3.14'"
        for command in ("cargo fmt --check", "cargo fmt --manifest-path bindings/python/Cargo.toml --check",
                        "cargo test --locked --manifest-path crates/provider-host/Cargo.toml",
                        "cargo test --locked --manifest-path providers/bounded-expression/Cargo.toml"):
            self.assertIn("      - run: " + command + "\n" + guard, sdk)

    def test_native_test_consolidation_preserves_default_and_full_coverage(self) -> None:
        directory = ROOT / ".github/workflows"
        ci = (directory / "ci.yml").read_text()
        core = (directory / "rust-core.yml").read_text()
        sdk = (directory / "python-sdk.yml").read_text()
        self.assertIn("      core_selected: ${{ needs.changes.outputs.core == 'true' }}", ci)
        self.assertIn("      core_selected:\n        description:", sdk)
        self.assertIn("        type: boolean\n        default: false\n  workflow_dispatch:", sdk)
        self.assertIn("      - run: cargo test --locked\n      - run: cargo run --locked", core)
        full = "inputs.full || github.event_name == 'workflow_dispatch'"
        self.assertIn("      - run: cargo test --locked\n        if: " + full
                      + " || (matrix.python == '3.14' && !inputs.core_selected)", sdk)
        self.assertIn("      - run: cargo test --locked --features provider-admission\n        if: " + full + "\n", sdk)
        self.assertIn("      - run: cargo test --locked --features provider-admission -- --skip "
                      "deep_chain_lifecycle_is_safe_in_a_small_stack_subprocess\n"
                      "        if: ${{ !inputs.full && github.event_name != 'workflow_dispatch' "
                      "&& matrix.python == '3.14' }}", sdk)
        self.assertEqual(sdk.count("--skip "), 1)
        self.assertNotIn("--skip ", core)

    def test_rust_cache_is_pinned_and_limited_to_routine_ci(self) -> None:
        directory = ROOT / ".github/workflows"
        pin = "Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0"
        guard = "        if: github.workflow == 'CI' && (github.event_name == 'push' || github.event_name == 'pull_request')"
        save = "          save-if: ${{ github.event_name == 'push' && github.ref == 'refs/heads/main' }}"
        for suite, name in WORKFLOWS.items():
            workflow = (directory / name).read_text()
            if suite == "artifacts":
                self.assertNotIn("rust-cache@", workflow)
                continue
            with self.subTest(suite=suite):
                self.assertEqual(workflow.count("rust-cache@"), 1)
                self.assertIn(guard + "\n        uses: " + pin, workflow)
                self.assertIn(save, workflow)
                self.assertIn("          prefix-key: co2-rust-v1", workflow)
                self.assertIn("          cache-bin: 'false'", workflow)
                self.assertIn("          cache-workspace-crates: 'false'", workflow)
                self.assertIn("          cache-on-failure: 'false'", workflow)
                self.assertLess(workflow.index("uses: dtolnay/rust-toolchain@"), workflow.index(pin))
                if suite == "core":
                    self.assertIn("          key: core\n", workflow)
                    self.assertIn("            . -> target\n", workflow)
                else:
                    key = name.removesuffix(".yml") + "-py${{ steps.python.outputs.python-version }}"
                    self.assertIn("          key: " + key + "\n", workflow)
                    self.assertIn("        id: python\n", workflow)
                    self.assertIn("            bindings/python -> target\n", workflow)
        sdk = (directory / "python-sdk.yml").read_text()
        for workspace in (".", "crates/provider-host", "providers/bounded-expression"):
            self.assertIn("            " + workspace + " -> target\n", sdk)
        for name in ("release-candidate.yml", "release.yml", "release-artifacts.yml"):
            self.assertNotIn("rust-cache@", (directory / name).read_text())

    def test_cancel_only_superseded_routine_events_not_release_or_publish(self) -> None:
        text = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("github.workflow", text)
        self.assertIn("cancel-in-progress: ${{ !inputs.full && github.workflow == 'CI' && (github.event_name == 'push' || github.event_name == 'pull_request') }}", text)
        for name in ["release-candidate.yml", "release.yml"]:
            self.assertIn("cancel-in-progress: false", (ROOT / ".github/workflows" / name).read_text())

    def test_candidate_uses_full_same_revision_ci_before_assembly(self) -> None:
        text = (ROOT / ".github/workflows/release-candidate.yml").read_text()
        self.assertIn("uses: ./.github/workflows/ci.yml\n    with:\n      full: true", text)
        self.assertIn("needs: [source, memory, native, audits, full-ci]", text)


if __name__ == "__main__":
    unittest.main()
