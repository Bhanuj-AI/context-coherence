"""Archive identity/integrity tests; native behavior is verified on real wheels."""
import base64
import csv
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
import zipfile
from tools.check_release import audit, check_path


def candidate(directory: Path, *, version: str = "0.2.0", variant: str = "base") -> Path:
    prefix = "context_coherence-" + version + ".dist-info/"
    contents = {
        prefix + "METADATA": ("Metadata-Version: 2.4\nName: context-coherence\nVersion: " + version + "\n").encode(),
        prefix + "WHEEL": b"Wheel-Version: 1.0\nRoot-Is-Purelib: false\nTag: cp314-cp314-manylinux_2_34_aarch64\n",
        "co2/_native.cpython-314-aarch64-linux-gnu.so": b"synthetic archive payload, not executed",
    }
    record = io.StringIO()
    writer = csv.writer(record)
    for name, data in contents.items():
        writer.writerow([name, "sha256=" + base64.urlsafe_b64encode(hashlib.sha256(data).digest()).decode().rstrip("="), len(data)])
    writer.writerow([prefix + "RECORD", "", ""])
    contents[prefix + "RECORD"] = record.getvalue().encode()
    path = directory / ("context_coherence-" + version + "-cp314-cp314-manylinux_2_34_aarch64.whl")
    with zipfile.ZipFile(path, "w") as archive:
        for name, data in contents.items(): archive.writestr(name, data)
    path.with_suffix(".build.json").write_text(json.dumps({"schema": 1, "distribution": "context-coherence", "artifact": path.name, "artifact_sha256": hashlib.sha256(path.read_bytes()).hexdigest(), "variant": variant, "version": version, "features": [] if variant == "base" else ["persistence"]}))
    return path


class DistributionContracts(unittest.TestCase):
    def test_release_versions_and_all_local_path_requirements_agree(self) -> None:
        root = Path(__file__).resolve().parents[1]
        version = tomllib.loads((root / "pyproject.toml").read_text())["project"]["version"]
        self.assertEqual(version, "0.2.0")
        from tools.audit_dependencies import MANIFESTS
        for name in MANIFESTS:
            data = tomllib.loads((root / name).read_text())
            self.assertEqual(data["package"]["version"], version, name)
            for section in ["dependencies", "dev-dependencies"]:
                for dep in data.get(section, {}).values():
                    if isinstance(dep, dict) and "path" in dep:
                        self.assertEqual(dep["version"], "=" + version, name)
        lock = tomllib.loads((root / "uv.lock").read_text())
        self.assertEqual(next(x["version"] for x in lock["package"] if x["name"] == "context-coherence"), version)

    def test_existing_release_jobs_execute_equivalence_parity_and_installation(self) -> None:
        root = Path(__file__).resolve().parents[1]
        for name in ["release-candidate.yml", "python-sdk.yml"]:
            text = (root / ".github/workflows" / name).read_text()
            self.assertIn("CO2_EQ_PARITY_BIN", text)
            self.assertIn("--features dependency-equivalence --example python_sdk_parity", text)
        text = (root / ".github/workflows/release-candidate.yml").read_text()
        self.assertIn("--features experimental-durable-equivalence --lib equivalence", text)
        self.assertIn("tools/verify_installation.py", text)
        self.assertIn("Audit every locked optional Python package", text)
        self.assertIn("--no-deps --disable-pip --require-hashes", text)

    def test_equivalence_keeps_base_sqlite_free_and_native_variants_distinct(self) -> None:
        root = Path(__file__).resolve().parents[1]
        binding = tomllib.loads((root / "bindings/python/Cargo.toml").read_text())
        base = binding["dependencies"]["co2-core"]["features"]
        self.assertIn("dependency-equivalence", base)
        self.assertNotIn("persistence-sqlite", base)
        self.assertNotIn("experimental-durable-equivalence", base)
        self.assertEqual(binding["features"]["default"], [])
        self.assertIn("co2-core/experimental-durable-equivalence", binding["features"]["persistence"])
        package = tomllib.loads((root / "pyproject.toml").read_text())
        self.assertEqual(package["project"]["dependencies"], [])
        self.assertEqual(package["tool"]["maturin"]["features"], ["extension-module"])

    def test_feature_wheel_cannot_use_indistinguishable_base_version(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = candidate(Path(directory), variant="persistence")
            with self.assertRaisesRegex(ValueError, "distinct local version"):
                audit(path, [])

    def test_valid_local_version_and_provenance_binding(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = candidate(Path(directory), version="0.2.0+native.persistence", variant="persistence")
            self.assertEqual(audit(path, []), 4)
            data = json.loads(path.with_suffix(".build.json").read_text());data["artifact_sha256"] = "0" * 64
            path.with_suffix(".build.json").write_text(json.dumps(data))
            with self.assertRaisesRegex(ValueError, "provenance binding"):
                audit(path, [])

    def test_other_distribution_filename_rejects(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = candidate(Path(directory))
            renamed = path.with_name(path.name.replace("context_coherence-", "another_distribution-", 1))
            path.rename(renamed)
            with self.assertRaisesRegex(ValueError, "distribution archive identity"):
                audit(renamed, [])

    def test_other_distribution_metadata_directory_rejects(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = candidate(Path(directory))
            with zipfile.ZipFile(path) as archive:
                contents = {n.replace("context_coherence-", "another_distribution-", 1): archive.read(n) for n in archive.namelist()}
            with zipfile.ZipFile(path, "w") as archive:
                for name, data in contents.items(): archive.writestr(name, data)
            with self.assertRaisesRegex(ValueError, "distribution archive identity"):
                audit(path, [])

    def test_other_distribution_provenance_rejects(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = candidate(Path(directory))
            sidecar = path.with_suffix(".build.json")
            data = json.loads(sidecar.read_text()); data["distribution"] = "another-distribution"
            sidecar.write_text(json.dumps(data))
            with self.assertRaisesRegex(ValueError, "distribution provenance"):
                audit(path, [])

    def test_record_detects_payload_substitution(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = candidate(Path(directory))
            with zipfile.ZipFile(path) as archive: contents = {n: archive.read(n) for n in archive.namelist()}
            contents["co2/_native.cpython-314-aarch64-linux-gnu.so"] = b"substituted"
            with zipfile.ZipFile(path, "w") as archive:
                for n, data in contents.items(): archive.writestr(n, data)
            with self.assertRaisesRegex(ValueError, "RECORD mismatch"):
                audit(path, [])

    def test_missing_sidecar_is_not_a_reviewed_candidate(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = candidate(Path(directory));path.with_suffix(".build.json").unlink()
            with self.assertRaisesRegex(ValueError, "provenance sidecar"):
                audit(path, [])

    def test_windows_paths_and_special_archive_members_reject(self) -> None:
        for path in ["C:/escape", "co2\\escape"]:
            with self.assertRaises(ValueError): check_path(path)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "special.tar.gz"
            with tarfile.open(path, "w:gz") as archive:
                entry = tarfile.TarInfo("sdk/device");entry.type = tarfile.CHRTYPE;archive.addfile(entry)
            with self.assertRaises(ValueError): audit(path, [])

    def test_builder_rejects_raw_feature_and_cross_target_overrides(self) -> None:
        tool = Path(__file__).with_name("build_release.py")
        for option in ["--features=persistence", "-Fpersistence", "--target=aarch64-unknown-linux-gnu"]:
            result = subprocess.run([sys.executable, str(tool), option], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            self.assertEqual(result.returncode, 2, result.stderr.decode())
