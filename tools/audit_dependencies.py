"""Check every reviewed Cargo graph with pinned cargo-deny and RustSec data.

Security checks do not regenerate product SBOMs. Request --write-native-sbom
explicitly when that independent product inventory actually needs regeneration.
"""
from __future__ import annotations
import argparse
from collections import Counter
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tomllib

if __package__:
    from .check_release import VARIANTS
else:
    from check_release import VARIANTS

TOOL_VERSION = "cargo-deny 0.22.2"
CHECKS = ("advisories", "licenses", "sources", "bans")
MANIFESTS = ("Cargo.toml", "bindings/python/Cargo.toml",
             "crates/provider-host/Cargo.toml", "crates/provider-spi/Cargo.toml",
             "providers/bounded-expression/Cargo.toml", "providers/wasmtime/Cargo.toml")


def configurations() -> list[tuple[str, str, tuple[str, ...]]]:
    jobs = [("core-default", MANIFESTS[0], ()),
            ("core-admission", MANIFESTS[0], ("--features", "provider-admission")),
            ("core-persistence", MANIFESTS[0], ("--features", "persistence-sqlite"))]
    for variant, features in VARIANTS.items():
        jobs.append(("python-" + variant, MANIFESTS[1],
                     ("--features", ",".join(("extension-module", *features)))))
    for name in MANIFESTS:
        label = str(Path(name).parent).replace("/", "-").replace(".", "core")
        if name not in MANIFESTS[:2]:
            jobs.append((label + "-default", name, ()))
        jobs.append((label + "-all", name, ("--all-features",)))
    return jobs


def verify_inventory(root: Path) -> None:
    reviewed = {n.strip() for n in (root / "release-manifest.txt").read_text().splitlines()
                if n.strip().endswith("Cargo.lock")}
    expected = {str(Path(n).with_name("Cargo.lock")) for n in MANIFESTS}
    if reviewed != expected:
        raise ValueError("reviewed Cargo lock inventory needs explicit audit coverage")


def effective_policy(root: Path, out: Path, database_root: Path) -> Path:
    text = (root / "deny.toml").read_text()
    if text.count("[advisories]\n") != 1:
        raise ValueError("explicit advisory policy is required")
    text = text.replace("[advisories]\n", "[advisories]\ndb-path = " + json.dumps(str(database_root.resolve())) + "\n", 1)
    path = out / "effective-deny.toml"
    path.write_text(text)
    return path


def lock_coverage(lock: Path, metadata: dict) -> dict:
    expected = {(p["name"], p["version"], p.get("source"))
                for p in tomllib.loads(lock.read_text())["package"]}
    actual = {(p["name"], p["version"], p.get("source")) for p in metadata["packages"]}
    missing = sorted(expected - actual, key=str)
    if missing:
        raise ValueError("unchecked locked packages: " + repr(missing))
    return {"locked_packages": len(expected), "graph_packages": len(actual), "uncovered_packages": []}


def full_lock_view(metadata: dict) -> dict:
    """Audit every captured locked package, including inactive optional nodes.

    Only audit roots change. Package identities, sources, versions, features and
    dependency edges remain the original locked Cargo metadata. This is an audit
    inventory projection, never a claim about which packages a binary links.
    """
    result = json.loads(json.dumps(metadata))
    ids = [package["id"] for package in result["packages"]]
    if set(ids) != {node["id"] for node in result["resolve"]["nodes"]}:
        raise ValueError("locked metadata has packages without resolved nodes")
    result["workspace_members"] = ids
    result["workspace_default_members"] = ids
    result["resolve"]["root"] = None
    return result


def metadata_for(manifest: Path, flags: tuple[str, ...], out: Path, offline: bool) -> dict:
    command = ["cargo", "metadata", "--locked", "--format-version", "1", "--manifest-path", str(manifest), *flags]
    if offline:
        command.append("--offline")
    with out.open("w") as stdout, out.with_suffix(".log").open("w") as stderr:
        subprocess.run(command, stdout=stdout, stderr=stderr, check=True)
    return json.loads(out.read_text())


def check_graph(metadata: Path, policy: Path, out: Path, checks: tuple[str, ...] = CHECKS) -> dict:
    # No target filter: Cargo metadata includes target/build/dev dependencies.
    manifest = Path(json.loads(metadata.read_text())["workspace_root"]) / "Cargo.toml"
    command = ["cargo-deny", "--log-level", "info", "--locked", "--offline", "--workspace", "--manifest-path", str(manifest), "--metadata-path", str(metadata),
               "--config", str(policy), "--format", "json", "check", *checks]
    with out.open("w") as log:
        run = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT)

    report = out.read_text()

    if run.returncode != 0:
        print(
            f"\nDependency audit failed: {out.stem} "
            f"(exit code {run.returncode})",
            flush=True,
        )
        print(report, flush=True)

    diagnostics = [
        json.loads(s)
        for s in report.splitlines()
        if s.startswith("{")
    ]
    summary = [d["fields"] for d in diagnostics if d.get("type") == "summary"]
    if run.returncode == 0 and (len(summary) != 1 or set(summary[0]) != set(checks)):
        raise ValueError("successful exit without complete check summaries")
    gathered = [int(m[1]) for d in diagnostics
                if (m := re.search(r"^gathered (\d+) crates", d.get("fields", {}).get("message", "")))]
    if run.returncode == 0 and len(gathered) != 1:
        raise ValueError("successful exit without scanner graph coverage")
    codes = Counter(d["fields"].get("code", "") for d in diagnostics if d.get("type") == "diagnostic")
    return {"command": command, "returncode": run.returncode, "checks": list(checks),
            "statistics": summary[0] if len(summary) == 1 else None, "scanner_graph_packages": gathered[0] if len(gathered) == 1 else None, "diagnostic_codes": dict(codes), "report": out.name}


def database_revisions(root: Path) -> list[dict]:
    rows = []
    for path in root.iterdir():
        if not path.is_dir():
            continue
        result = subprocess.run(["git", "-C", str(path), "log", "-1", "--format=%H%n%cI"], text=True, capture_output=True)
        if result.returncode == 0:
            revision, timestamp = result.stdout.strip().splitlines()
            url = subprocess.check_output(["git", "-C", str(path), "remote", "get-url", "origin"], text=True).strip()
            rows.append({"url": url, "revision": revision, "committed_at": timestamp})
    if len(rows) != 1 or rows[0]["url"].lower().rstrip("/").removesuffix(".git") != "https://github.com/rustsec/advisory-db":
        raise ValueError("expected the configured official RustSec database")
    return rows


def write_native_sbom(root: Path, out: Path) -> None:
    metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--format-version", "1", "--all-features", "--manifest-path", str(root / "bindings/python/Cargo.toml")], text=True))
    lock = tomllib.loads((root / "bindings/python/Cargo.lock").read_text())
    checksums = {(p["name"], p["version"]): p.get("checksum") for p in lock["package"]}
    ids = {p["id"]: f"pkg:cargo/{p['name']}@{p['version']}" for p in metadata["packages"]}
    components = []
    for package in metadata["packages"]:
        licence = package.get("license")
        if not licence:
            raise ValueError("missing native licence metadata: " + package["name"])
        component = {"type": "library", "bom-ref": ids[package["id"]], "name": package["name"], "version": package["version"], "purl": ids[package["id"]], "licenses": [{"expression": licence.replace("/", " OR ")}], "properties": [{"name": "co2:dependency-origin", "value": "registry" if package.get("source") else "reviewed-source"}]}
        checksum = checksums.get((package["name"], package["version"]))
        if checksum:
            component["hashes"] = [{"alg": "SHA-256", "content": checksum}]
        components.append(component)
    sqlite = next(p for p in metadata["packages"] if p["name"] == "libsqlite3-sys")
    amalgamation = Path(sqlite["manifest_path"]).parent / "sqlite3/sqlite3.c"
    content = amalgamation.read_bytes()
    version = re.search(rb'#define SQLITE_VERSION\s+"([0-9.]+)"', content)
    if version is None:
        raise ValueError("cannot identify bundled SQLite")
    sqlite_version = version[1].decode()
    sqlite_ref = "pkg:generic/sqlite@" + sqlite_version
    components.append({"type": "library", "bom-ref": sqlite_ref, "name": "SQLite", "version": sqlite_version, "purl": sqlite_ref, "licenses": [{"license": {"name": "Public Domain"}}], "hashes": [{"alg": "SHA-256", "content": hashlib.sha256(content).hexdigest()}]})
    runtime = subprocess.check_output(["rustc", "--version"], text=True).strip()
    rust_version = runtime.split()[1]
    runtime_ref = "pkg:generic/rust-std@" + rust_version
    components.append({"type": "library", "bom-ref": runtime_ref, "name": "Rust standard library", "version": rust_version, "purl": runtime_ref, "licenses": [{"expression": "MIT OR Apache-2.0"}]})
    dependencies = [{"ref": ids[n["id"]], "dependsOn": sorted({ids[e["pkg"]] for e in n["deps"]})} for n in metadata["resolve"]["nodes"]]
    for item in dependencies:
        if item["ref"] == ids[sqlite["id"]]: item["dependsOn"].append(sqlite_ref)
    sdk_version = tomllib.loads((root / "pyproject.toml").read_text())["project"]["version"]
    root_ref = "pkg:pypi/context-coherence@" + sdk_version
    native_root = next(p for p in metadata["packages"] if p["name"] == "co2-python")
    dependencies += [{"ref": root_ref, "dependsOn": [ids[native_root["id"]], runtime_ref]}, {"ref": sqlite_ref, "dependsOn": []}, {"ref": runtime_ref, "dependsOn": []}]
    bom = {"$schema": "https://cyclonedx.org/schema/bom-1.6.schema.json", "bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1, "metadata": {"component": {"type": "library", "bom-ref": root_ref, "name": "context-coherence", "version": sdk_version}, "properties": [{"name": "co2:inventory-scope", "value": "All native features, build-time and target-specific source dependencies; not all are linked in every wheel."}]}, "components": sorted(components, key=lambda c: c["bom-ref"]), "dependencies": dependencies}
    (out / "native.cdx.json").write_text(json.dumps(bom, indent=2) + "\n")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--out", type=Path, required=True, help="new report directory; existing evidence is never overwritten")
    parser.add_argument("--advisory-db", type=Path, help="cargo-deny database cache ROOT (not an individual Git checkout)")
    parser.add_argument("--offline", action="store_true", help="use existing advisory/index cache with configured freshness checks")
    parser.add_argument("--tool-manifest", type=Path, help="also check the installed cargo-deny source manifest/lock for advisories")
    parser.add_argument("--write-native-sbom", action="store_true", help="explicitly regenerate the independent product SBOM")
    args = parser.parse_args()
    version = subprocess.check_output(["cargo-deny", "--version"], text=True).strip()
    if version != TOOL_VERSION:
        parser.error("expected pinned " + TOOL_VERSION + "; got " + version)
    root = Path(__file__).resolve().parents[1]
    verify_inventory(root)
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    database_root = (args.advisory_db or Path(os.environ.get("CARGO_HOME", str(Path.home() / ".cargo"))) / "advisory-dbs").resolve()
    policy = effective_policy(root, out, database_root)
    if not args.offline:
        with (out / "fetch.log").open("w") as log:
            subprocess.run(["cargo-deny", "--locked", "--manifest-path", str(root / MANIFESTS[1]), "--all-features",
                            "--config", str(policy), "fetch", "db", "index"], cwd=root, stdout=log, stderr=subprocess.STDOUT, check=True)
    graphs = out / "graphs"
    graphs.mkdir()
    lock_hashes = {str(Path(n).with_name("Cargo.lock")): hashlib.sha256((root / Path(n).with_name("Cargo.lock")).read_bytes()).hexdigest() for n in MANIFESTS}
    jobs = []
    for label, manifest, flags in configurations():
        graph = graphs / (label + ".json")
        data = metadata_for(root / manifest, flags, graph, args.offline)
        captured = graph
        if flags == ("--all-features",):
            graph = graphs / (label + ".full-lock.json")
            graph.write_text(json.dumps(full_lock_view(data)))
        result = check_graph(graph, policy, out / (label + ".jsonl"))
        result.update(audit_mode="full-lock-inventory" if graph != captured else "native-configuration",
                      captured_metadata=captured.relative_to(out).as_posix())
        result.update(configuration=label, manifest=manifest, features=list(flags), metadata=graph.relative_to(out).as_posix())
        if flags == ("--all-features",):
            result["lock_coverage"] = lock_coverage((root / manifest).with_name("Cargo.lock"), data)
            if result["returncode"] == 0 and result["scanner_graph_packages"] != result["lock_coverage"]["locked_packages"]:
                raise ValueError("scanner filtered locked packages: " + manifest)
        jobs.append(result)
    tool = None
    if args.tool_manifest:
        manifest = args.tool_manifest.resolve()
        package = tomllib.loads(manifest.read_text())["package"]
        if (package["name"], package["version"]) != ("cargo-deny", "0.22.2"):
            raise ValueError("tool source does not match the pinned scanner")
        graph = graphs / "cargo-deny-tool.json"
        data = metadata_for(manifest, ("--all-features",), graph, args.offline)
        graph = graphs / "cargo-deny-tool.full-lock.json"
        graph.write_text(json.dumps(full_lock_view(data)))
        tool = check_graph(graph, policy, out / "cargo-deny-tool.jsonl", ("advisories",))
        tool.update(version=version, source_manifest_sha256=hashlib.sha256(manifest.read_bytes()).hexdigest(),
                    source_lock_sha256=hashlib.sha256(manifest.with_name("Cargo.lock").read_bytes()).hexdigest(),
                    lock_coverage=lock_coverage(manifest.with_name("Cargo.lock"), data), audit_mode="full-lock-inventory")
        if tool["returncode"] == 0 and tool["scanner_graph_packages"] != tool["lock_coverage"]["locked_packages"]:
            raise ValueError("scanner filtered tool lock packages")
    for name, before in lock_hashes.items():
        if hashlib.sha256((root / name).read_bytes()).hexdigest() != before:
            raise ValueError("locked dependency bytes changed: " + name)
    summary = {"schema": 2, "observed_at": datetime.now(timezone.utc).isoformat(), "tool": version,
               "tool_binary_sha256": hashlib.sha256(Path(shutil.which('cargo-deny')).read_bytes()).hexdigest(),
               "policy_sha256": hashlib.sha256((root / "deny.toml").read_bytes()).hexdigest(),
               "advisory_databases": database_revisions(database_root), "offline_requested": args.offline,
               "target_filter": None, "lock_sha256": lock_hashes, "configurations": jobs, "tool_self_check": tool,
               "native_sbom_regenerated": args.write_native_sbom,
               "passed": all(j["returncode"] == 0 for j in jobs) and (tool is None or tool["returncode"] == 0)}
    if args.write_native_sbom:
        write_native_sbom(root, out)
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    if not summary["passed"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
