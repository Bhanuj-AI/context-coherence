# Review Distribution Inputs

[06 — Reference](reference.md) · [Explore documentation](README.md)

No package is published by these commands. Build proposed distributions from the reviewed source allowlist, then audit the actual archives. `.gitignore` and Maturin exclusions are additional safeguards; neither replaces inspecting built artifacts.

```sh
python -m pip install --require-hashes -r requirements/build.txt
python -m unittest tools.test_release tools.test_distribution_contract -v
python tools/prepare_source.py --out /tmp/co2-source-candidate
```

Use a previously nonexistent output directory. The helper stages reviewed inputs, builds and audits the source archive, safely extracts it, verifies every reviewed file hash and writes `source.build.json`. From the printed extracted source directory, build a candidate:

```sh
python tools/build_release.py --variant base --out /tmp/co2-base-candidate
python tools/check_release.py --artifact /path/to/the/actual.whl
```

Replace the artifact path with the actual output. Build optional native variants from the same extracted source using [explicit variant names](installation.md). Each wheel has a `.build.json` sidecar binding its complete SHA-256, version, native features, source file hashes, compiler and interpreter. Retain both files. The sidecar is unsigned build provenance for review; it neither proves a trusted build environment nor grants dependency assurance.

Install each candidate into a clean environment and execute `tools/verify_installation.py` from outside the source directory. Wasmtime variants also need the pinned Wasmtime Python runtime. Inspect native links with `otool -L` on macOS or `ldd`/`readelf` and `auditwheel show` on Linux; validate wheel tags on the actual interpreter/architecture. Audit-tool, build-tool and test-tool requirements have separate hash-locked files under `requirements/`.


`release-manifest.txt` enumerates reviewed regular files, including source, public guides, examples, tests, optional providers, pinned locks and licensing. The checker rejects private evidence directories, environment files, workstation references in public prose, archives, PDF design references, links and credential-shaped assignments. New active source/tests/workflows must be added explicitly. It audits archive members and bytes; it is a bounded hygiene check, not a universal secret detector or substitute for owner review of Git history.

`tools/build_release.py` rejects unreviewed caller compiler/cross-build overrides and supplies source/home/temporary-directory remappings for Rust and bundled C diagnostics. The audit rejects known workstation/build paths in native binaries. Raw development builds can retain such paths; audit proposed release wheels rather than assuming that stripping debug symbols removes them.

Base wheels contain no runtime providers or SQLite feature. For a feature build, select an explicit `--variant` from the [installation contract](installation.md); its private local version identifies the selected native features. Verify `co2.persistence_available()` and `available_provider_implementations()` in each installed wheel; an extra cannot change a wheel's compiled features. Clean base and durable installations are distinct validation cases.

The routine artifact-check workflow builds source/base artifacts without publication. The separate manually dispatched candidate workflow references the `release-candidate-review` environment, builds isolated source/wheel profiles, tests clean installs, runs native durability/provider checks and retains artifacts and dependency reports. The owner must configure required environment reviewers and qualified runners; an environment name alone is not an approval mechanism.

Hosted action pins require current supported runners. A candidate is publishable only after its actual required jobs succeed. The candidate workflow itself neither publishes packages nor creates tags; the separate manual publisher uses short-lived OIDC only after verification.

Public package publication requires the [Trusted Publishing owner configuration](publishing.md) and explicit production approval. Supported platform and runtime claims remain limited to the [configuration matrix](capabilities.md).

## Audit Locked Components

Install the pinned Rust scanner with `cargo install --locked cargo-deny --version 0.22.2`. Run `python tools/audit_dependencies.py --out /tmp/co2-audit` with a new output directory. Cargo-deny performs RustSec advisory, licence, source and dependency-ban checks; no other Rust advisory executable is required.

The runner covers every public Cargo lock: Core, Python bridge, provider host, provider SPI, expression provider and Wasmtime provider. It checks default/all-feature graphs, Core admission/persistence and all eight bridge variants (21 configurations). Metadata resolution is locked and no target filter is applied.

Per-lock inventory checks make every captured package an audit root, preserving its real identity, version, source, features and dependency edges; the scanner must confirm that it received every locked package. This includes optional packages that ordinary reachability pruning could omit. The audit-root projection does not change Cargo manifests/locks or claim that every inventoried crate is linked in a binary.

Unknown/new public lock files fail until coverage is explicitly added. This is dependency-graph validation, not additional platform execution.

Vulnerability/notice advisories fail. Transitive unsoundness and unmaintained advisories are included with no advisory ignores or severity suppression. The existing licence allowlist, source restrictions, duplicate-version warnings and yank warnings are retained.

Known yanked packages remain visible; a warning is not silently converted into a vulnerability exemption. The runner checks the exact scanner version and complete check summaries, refreshes the official RustSec/index data once, then evaluates all graphs against that snapshot. JSON reports identify the database revision/date, policy/lock hashes, scanner binary and individual check results.

`--offline` explicitly uses cached data with the configured freshness limit; missing/invalid advisory data fails.

For scanner self-verification, pass `--tool-manifest` pointing to the installed `cargo-deny-0.22.2/Cargo.toml` in Cargo's registry source cache. Candidate CI requires this additional advisory check and complete scanner-lock coverage. Tool dependencies belong in a separate tooling inventory, not the Co2 product inventory. Optional Python packages and Python build/test tools retain their separate audit/licence requirements.

Security-only runs do **not** regenerate product SBOMs. Use `--write-native-sbom` explicitly only when the independent native inventory needs updating. That CycloneDX 1.6 inventory covers all native features and target/build dependencies, bundled SQLite and Rust std; each wheel links its enabled subset. Retain the original product inventories and wheel provenance when reviewing tooling-only or documentation-only source changes. `THIRD_PARTY_NOTICES.md` and `LICENSES/` preserve bundled notices; optional Python packages retain their own distribution notices. Automated audit results are time-bound evidence, not a guarantee of vulnerability or secret absence.

A source archive refreshed after a tooling-only change has a new source hash. Preserve earlier wheel hashes/sidecars against their original source baseline and record the source delta; do not relabel old wheels as builds of the refreshed source or rebuild product artifacts solely to change tooling provenance.

Keep the exact source hashes, locks, source archive, wheel sidecars, native link reports, audit database revision, test results and SHA-256 artifact inventory together. Independently repeat builds before asserting byte reproducibility. Review proposed tracked files and available Git objects separately: an archive allowlist cannot sanitize existing repository history. A committed reviewed baseline, repository ownership, platform gates and explicit owner publication approval remain separate release prerequisites.

Advisory behavior is documented in the [official cargo-deny guide](https://embarkstudios.github.io/cargo-deny/checks/advisories/index.html) and [configuration reference](https://embarkstudios.github.io/cargo-deny/checks/advisories/cfg.html). Release validation uses pinned 0.22.2; future tool upgrades require renewed coverage/rejection checks.

For manual OIDC promotion of a complete reviewed base candidate, follow [Trusted Publishing and exact owner configuration](publishing.md). The publisher validates source/run/attempt bindings and TestPyPI installations before any approved production upload; it never rebuilds distributions.
