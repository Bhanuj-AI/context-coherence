"""Validate the reviewed source allowlist, stage it and audit built distributions.

No publication, credential reads or repository-index mutations are performed.
"""
from __future__ import annotations
import argparse
import base64
import csv
from email.parser import Parser
import hashlib
import io
import json
import subprocess
from pathlib import Path, PurePosixPath
import re
import shutil
import tarfile
import zipfile

VARIANTS = {
    "base": (), "persistence": ("persistence",),
    "expression": ("expression-provider",), "wasmtime": ("wasmtime-provider",),
    "reference": ("reference-providers",),
    "persistence-expression": ("persistence", "expression-provider"),
    "persistence-wasmtime": ("persistence", "wasmtime-provider"),
    "persistence-reference": ("persistence", "reference-providers"),
}

PRIVATE_PARTS = {"adr", "research", "results", "infra", "feasibility", "spikes", "release-private",
                 "target", ".venv", "__pycache__", ".git", ".pytest_cache", ".mypy_cache"}
CANARY = b"CO2_RELEASE_" + b"EXCLUSION_CANARY_DO_NOT_PACKAGE"
DOC_RE = re.compile(rb"(?:phase[ -]?[0-9]|/Users/|docs/(?:adr|research|results)/|(?:docs/)?infra/|examples/results/)", re.I)


def check_path(name: str) -> None:
    parts = PurePosixPath(name).parts
    if not parts or "\\" in name or re.match(r"^[A-Za-z]:", name) or name.startswith("/") or ".." in parts or any(p in PRIVATE_PARTS for p in parts):
        raise ValueError(f"forbidden distribution path: {name}")
    if any(p.startswith(".env") or "design-handover" in p for p in parts):
        raise ValueError(f"private distribution path: {name}")
    if name.lower().endswith((".pdf", ".zip", ".jsonl", ".pem", ".key", ".p12")) or parts[-1] in {"TIMELINE.md", "feasibility.yml", "console.sh"}:
        raise ValueError(f"private distribution file: {name}")


def check_bytes(name: str, data: bytes) -> None:
    if name.endswith((".so", ".pyd")) and (b"/Users/" in data or b"/home/runner/" in data or b"/private/tmp/co2-" in data or b"/source/" in data or b"/data/cargo/" in data or b"/data/target" in data or b"/root/.cargo/" in data):
        raise ValueError(f"local build paths in native artifact; use tools/build_release.py: {name}")
    if CANARY in data:
        raise ValueError(f"private canary reached artifact: {name}")
    if (name.endswith(".md") or name.endswith(".py") and "/examples/" in "/" + name) and DOC_RE.search(data):
        raise ValueError(f"internal evidence reference in public documentation: {name}")
    # Detect credential assignments, without printing their contents.
    if re.search(rb"(?:sk-(?:proj-|ant-)?[A-Za-z0-9_-]{24,}|(?:OPENAI|ANTHROPIC|GOOGLE)_API_KEY\s*=\s*[\"']?[A-Za-z0-9_-]{24,})", data):
        raise ValueError(f"credential-shaped content: {name}")


def manifest(root: Path) -> list[str]:
    entries = [s.strip() for s in (root / "release-manifest.txt").read_text().splitlines()
               if s.strip() and not s.startswith("#")]
    if len(entries) != len(set(entries)) or entries != sorted(entries):
        raise ValueError("manifest must contain unique, sorted paths")
    for name in entries:
        check_path(name)
        path = root / name
        if not path.is_file() or path.is_symlink() or any(p.is_symlink() for p in path.parents if p != root.parent):
            raise ValueError(f"manifest input must be a regular non-symlink file: {name}")
        check_bytes(name, path.read_bytes())
    required = {"Cargo.toml", "Cargo.lock", "pyproject.toml", "README.md", "LICENSE", "NOTICE",
                "src/lib.rs", "python/co2/py.typed", "tools/check_release.py", "release-manifest.txt"}
    if not required <= set(entries):
        raise ValueError("manifest missing required release inputs")
    # Every active source/test/workflow must be reviewed when added, rather than silently omitted.
    for directory in ["src", "bindings", "crates", "providers", "python", "tests", "python_tests",
                      "agent_frameworks_tests", "provider_tests", "wasmtime_tests", "llm_tests", ".github/workflows", "tools"]:
        for path in (root / directory).rglob("*"):
            if not path.is_file() or path.suffix not in {".rs", ".toml", ".lock", ".py", ".pyi", ".yml"}:
                continue
            name = path.relative_to(root).as_posix()
            try:
                check_path(name)
            except ValueError:
                continue
            if name not in entries:
                raise ValueError(f"unreviewed source file absent from manifest: {name}")
    if (root / ".git").exists():
        tracked = subprocess.check_output(["git", "ls-files", "-z"], cwd=root).decode().split("\0")
        for name in filter(None, tracked):
            check_path(name)
            if name not in entries:
                raise ValueError(f"tracked file is outside reviewed public inventory: {name}")
    return entries


def wheel_contract(path: Path, records: list[tuple[str, bytes]]) -> None:
    data = dict(records)
    if len(data) != len(records):
        raise ValueError("duplicate wheel members")
    metadata = [name for name in data if name.endswith(".dist-info/METADATA")]
    if len(metadata) != 1:
        raise ValueError("wheel must have one distribution metadata directory")
    directory = metadata[0].removesuffix("METADATA")
    message = Parser().parsestr(data[metadata[0]].decode())
    if message["Name"] != "context-coherence":
        raise ValueError("unexpected distribution owns the co2 module")
    version = message["Version"]
    if not path.name.startswith("context_coherence-") or directory != f"context_coherence-{version}.dist-info/":
        raise ValueError("unexpected distribution archive identity")
    if path.name.split("-")[1] != version:
        raise ValueError("wheel filename and metadata versions disagree")
    wheel = Parser().parsestr(data[directory + "WHEEL"].decode())
    if wheel["Root-Is-Purelib"] != "false" or wheel["Wheel-Version"] != "1.0":
        raise ValueError("unsupported native wheel contract")
    expected = set(data)
    seen = set()
    for name, digest, size in csv.reader(io.StringIO(data[directory + "RECORD"].decode())):
        if name not in expected or name in seen:
            raise ValueError("wheel RECORD contains missing or duplicate members")
        seen.add(name)
        if name == directory + "RECORD":
            if digest or size: raise ValueError("invalid self-record")
        else:
            actual = "sha256=" + base64.urlsafe_b64encode(hashlib.sha256(data[name]).digest()).decode().rstrip("=")
            if digest != actual or size != str(len(data[name])):
                raise ValueError(f"wheel RECORD mismatch: {name}")
    if seen != expected:
        raise ValueError("wheel RECORD is incomplete")
    sidecar = path.with_suffix(".build.json")
    if not sidecar.is_file():
        raise ValueError("reviewed wheel requires its build provenance sidecar")
    provenance = json.loads(sidecar.read_text())
    if provenance.get("schema") != 1 or provenance.get("artifact_sha256") != hashlib.sha256(path.read_bytes()).hexdigest():
        raise ValueError("invalid build provenance binding")
    if provenance.get("distribution") != "context-coherence":
        raise ValueError("unexpected distribution provenance")
    variant = provenance.get("variant")
    if variant not in VARIANTS or provenance.get("features") != list(VARIANTS[variant]):
        raise ValueError("unknown native feature variant")
    if provenance.get("version") != version or provenance.get("artifact") != path.name:
        raise ValueError("build version/identity substitution")
    if variant == "base":
        if "+" in version: raise ValueError("base wheels use the public project version")
    elif not version.endswith("+native." + variant.replace("-", ".")):
        raise ValueError("feature wheel lacks a distinct local version")


def audit(path: Path, entries: list[str]) -> int:
    if path.suffix == ".whl":
        with zipfile.ZipFile(path) as archive:
            records = [(n, archive.read(n)) for n in archive.namelist() if not n.endswith("/")]
    else:
        with tarfile.open(path, "r:*") as archive:
            records = []
            for item in archive.getmembers():
                if not item.isfile() and not item.isdir():
                    raise ValueError(f"archive link forbidden: {item.name}")
                if item.isfile():
                    stream = archive.extractfile(item)
                    assert stream is not None
                    records.append((item.name, stream.read()))
    for name, data in records:
        check_path(name)
        check_bytes(name, data)
        if path.suffix != ".whl":
            relative = "/".join(name.split("/")[1:])
            if relative not in entries and relative != "PKG-INFO":
                raise ValueError(f"unreviewed source distribution member: {name}")
        else:
            metadata = name.split(".dist-info/", 1)
            allowed_metadata = len(metadata) == 2 and (metadata[1] in {"METADATA", "WHEEL", "RECORD"} or metadata[1].startswith("licenses/") and metadata[1][len("licenses/"):] in entries)
            allowed_source = "python/" + name in entries
            allowed_native = bool(re.fullmatch(r"co2/_native\.[A-Za-z0-9_-]+\.(?:so|pyd)", name))
            if not (allowed_metadata or allowed_source or allowed_native):
                raise ValueError(f"unreviewed wheel member: {name}")
    if path.suffix == ".whl":
        wheel_contract(path, records)
    print(f"audited {path.name}: {len(records)} regular files")
    return len(records)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--stage", type=Path)
    parser.add_argument("--artifact", action="append", type=Path, default=[])
    args = parser.parse_args()
    root = args.root.resolve()
    entries = manifest(root)
    if args.stage:
        stage = args.stage.resolve()
        if stage == root or root in stage.parents or stage.exists():
            raise ValueError("stage must be a new directory outside the source repository")
        stage.mkdir(parents=True)
        for name in entries:
            target = stage / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(root / name, target)
    for artifact in args.artifact:
        audit(artifact, entries)
    print(f"reviewed {len(entries)} allowlisted source files")


if __name__ == "__main__":
    main()
