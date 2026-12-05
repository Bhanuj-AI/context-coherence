"""Seal and verify Co2 base release candidates; never build or publish packages."""
from __future__ import annotations

import argparse
from datetime import datetime, timedelta, timezone
from email.parser import BytesParser
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import urllib.error
import urllib.request
import zipfile

if __package__:
    from .check_release import audit, manifest
else:
    from check_release import audit, manifest
import tomllib

ROOT = Path(__file__).resolve().parents[1]
REPOSITORY = "Bhanuj-AI/context-coherence"
WORKFLOW = ".github/workflows/release-candidate.yml"
PUBLISH_WORKFLOW = ".github/workflows/release.yml"
PROJECT = "context-coherence"
PYTHONS = ("3.11", "3.12", "3.13", "3.14")
PLATFORMS = {"ubuntu-24.04": "manylinux_2_34_x86_64", "ubuntu-24.04-arm": "manylinux_2_34_aarch64", "macos-26": "macosx_11_0_arm64"}
# Full routine suites are required inside the candidate run, even for docs-only source changes.
FULL_CI_JOBS = {"changes", "CI", "core / core", "artifacts / source-and-wheel"} | {f"sdk / sdk ({py})" for py in PYTHONS} | {f"{suite} / {job} ({py})" for suite, job in (("langgraph", "integration"), ("openai_agents", "openai_agents"), ("google_adk", "google_adk"), ("claude_agents", "claude_agents")) for py in ("3.11", "3.14")}
JOBS = {"source", "audits", "assemble", "native-macos-arm64-apfs"} | {f"memory-{host}-{py}" for host in PLATFORMS for py in PYTHONS} | {"full-ci / " + name for name in FULL_CI_JOBS}
MAX_AGE = timedelta(days=7)
MAX_BYTES = 128 * 1024 * 1024


def require(condition: object, reason: str) -> None:
    if not condition:
        raise ValueError(reason)


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def now() -> datetime:
    return datetime.now(timezone.utc)


def timestamp(value: str) -> datetime:
    require(isinstance(value, str), "invalid timestamp type")
    try:
        result = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        raise ValueError("invalid release timestamp") from None
    require(result.tzinfo is not None, "timestamp needs timezone")
    return result


def load(path: Path) -> dict:
    def pairs(items: list[tuple[str, object]]) -> dict:
        result = {}
        for k, v in items:
            require(k not in result, "duplicate JSON field")
            result[k] = v
        return result
    value = json.loads(path.read_text(), object_pairs_hook=pairs)
    require(isinstance(value, dict), "expected JSON object")
    return value


def output(name: str, value: object) -> None:
    text = str(value)
    require("\n" not in text and "\r" not in text, "unsafe workflow output")
    if os.environ.get("GITHUB_OUTPUT"):
        with open(os.environ["GITHUB_OUTPUT"], "a") as target:
            target.write(f"{name}={text}\n")
    print(f"{name}={text}")


def request_json(url: str, *, github: bool = False, missing: bool = False, array: bool = False) -> dict | list | None:
    headers = {"Accept": "application/json", "User-Agent": "co2-release-review"}
    if github:
        require(url.startswith("https://api.github.com/repos/" + REPOSITORY + "/"), "foreign GitHub API")
        token = os.environ.get("GH_TOKEN")
        require(bool(token), "read-only GitHub token required")
        headers.update(Authorization="Bearer " + token, **{"X-GitHub-Api-Version": "2022-11-28"})
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            raise ValueError("release API redirect rejected")
    try:
        opener = urllib.request.build_opener(NoRedirect)
        with opener.open(urllib.request.Request(url, headers=headers), timeout=30) as response:
            require(response.geturl() == url, "unexpected API redirect")
            data = response.read(8 * 1024 * 1024 + 1)
            require(len(data) <= 8 * 1024 * 1024, "API response too large")
            value = json.loads(data)
            require(isinstance(value, list if array else dict), "invalid API response")
            return value
    except urllib.error.HTTPError as error:
        if error.code == 404 and missing:
            return None
        raise ValueError(f"release API returned HTTP {error.code}") from None


def github(path: str) -> dict:
    value = request_json("https://api.github.com/repos/" + REPOSITORY + "/" + path, github=True)
    require(isinstance(value, dict), "invalid GitHub object")
    return value


def version(root: Path = ROOT) -> str:
    project = tomllib.loads((root / "pyproject.toml").read_text())["project"]
    require(project["name"] == PROJECT, "unexpected project name")
    value = project["version"]
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", value), "expected stable public version")
    return value


def inventory(commit: str, root: Path = ROOT) -> dict[str, str]:
    require(re.fullmatch(r"[a-f0-9]{40}", commit), "invalid source commit")
    require(subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip() == commit, "checkout must match candidate commit")
    require(subprocess.run(["git", "diff", "HEAD", "--quiet", "--"], cwd=root).returncode == 0, "source checkout changed")
    names = manifest(root)
    tracked = subprocess.check_output(["git", "ls-files", "-z"], cwd=root).decode().rstrip("\0").split("\0")
    require(set(names) == set(tracked), "committed source must equal reviewed allowlist")
    # Bind raw Git blobs, not only Git's filter/line-ending-normalized clean check.
    import io
    data = subprocess.check_output(["git", "cat-file", "--batch"], cwd=root, input="".join(f"{commit}:{name}\n" for name in names).encode())
    stream = io.BytesIO(data)
    result = {}
    for name in names:
        header = stream.readline().split()
        require(len(header) == 3 and header[1] == b"blob", "missing committed source blob")
        payload = stream.read(int(header[2]))
        require(stream.read(1) == b"\n", "invalid source blob framing")
        result[name] = hashlib.sha256(payload).hexdigest()
        require(result[name] == digest(root / name), "source bytes differ from raw commit")
    require(not stream.read(), "unexpected source blobs")
    return result


def source_map(records: list[dict]) -> dict[str, str]:
    require(isinstance(records, list), "missing source inventory")
    require(all(isinstance(x, dict) and set(x) == {"path", "sha256"} for x in records), "malformed source inventory")
    result = {x["path"]: x["sha256"] for x in records}
    require(len(result) == len(records), "duplicate source path")
    return result


def metadata(data: bytes, expected_version: str) -> None:
    message = BytesParser().parsebytes(data)
    for key in ("Name", "Version", "Requires-Python"):
        require(len(message.get_all(key, [])) == 1, "missing or duplicate package metadata")
    require(message["Name"] == PROJECT and message["Version"] == expected_version, "package identity differs")
    require(set(message["Requires-Python"].replace(" ", "").split(",")) == {">=3.11", "<3.15"}, "unexpected Python range")


def wheel_names(release_version: str) -> set[str]:
    return {f"context_coherence-{release_version}-cp{py.replace('.', '')}-cp{py.replace('.', '')}-{tag}.whl" for py in PYTHONS for tag in PLATFORMS.values()}


def validate_source(path: Path, sidecar: Path, hashes: dict[str, str], release_version: str) -> None:
    data = load(sidecar)
    require(data.get("schema") == 1 and data.get("sdist") == path.name and data.get("sha256") == digest(path), "source archive binding differs")
    require(source_map(data.get("source_files")) == hashes, "source inventory differs from commit")
    with tarfile.open(path) as archive:
        total = 0
        for count, member in enumerate(archive, start=1):
            total += member.size
            require(count <= 2 * len(hashes) + 10 and total <= MAX_BYTES, "oversized source archive")
    audit(path, sorted(hashes))
    seen = set()
    with tarfile.open(path) as archive:
        total = 0
        for member in archive.getmembers():
            if not member.isfile():
                continue  # audit already rejects links/special members
            prefix, relative = member.name.split("/", 1)
            require(prefix == f"context_coherence-{release_version}" and relative not in seen, "source path collision")
            seen.add(relative)
            total += member.size
            require(total <= MAX_BYTES and member.size <= MAX_BYTES, "oversized source archive")
            stream = archive.extractfile(member)
            assert stream is not None
            value = stream.read()
            if relative == "PKG-INFO":
                metadata(value, release_version)
            else:
                require(hashlib.sha256(value).hexdigest() == hashes.get(relative), "source bytes differ")
    require(seen == set(hashes) | {"PKG-INFO"}, "incomplete source distribution")


def validate_wheel(path: Path, hashes: dict[str, str], release_version: str) -> None:
    require(path.name in wheel_names(release_version), "unsupported wheel tag, ABI or native variant")
    data = load(path.with_suffix(".build.json"))
    require(data.get("public_index_candidate") is True and data.get("variant") == "base" and data.get("features") == [], "only base wheels may be published")
    require(source_map(data.get("source_files")) == hashes, "wheel source differs from commit")
    require(data.get("source_sha256") == hashlib.sha256(json.dumps(hashes, sort_keys=True).encode()).hexdigest(), "wheel source digest differs")
    with zipfile.ZipFile(path) as archive:
        require(len(archive.infolist()) <= len(hashes) + 10 and sum(x.file_size for x in archive.infolist()) <= MAX_BYTES, "oversized wheel")
    audit(path, sorted(hashes))
    with zipfile.ZipFile(path) as archive:
        names = archive.namelist()
        require(len(names) == len(set(names)), "duplicate wheel entry")
        require(sum(x.file_size for x in archive.infolist()) <= MAX_BYTES, "oversized wheel")
        metas = [n for n in names if n.endswith(".dist-info/METADATA")]
        require(len(metas) == 1, "ambiguous wheel metadata")
        metadata(archive.read(metas[0]), release_version)
        for name in names:
            if "python/" + name in hashes:
                require(hashlib.sha256(archive.read(name)).hexdigest() == hashes["python/" + name], "wheel Python source substitution")
        wheel = BytesParser().parsebytes(archive.read(metas[0].replace("METADATA", "WHEEL")))
        expected_tag = path.name.removeprefix(f"context_coherence-{release_version}-").removesuffix(".whl")
        require(wheel.get_all("Tag") == [expected_tag], "wheel filename and metadata tags differ")
    if "manylinux" in path.name:
        report = path.with_suffix(".auditwheel.txt")
        tag = expected_tag.split("-", 2)[2]
        require(report.is_file(), "missing Linux portability audit")
        text = report.read_text()
        require(path.name in text and re.search(r'consistent with the following platform tag:\s*"' + re.escape(tag) + r'"', text), "Linux portability audit does not match wheel/promised tag")


def expected_paths(release_version: str) -> set[str]:
    wheels = wheel_names(release_version)
    return {"dist/" + n for n in wheels} | {f"dist/context_coherence-{release_version}.tar.gz", "evidence/source.build.json"} | {"evidence/" + n.removesuffix(".whl") + ".build.json" for n in wheels} | {"evidence/" + n.removesuffix(".whl") + ".auditwheel.txt" for n in wheels if "manylinux" in n}


def validate_bundle(directory: Path, expected_digest: str, commit: str, release_version: str, hashes: dict[str, str]) -> dict:
    require(not directory.is_symlink(), "linked candidate directory")
    directory = directory.resolve(strict=True)
    require(re.fullmatch(r"[a-f0-9]{64}", expected_digest), "invalid candidate manifest digest")
    manifest_path = directory / "candidate.json"
    require(manifest_path.is_file() and not manifest_path.is_symlink() and manifest_path.stat().st_size <= 1024 * 1024, "invalid candidate manifest")
    require(digest(manifest_path) == expected_digest, "candidate manifest substitution")
    data = load(manifest_path)
    require(set(data) == {"schema", "repository", "workflow", "run_id", "run_attempt", "source_commit", "source_ref", "version", "created_at", "expires_at", "files"}, "unknown candidate schema fields")
    require(type(data["schema"]) is int and data["schema"] == 1, "unsupported candidate schema")
    require(data["repository"] == REPOSITORY and data["workflow"] == WORKFLOW and data["source_ref"] == "refs/heads/main", "foreign candidate authority")
    require(data["source_commit"] == commit and data["version"] == release_version, "candidate source/version differs")
    require(all(type(data[k]) is int and data[k] > 0 for k in ["run_id", "run_attempt"]), "invalid candidate run identity")
    created, expires = timestamp(data["created_at"]), timestamp(data["expires_at"])
    require(created <= now() + timedelta(minutes=5) and now() < expires <= created + MAX_AGE, "expired or invalid candidate lifetime")
    rows = data["files"]
    require(isinstance(rows, list), "invalid candidate file inventory")
    found = {}
    for row in rows:
        require(isinstance(row, dict) and set(row) == {"path", "sha256", "bytes"}, "invalid candidate file record")
        name = row["path"]
        require(isinstance(name, str) and name in expected_paths(release_version) and name not in found, "unexpected/duplicate candidate file")
        path = directory / name
        require(path.is_file() and not path.is_symlink() and all(not parent.is_symlink() for parent in path.parents), "invalid candidate path")
        require(type(row["bytes"]) is int and 0 < row["bytes"] <= MAX_BYTES and path.stat().st_size == row["bytes"] and digest(path) == row["sha256"], "candidate file substitution")
        found[name] = row
    require(set(found) == expected_paths(release_version), "incomplete release matrix")
    actual = {p.relative_to(directory).as_posix() for p in directory.rglob('*') if p.is_file() or p.is_symlink()}
    require(actual == set(found) | {"candidate.json"}, "unlisted candidate file")
    validate_source(directory / f"dist/context_coherence-{release_version}.tar.gz", directory / "evidence/source.build.json", hashes, release_version)
    # Existing wheel audit expects a sibling sidecar; use isolated validation copies, never change distributions.
    import tempfile
    with tempfile.TemporaryDirectory(prefix="co2-candidate-check-") as scratch:
        for name in sorted(wheel_names(release_version)):
            p = Path(scratch) / name
            shutil.copyfile(directory / "dist" / name, p)
            shutil.copyfile(directory / "evidence" / p.with_suffix('.build.json').name, p.with_suffix('.build.json'))
            if "manylinux" in name:
                shutil.copyfile(directory / "evidence" / p.with_suffix('.auditwheel.txt').name, p.with_suffix('.auditwheel.txt'))
            validate_wheel(p, hashes, release_version)
    return data


def validate_environments() -> dict:
    environments = {}
    for name in ("release-candidate-review", "testpypi", "pypi"):
        env = github("environments/" + name)
        environments[name] = env
        require(env.get("deployment_branch_policy") == {"protected_branches": False, "custom_branch_policies": True}, "restrict release environments to explicit main branch")
        rules = github("environments/" + name + "/deployment-branch-policies").get("branch_policies", [])
        require(len(rules) == 1 and rules[0].get("name") == "main" and rules[0].get("type") == "branch", "unexpected deployment branch restriction")
    return environments


def validate_dispatch(run_id: int, commit: str, workflow: str) -> dict:
    """Verify administrator-owned manual intent, including the identity of rerun actors."""
    require(type(run_id) is int and run_id > 0, "invalid dispatch run id")
    run = github(f"actions/runs/{run_id}")
    require(run.get("id") == run_id, "dispatch run identity differs")
    require(run.get("repository", {}).get("full_name") == REPOSITORY and run.get("head_repository", {}).get("full_name") == REPOSITORY, "foreign dispatch repository")
    require(run.get("path") == workflow and run.get("event") == "workflow_dispatch" and run.get("head_branch") == "main", "administrator manual dispatch on main required")
    require(run.get("head_sha") == commit, "dispatch source commit differs")
    for field in ("actor", "triggering_actor"):
        actor = run.get(field, {})
        login = actor.get("login", "")
        require(actor.get("type") == "User" and re.fullmatch(r"[A-Za-z0-9-]{1,39}", login), "human administrator dispatch identity required")
        permissions = github(f"collaborators/{login}/permission")
        require(permissions.get("permission") == "admin" and permissions.get("user", {}).get("login", "").lower() == login.lower(), "release dispatcher must remain a repository administrator")
    return run


def validate_run(run_id: int, commit: str, attempt: int | None = None) -> tuple[dict, dict]:
    require(type(run_id) is int and run_id > 0, "invalid run id")
    run = validate_dispatch(run_id, commit, WORKFLOW)
    require(run.get("repository", {}).get("full_name") == REPOSITORY and run.get("head_repository", {}).get("full_name") == REPOSITORY, "foreign candidate repository")
    require(run.get("path") == WORKFLOW and run.get("event") == "workflow_dispatch" and run.get("head_branch") == "main", "untrusted candidate workflow/ref/event")
    require(run.get("head_sha") == commit and run.get("status") == "completed" and run.get("conclusion") == "success", "candidate run not successfully completed for source commit")
    require(type(run.get("run_attempt")) is int and (attempt is None or run["run_attempt"] == attempt), "candidate attempt changed")
    require(now() - MAX_AGE <= timestamp(run["created_at"]) <= now() + timedelta(minutes=5), "candidate run expired")
    jobs = github(f"actions/runs/{run_id}/attempts/{run['run_attempt']}/jobs?per_page=100")
    require(jobs.get("total_count") == len(JOBS) and len(jobs.get("jobs", [])) == len(JOBS), "incomplete candidate job matrix")
    require({j["name"] for j in jobs["jobs"]} == JOBS and all(j.get("status") == "completed" and j.get("conclusion") == "success" for j in jobs["jobs"]), "candidate job failed/skipped/missing")
    artifacts = github(f"actions/runs/{run_id}/artifacts?per_page=100")
    require(artifacts.get("total_count", 101) <= 100, "ambiguous candidate artifact inventory")
    selected = [a for a in artifacts.get("artifacts", []) if a.get("name") == f"release-candidate-{run_id}-{run['run_attempt']}"]
    require(len(selected) == 1, "sealed candidate artifact missing or ambiguous")
    artifact = selected[0]
    require(artifact.get("expired") is False and timestamp(artifact["expires_at"]) > now() and re.fullmatch(r"sha256:[a-f0-9]{64}", artifact.get("digest", "")), "candidate artifact expired or lacks transport digest")
    # A filtered push run is an additional status gate, never a substitute for full candidate jobs.
    pushes = github(f"actions/workflows/ci.yml/runs?head_sha={commit}&event=push&per_page=100").get("workflow_runs", [])
    pushes = [run for run in pushes if run.get("head_sha") == commit and run.get("head_branch") == "main"]
    require(bool(pushes), "required source CI missing: ci.yml")
    latest = max(pushes, key=lambda run: run["id"])
    require(latest.get("status") == "completed" and latest.get("conclusion") == "success", "required source CI not successful: ci.yml")
    validate_environments()
    return run, artifact


def assemble(inputs: Path, destination: Path, commit: str, release_version: str, run_id: int, attempt: int, hashes: dict[str, str]) -> str:
    require(not destination.exists(), "candidate destination must be new")
    destination.mkdir(parents=True)
    sources = list(inputs.rglob(f"context_coherence-{release_version}.tar.gz"))
    require(len(sources) == 1, "one canonical source archive required")
    wheels = list(inputs.rglob("*.whl"))
    require({p.name for p in wheels} == wheel_names(release_version) and len(wheels) == 12, "complete base wheel matrix required")
    files = [(sources[0], f"dist/{sources[0].name}"), (sources[0].parent / "source.build.json", "evidence/source.build.json")]
    for p in wheels:
        files += [(p, "dist/" + p.name), (p.with_suffix('.build.json'), "evidence/" + p.with_suffix('.build.json').name)]
        if "manylinux" in p.name:
            files.append((p.with_suffix('.auditwheel.txt'), "evidence/" + p.with_suffix('.auditwheel.txt').name))
    rows = []
    for source, name in files:
        require(source.is_file() and not source.is_symlink(), "candidate input missing/linked")
        path = destination / name
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, path)
        rows.append({"path": name, "sha256": digest(path), "bytes": path.stat().st_size})
    created = now()
    value = {"schema": 1, "repository": REPOSITORY, "workflow": WORKFLOW, "run_id": run_id, "run_attempt": attempt, "source_commit": commit, "source_ref": "refs/heads/main", "version": release_version, "created_at": created.isoformat(), "expires_at": (created + MAX_AGE).isoformat(), "files": sorted(rows, key=lambda x: x['path'])}
    path = destination / "candidate.json"
    path.write_text(json.dumps(value, indent=2) + "\n")
    validate_bundle(destination, digest(path), commit, release_version, hashes)
    return digest(path)


def index_state(bundle: Path, index: str, release_version: str, *, present: bool = False) -> str:
    host = {"pypi": "pypi.org", "testpypi": "test.pypi.org"}[index]
    data = request_json(f"https://{host}/pypi/{PROJECT}/{release_version}/json", missing=True)
    if data is None:
        require(not present, "index release not yet visible")
        return "absent"
    require(index == "testpypi" or present, "production version already exists; no duplicate or partial retry")
    require(data.get("info", {}).get("name") == PROJECT and data["info"].get("version") == release_version, "index metadata differs")
    expected = {p.name: digest(p) for p in (bundle / "dist").iterdir()}
    urls = data.get("urls", [])
    require(len(urls) == len(expected) and {f["filename"] for f in urls} == set(expected), "partial/unexpected existing index release")
    require(all(not f.get("yanked") and f.get("digests", {}).get("sha256") == expected[f["filename"]] for f in urls), "index bytes differ or are yanked")
    return "present"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("command", choices=["check-dispatch", "inspect-run", "extract-source", "assemble", "verify", "index"])
    parser.add_argument("--run-id", type=int)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--digest")
    parser.add_argument("--inputs", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--bundle", type=Path)
    parser.add_argument("--index", choices=["testpypi", "pypi"])
    parser.add_argument("--present", action="store_true")
    parser.add_argument("--online", action="store_true")
    args = parser.parse_args()
    require(os.environ.get("GITHUB_REPOSITORY") == REPOSITORY and os.environ.get("GITHUB_REF") == "refs/heads/main" and os.environ.get("GITHUB_SHA") == args.commit, "release must run on matching main commit in owner repository")
    require(args.version == version(), "requested version differs from source")
    hashes = inventory(args.commit)
    if args.command == "check-dispatch":
        validate_dispatch(int(os.environ["GITHUB_RUN_ID"]), args.commit, WORKFLOW)
        validate_environments()
        output("admin-dispatch", "verified")
    elif args.command == "inspect-run":
        validate_dispatch(int(os.environ["GITHUB_RUN_ID"]), args.commit, PUBLISH_WORKFLOW)
        _, artifact = validate_run(args.run_id, args.commit)
        output("artifact-id", artifact["id"])
    elif args.command == "extract-source":
        require(args.inputs is not None and args.out is not None and not args.out.exists(), "new source extraction directory required")
        source = args.inputs / f"context_coherence-{args.version}.tar.gz"
        validate_source(source, args.inputs / "source.build.json", hashes, args.version)
        with tarfile.open(source) as archive:
            archive.extractall(args.out, filter="data")
        output("source", args.out.resolve() / f"context_coherence-{args.version}")
    elif args.command == "assemble":
        require(args.inputs is not None and args.out is not None, "candidate inputs/output required")
        value = assemble(args.inputs, args.out, args.commit, args.version, int(os.environ["GITHUB_RUN_ID"]), int(os.environ["GITHUB_RUN_ATTEMPT"]), hashes)
        output("manifest-sha256", value)
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
                summary.write(f"Candidate run {os.environ['GITHUB_RUN_ID']} / attempt {os.environ['GITHUB_RUN_ATTEMPT']}\n\nSource `{args.commit}`, version `{args.version}`; candidate.json SHA256 `{value}`.\n")
    else:
        require(args.bundle is not None and args.digest is not None, "candidate bundle/digest required")
        data = validate_bundle(args.bundle, args.digest, args.commit, args.version, hashes)
        require(data["run_id"] == args.run_id, "candidate run substitution")
        if args.online:
            validate_run(args.run_id, args.commit, data["run_attempt"])
            validate_dispatch(int(os.environ["GITHUB_RUN_ID"]), args.commit, PUBLISH_WORKFLOW)
        if args.command == "index":
            require(args.index is not None, "index required")
            output("state", index_state(args.bundle, args.index, args.version, present=args.present))
        else:
            output("verified", "true")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError) as error:
        raise SystemExit("release validation rejected: " + str(error)) from None
