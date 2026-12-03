"""Create an audited source distribution and extract its reviewed rebuild inputs."""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tarfile
from check_release import audit, manifest


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    stage = out / 'reviewed'
    subprocess.run([sys.executable, str(root / 'tools/check_release.py'), '--stage', str(stage)], check=True)
    subprocess.run([sys.executable, '-m', 'maturin', 'sdist', '--out', str(out)], cwd=stage, check=True)
    archive, = out.glob('*.tar.gz')
    audit(archive, manifest(root))
    extracted = out / 'extracted'
    extracted.mkdir()
    with tarfile.open(archive) as source:
        # audit rejects absolute/traversal names, links and all special entries first.
        source.extractall(extracted, filter='data')
    rebuild, = extracted.iterdir()
    entries = manifest(rebuild)
    baseline = {n: hashlib.sha256((stage/n).read_bytes()).hexdigest() for n in manifest(stage)}
    if any(hashlib.sha256((rebuild/n).read_bytes()).hexdigest() != digest for n, digest in baseline.items()):
        raise ValueError('source distribution changed reviewed source bytes')
    report = {'schema': 1, 'sdist': archive.name, 'sha256': hashlib.sha256(archive.read_bytes()).hexdigest(),
              'source_files': [{'path': n, 'sha256': baseline[n]} for n in entries],
              'rebuild_directory': str(rebuild), 'publication_authorized': False}
    (out/'source.build.json').write_text(json.dumps(report, indent=2)+'\n')
    print(rebuild)


if __name__ == '__main__':
    main()
