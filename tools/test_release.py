"""Adversarial distribution checks using only disposable synthetic archives."""
from pathlib import Path
import tarfile
import tempfile
import io
import unittest
import zipfile

from tools.check_release import CANARY, audit, check_path, check_bytes


class ReleaseChecks(unittest.TestCase):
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
            member = "context_coherence-0.1.0/docs/infra/publishing.md"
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
