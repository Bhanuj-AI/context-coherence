"""Build a reviewed release wheel with explicit native-feature identity.

Only the base variant is a public-index candidate. Feature variants are private
local builds of the same distribution, with distinct PEP 440 local versions.
"""
from __future__ import annotations
import argparse
from datetime import datetime, timezone
import hashlib
import importlib.metadata
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import tomllib

if __package__:
    from .check_release import VARIANTS, manifest
else:
    from check_release import VARIANTS, manifest




def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--variant", choices=VARIANTS, default="base")
    parser.add_argument("--interpreter", default=sys.executable)
    parser.add_argument("--out", type=Path, default=Path.cwd() / "wheels")
    parser.add_argument("--target-dir", type=Path)
    args, forwarded = parser.parse_known_args()
    if any(a == "--features" or a.startswith("--features=") or a.startswith("-F") or a.startswith("--target=") or a in {"-F", "--all-features", "--manifest-path", "--no-default-features", "--target"} for a in forwarded):
        parser.error("select native features through --variant; raw feature/manifest overrides are not release inputs")
    if forwarded:
        parser.error("unreviewed build arguments: " + ", ".join(forwarded))
    interpreter_info = json.loads(subprocess.check_output([args.interpreter, "-c", "import sys,sysconfig,json,platform; print(json.dumps({'platform':sys.platform,'machine':platform.machine(),'libc':platform.libc_ver(),'version':sys.version.split()[0], 'major':sys.version_info.major,'minor':sys.version_info.minor,'implementation':sys.implementation.name,'gil_disabled':bool(sysconfig.get_config_var('Py_GIL_DISABLED'))}))"], text=True))
    if interpreter_info["implementation"] != "cpython" or interpreter_info["gil_disabled"] or interpreter_info["major"] != 3 or interpreter_info["minor"] not in (11, 12, 13, 14):
        parser.error("release builds require standard GIL-enabled CPython 3.11 through 3.14")
    if "persistence" in VARIANTS[args.variant] and interpreter_info["minor"] != 14:
        parser.error("persistence variants require the supported CPython 3.14 runtime")
    if "persistence" in VARIANTS[args.variant]:
        qualified_host = (interpreter_info["platform"] == "darwin" and interpreter_info["machine"] == "arm64") or (interpreter_info["platform"] == "linux" and interpreter_info["machine"] in ("aarch64", "x86_64") and interpreter_info["libc"][0] == "glibc")
        if not qualified_host:
            parser.error("persistence release builds require qualified macOS ARM64 or Linux ARM64 or x86_64/glibc; storage is checked at runtime")
    root = Path(__file__).resolve().parents[1]
    entries = manifest(root)
    hashes = {name: hashlib.sha256((root / name).read_bytes()).hexdigest() for name in entries}
    base = tomllib.loads((root / "pyproject.toml").read_text())["project"]["version"]
    if "+" in base:
        parser.error("reviewed source must use a public version; the builder assigns local variants")
    version = base if args.variant == "base" else base + "+native." + args.variant.replace("-", ".")
    output = args.out.resolve()
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="co2-build-") as directory:
        source = Path(directory).resolve() / "source"
        source.mkdir()
        for name in entries:
            target = source / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(root / name, target)
            if hashlib.sha256(target.read_bytes()).hexdigest() != hashes[name]:
                raise RuntimeError("source changed during reviewed copy: " + name)
        pyproject = source / "pyproject.toml"
        text = re.sub(r'(?m)^version = "[^"\n]+"$', 'version = "' + version + '"', pyproject.read_text(), count=1)
        pyproject.write_text(text)
        env = os.environ.copy()
        forbidden = [k for k in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CFLAGS", "CARGO_BUILD_TARGET", "PYO3_CONFIG_FILE", "PYO3_CROSS") if env.get(k)]
        if forbidden:
            parser.error("clear unreviewed compiler/cross-build overrides: " + ", ".join(forbidden))
        # No caller-supplied Maturin feature injection may change the selected variant.
        if env.get("MATURIN_PEP517_ARGS") or env.get("MATURIN_FEATURES"):
            parser.error("unset Maturin feature overrides for reviewed release builds")
        prefixes = [(str(Path.home().resolve()), "/build-home"),
                    (str(Path(tempfile.gettempdir()).resolve()), "/build-tmp"),
                    ("/private/tmp", "/build-tmp"), ("/tmp", "/build-tmp"),
                    (str(root), "/co2"), (str(source), "/co2")]
        for variable, replacement in [("CARGO_HOME", "/build-cargo"), ("RUSTUP_HOME", "/build-rustup")]:
            if env.get(variable): prefixes.append((str(Path(env[variable]).resolve()), replacement))
        if args.target_dir: prefixes.append((str(args.target_dir.resolve()), "/build-target"))
        encoded = env.get("CARGO_ENCODED_RUSTFLAGS")
        flags = encoded.split("\x1f") if encoded else shlex.split(env.get("RUSTFLAGS", ""))
        flags.extend(f"--remap-path-prefix={a}={b}" for a, b in prefixes)
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
        cflags = shlex.split(env.get("CFLAGS", ""))
        env["CFLAGS"] = shlex.join(cflags + [f"-ffile-prefix-map={a}={b}" for a, b in prefixes])
        command = [sys.executable, "-m", "maturin", "build", "--locked", "--release", "--out", str(output), "--interpreter", args.interpreter]
        if args.target_dir:
            command += ["--target-dir", str(args.target_dir.resolve())]
        features = VARIANTS[args.variant]
        if features:
            command += ["--features", ",".join(features)]
        subprocess.run(command + forwarded, cwd=source, env=env, check=True)
    wheels = list(output.glob("context_coherence-" + version + "-*.whl"))
    if len(wheels) != 1:
        raise RuntimeError("use a separate output directory for each interpreter/variant build")
    wheel = wheels[0]
    provenance = {
        "schema": 1, "distribution": "context-coherence", "version": version,
        "variant": args.variant, "features": list(VARIANTS[args.variant]),
        "source_sha256": hashlib.sha256(json.dumps(hashes, sort_keys=True).encode()).hexdigest(),
        "source_files": [{"path": name, "sha256": digest} for name, digest in hashes.items()], "artifact": wheel.name,
        "artifact_sha256": hashlib.sha256(wheel.read_bytes()).hexdigest(),
        "maturin": importlib.metadata.version("maturin"), "compiler_flags": "generated Rust/C path remappings; default native release profile; no custom ISA/cross flags",
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "python": interpreter_info["version"], "platform": interpreter_info["platform"], "architecture": interpreter_info["machine"], "libc": interpreter_info["libc"], "source_date_epoch": os.environ.get("SOURCE_DATE_EPOCH"),
        "built_at": datetime.now(timezone.utc).isoformat(),
        "public_index_candidate": args.variant == "base", "byte_reproducibility_claimed": False, "publication_authorized": False,
        "build_overrides": {"project.version": version},
    }
    wheel.with_suffix(".build.json").write_text(json.dumps(provenance, indent=2) + "\n")


if __name__ == "__main__":
    main()
