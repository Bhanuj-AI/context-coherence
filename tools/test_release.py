"""Adversarial distribution checks using only disposable synthetic archives."""
from pathlib import Path
import tarfile
import tempfile
import tomllib
import io
import unittest
import zipfile

from tools.check_release import CANARY, audit, check_path, check_bytes


class ReleaseChecks(unittest.TestCase):
    def test_release_versions_align_across_manifests_and_locks(self) -> None:
        root = Path(__file__).resolve().parents[1]
        version = tomllib.loads((root / "pyproject.toml").read_text())["project"]["version"]
        manifests = ["Cargo.toml", "bindings/python/Cargo.toml",
                     "crates/provider-host/Cargo.toml", "crates/provider-spi/Cargo.toml",
                     "providers/bounded-expression/Cargo.toml", "providers/wasmtime/Cargo.toml"]
        for name in manifests:
            with self.subTest(manifest=name):
                path = root / name
                data = tomllib.loads(path.read_text())
                self.assertEqual(data["package"]["version"], version)
                for section in ("dependencies", "dev-dependencies", "build-dependencies"):
                    for dependency, spec in data.get(section, {}).items():
                        if dependency.startswith("co2-") and isinstance(spec, dict):
                            self.assertEqual(spec.get("version"), "=" + version)
                lock = tomllib.loads(path.with_name("Cargo.lock").read_text())
                for package in lock.get("package", []):
                    if package["name"].startswith("co2-"):
                        self.assertEqual(package["version"], version)
        workflow = (root / ".github/workflows/release.yml").read_text()
        self.assertIn("default: '" + version + "'", workflow)

    def test_private_paths(self) -> None:
        for path in ["pkg/docs/research/x.md", "pkg/docs/infra/publishing.md", "pkg/.env.production", "pkg/console.sh",
                     "../escape", "/absolute", "pkg/design.pdf", "pkg/a.pem"]:
            with self.assertRaises(ValueError):
                check_path(path)

    def test_internal_documentation_link_rejects(self) -> None:
        for target in [b"docs/infra/publishing.md", b"infra/publishing.md", b"../infra/publishing.md"]:
            with self.subTest(target=target), self.assertRaisesRegex(ValueError, "internal evidence reference"):
                check_bytes("docs/distribution.md", b"[Owner runbook](" + target + b")")

    def test_internal_runbook_rejects_even_if_explicitly_allowlisted(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            member = "context_coherence-0.1.1/docs/infra/publishing.md"
            payload = b"internal owner instructions"
            for name in ["source.tar.gz", "example.whl"]:
                path = Path(directory) / name
                if path.suffix == ".whl":
                    with zipfile.ZipFile(path, "w") as archive:
                        archive.writestr(member, payload)
                else:
                    with tarfile.open(path, "w:gz") as archive:
                        entry = tarfile.TarInfo(member)
                        entry.size = len(payload)
                        archive.addfile(entry, io.BytesIO(payload))
                with self.subTest(name=name), self.assertRaisesRegex(ValueError, "forbidden distribution path"):
                    audit(path, ["docs/infra/publishing.md"])

    def test_unreviewed_source(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "source.tar.gz"
            with tarfile.open(path, "w:gz") as t:
                info = tarfile.TarInfo("sdk/unreviewed.txt")
                data = b"harmless but unreviewed"
                info.size = len(data)
                t.addfile(info, io.BytesIO(data))
            with self.assertRaisesRegex(ValueError, "unreviewed"):
                audit(path, [])

    def test_output_substitution_and_canary(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "example.whl"
            for name, data in [("co2/unreviewed.txt", b"data"), ("co2/__init__.py", CANARY)]:
                with zipfile.ZipFile(path, "w") as z:
                    z.writestr(name, data)
                with self.assertRaises(ValueError):
                    audit(path, ["python/co2/__init__.py"])

    def test_native_build_path(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "example.whl"
            with zipfile.ZipFile(path, "w") as z:
                z.writestr("co2/_native.cpython-314-darwin.so", b"synthetic /Users/build-user/source.rs")
            with self.assertRaisesRegex(ValueError, "local build paths"):
                audit(path, [])

    def test_archive_link(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "source.tar.gz"
            with tarfile.open(path, "w:gz") as t:
                info = tarfile.TarInfo("sdk/link")
                info.type = tarfile.SYMTYPE
                info.linkname = "outside"
                t.addfile(info)
            with self.assertRaisesRegex(ValueError, "link"):
                audit(path, [])


if __name__ == "__main__":
    unittest.main()
