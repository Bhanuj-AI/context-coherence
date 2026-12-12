"""Select native GitHub Actions suites; unknown changes/diffs receive full validation."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import tomllib

SUITES = ("core", "sdk", "langgraph", "openai_agents", "google_adk", "claude_agents", "artifacts")
PYTHON_SUITES = set(SUITES) - {"core"}
WORKFLOWS = dict(zip(SUITES, ("rust-core.yml", "python-sdk.yml", "langgraph.yml", "openai-agents.yml", "google-adk.yml", "claude-agents.yml", "release-artifacts.yml")))
FRAMEWORKS = {"langgraph": "langgraph", "langgraph_tests": "langgraph", "openai_agents": "openai_agents", "google_adk": "google_adk", "claude_agents": "claude_agents", "_claude_worker": "claude_agents"}
# Only descriptive fields may avoid runtime tests. Unknown/build/dependency fields
# retain the existing conservative Python-suite fan-out.
DESCRIPTIVE_METADATA = {"readme", "description", "classifiers", "urls", "authors", "maintainers", "keywords"}


def affected(paths: list[str], *, descriptive_pyproject: bool = False) -> set[str]:
    """Union direct consumers and their transitive callers, including source packaging."""
    selected: set[str] = set()
    for path in paths:
        parts = PurePosixPath(path).parts
        if not parts or path.startswith("/") or ".." in parts or "\\" in path:
            return set(SUITES)
        selected.add("artifacts")  # Every public input is checked against the release allowlist.
        if path == "pyproject.toml" and descriptive_pyproject:
            continue
        if path.endswith(".md") or path.startswith(("docs/", "assets/", "LICENSES/")) or path in {"LICENSE", "NOTICE", ".gitignore", "release-manifest.txt"}:
            continue
        if path in {"tools/ci_changes.py", "tools/test_ci_changes.py", ".github/workflows/ci.yml"} or path.startswith("src/") or path in {"Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "rustfmt.toml", ".rustfmt.toml"} or path.startswith(".cargo/"):
            selected.update(SUITES)
        elif path.startswith(("bindings/", "crates/", "providers/")) or path in {"pyproject.toml", "uv.lock"}:
            selected.update(PYTHON_SUITES)
        elif path.startswith("python/co2/integrations/"):
            framework = FRAMEWORKS.get(PurePosixPath(path).stem)
            if framework:
                selected.add(framework)
                if framework == "langgraph":
                    selected.add("sdk")  # SDK mypy follows the durable LangGraph fixture.
            else:
                selected.update(PYTHON_SUITES)  # Common provider/runtime and package contracts.
        elif path.startswith("python/"):
            selected.update(PYTHON_SUITES)
        elif path.startswith("agent_frameworks_tests/"):
            framework = FRAMEWORKS.get(parts[1]) if len(parts) > 1 else None
            selected.update({framework} if framework else PYTHON_SUITES)
        elif path.startswith("python_tests/"):
            selected.update({"sdk", "langgraph"})  # Both workflows type-check this tree.
        elif path.startswith(("provider_tests/", "wasmtime_tests/")):
            selected.update({"sdk", "langgraph"})  # Full native execution remains a candidate gate.
        elif path.startswith("tests/") or path.startswith("examples/") and path.endswith(".rs"):
            selected.update({"core", "sdk"})
        elif path in {"requirements/test.in", "requirements/test.txt"}:
            selected.add("langgraph")
        elif path.startswith("llm_tests/") or path == "examples/llm_lending.py":
            selected.add("langgraph")
        elif path.startswith("examples/"):
            framework = {"langgraph_lending.py": "langgraph", "openai_agents_lending.py": "openai_agents", "google_adk_lending.py": "google_adk", "claude_agents_lending.py": "claude_agents"}.get(PurePosixPath(path).name)
            if framework:
                selected.add(framework)
            elif PurePosixPath(path).name in {"lending.py", "quickstart.py", "durable_restart.py", "provider_substitution.py", "wasmtime_selective.py", "lifecycle_workload.py"}:
                selected.update({"sdk", "langgraph"})
            else:
                selected.update(SUITES)
        elif path.startswith(".github/workflows/"):
            suite = next((suite for suite, name in WORKFLOWS.items() if path == ".github/workflows/" + name), None)
            if suite:
                selected.add(suite)
            elif PurePosixPath(path).name not in {"release-candidate.yml", "release.yml"}:
                selected.update(SUITES)
        elif path in {"tools/audit_dependencies.py", "tools/build_release.py", "tools/check_release.py", "tools/prepare_source.py", "tools/release_candidate.py", "tools/verify_installation.py", "tools/test_audit_dependencies.py", "tools/test_distribution_contract.py", "tools/test_release.py", "tools/test_release_candidate.py", "requirements/build.in", "requirements/build.txt", "requirements/test.in", "requirements/test.txt", "requirements/audit.in", "requirements/audit.txt", "deny.toml"}:
            continue
        else:
            selected.update(SUITES)
    return selected


def git(root: Path, *arguments: str) -> str:
    return subprocess.check_output(["git", *arguments], cwd=root, text=True, stderr=subprocess.DEVNULL)


def descriptive_pyproject_change(root: Path, base: str, head: str) -> bool:
    """Prove that committed TOML differs only in known descriptive fields."""
    try:
        snapshots = []
        for revision in (base, head):
            data = tomllib.loads(git(root, "show", revision + ":pyproject.toml"))
            project = data.get("project")
            if not isinstance(project, dict):
                return False
            for name in DESCRIPTIVE_METADATA:
                project.pop(name, None)
            # JSON preserves scalar types (e.g. true versus 1), unlike dict equality.
            snapshots.append(json.dumps(data, sort_keys=True, allow_nan=False))
        return snapshots[0] == snapshots[1]
    except (ValueError, TypeError, subprocess.CalledProcessError):
        return False


DOCUMENTATION_ROOTS = {"README.md", "ARCHITECTURE.md", "CHANGELOG.md", "CONTRIBUTING.md", "SECURITY.md"}


def documentation_path(path: str) -> bool:
    parts = PurePosixPath(path).parts
    return (
        bool(parts) and not path.startswith("/") and ".." not in parts
        and "\\" not in path
        and (path in DOCUMENTATION_ROOTS or (path.startswith("docs/") and path.endswith(".md")))
    )


def source_only_change(root: Path, base: str, head: str, paths: list[str]) -> bool:
    """Only reviewed Markdown changes may avoid the native wheel build."""
    docs = set(paths) - {"release-manifest.txt"}
    if not docs or not all(documentation_path(path) for path in docs):
        return False
    if "release-manifest.txt" not in paths:
        return True
    # Inventory changes may only add/remove documentation in this same diff.
    def entries(revision: str) -> set[str]:
        return {line.strip() for line in git(root, "show", revision + ":release-manifest.txt").splitlines()
                if line.strip() and not line.startswith("#")}
    return (entries(base) ^ entries(head)) <= docs


def detect(root: Path, event: dict, name: str, sha: str, force_full: bool = False) -> dict:
    if not re.fullmatch(r"[a-f0-9]{40}", sha) or git(root, "rev-parse", "HEAD").strip() != sha:
        raise ValueError("CI checkout must match its exact source commit")
    try:
        git(root, "diff", "--quiet", "HEAD", "--")
    except subprocess.CalledProcessError:
        raise ValueError("CI checkout must match its exact source commit") from None
    if force_full or name in {"workflow_dispatch", "workflow_call"}:
        return {"sha": sha, "full": True, "full_matrix": True, "source_only": False, "suites": list(SUITES), "reason": "unfiltered manual/release validation"}
    try:
        if name == "push":
            base, head = event["before"], sha
        elif name == "pull_request":
            base, head = event["pull_request"]["base"]["sha"], event["pull_request"]["head"]["sha"]
        else:
            raise ValueError("unsupported change event")
        if any(not isinstance(value, str) or not re.fullmatch(r"[a-f0-9]{40}", value) or value == "0" * 40 for value in (base, head)):
            raise ValueError("missing diff revision")
        if name == "pull_request":
            base = git(root, "merge-base", base, head).strip()
        # No rename detection: renamed files appear as deletion + addition, routing both paths.
        paths = [path for path in git(root, "diff", "--no-renames", "--name-only", "-z", base, head, "--").split("\0") if path]
        descriptive = "pyproject.toml" in paths and descriptive_pyproject_change(root, base, head)
        selected = affected(paths, descriptive_pyproject=descriptive)
        source_only = selected == {"artifacts"} and source_only_change(root, base, head, paths)
        return {"sha": sha, "full": selected == set(SUITES), "full_matrix": False, "source_only": source_only, "suites": [suite for suite in SUITES if suite in selected], "reason": "changed paths and transitive consumers"}
    except (KeyError, TypeError, ValueError, subprocess.CalledProcessError):
        return {"sha": sha, "full": True, "full_matrix": True, "source_only": False, "suites": list(SUITES), "reason": "diff unavailable; conservative full validation"}


def check_needs(needs: dict, sha: str) -> None:
    """The stable required check succeeds only for this commit and all selected suites."""
    if set(needs) != {"changes", *SUITES} or needs["changes"].get("result") != "success":
        raise ValueError("change detection failed or dependency jobs are missing")
    outputs = needs["changes"].get("outputs", {})
    if outputs.get("sha") != sha or not re.fullmatch(r"[a-f0-9]{40}", sha):
        raise ValueError("CI results belong to a different source commit")
    for suite in SUITES:
        selected = outputs.get(suite)
        result = needs[suite].get("result")
        if selected not in {"true", "false"} or result not in {"success", "skipped"} or selected == "true" and result != "success":
            raise ValueError("required CI suite did not pass: " + suite)
    if outputs.get("full") != str(all(outputs[suite] == "true" for suite in SUITES)).lower():
        raise ValueError("inconsistent full-validation evidence")
    if outputs.get("full_matrix") not in {"true", "false"} or (outputs["full_matrix"] == "true" and outputs["full"] != "true"):
        raise ValueError("inconsistent compatibility-matrix evidence")
    source_only = outputs.get("source_only")
    if source_only not in {"true", "false"} or (source_only == "true" and (
            outputs["full_matrix"] != "false" or {s for s in SUITES if outputs[s] == "true"} != {"artifacts"})):
        raise ValueError("inconsistent source-only validation evidence")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check-needs", action="store_true")
    args = parser.parse_args()
    if args.check_needs:
        check_needs(json.loads(os.environ["CI_NEEDS"]), os.environ["GITHUB_SHA"])
        print("Selected CI suites passed for " + os.environ["GITHUB_SHA"])
        return
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    plan = detect(Path.cwd(), event, os.environ["GITHUB_EVENT_NAME"], os.environ["GITHUB_SHA"], os.environ.get("CI_FULL") == "true")
    outputs = {suite: str(suite in plan["suites"]).lower() for suite in SUITES}
    outputs.update(sha=plan["sha"], full=str(plan["full"]).lower(),
                   full_matrix=str(plan["full_matrix"]).lower(),
                   source_only=str(plan["source_only"]).lower())
    with open(os.environ["GITHUB_OUTPUT"], "a") as target:
        target.write("".join(f"{key}={value}\n" for key, value in outputs.items()))
    print(json.dumps(plan, sort_keys=True))


if __name__ == "__main__":
    main()
