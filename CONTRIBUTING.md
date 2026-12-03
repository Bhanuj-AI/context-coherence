# Contribute Changes

[06 — Reference](docs/reference.md) · [Explore documentation](docs/README.md)

Start with [component ownership](docs/repository-structure.md), [public contracts](docs/public-api.md) and the [support matrix](docs/capabilities.md). The Rust authority owns domain correctness. Python translates its contracts. Frameworks own orchestration; providers own bounded execution through reviewed native interfaces. Keep changes at the component that owns the behavior.

## Preserve Correctness

Retain full-snapshot validation before publication, explicit immutable provenance, replay/ABA fencing and conservative dependency fallback. Do not infer completeness from framework state or resource reads. Plans classify work; the host chooses and executes it. Human decisions, side effects and irreversible work retain their revalidation/block/escalation rules.

Do not serialize dependency-engine internals or restore provider trust from stored metadata. New platform claims require native process/filesystem evidence, not cross-compilation alone. Do not silently increase minimum versions, relax storage checks or change dependency assurance.

## Validate Relevant Boundaries

```sh
cargo test --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
python -m unittest tools.test_release -v
python tools/check_release.py
```

Use the [SDK installation guide](docs/installation.md) for an isolated wheel build and run `python -m unittest discover -s python_tests -v` against the installed SDK. Build the Rust parity fixture when running cross-language tests. Optional framework suites retain [independent test commands](agent_frameworks_tests/README.md).

On qualified durable storage, also run:

```sh
cargo test --locked --features persistence-sqlite,provider-admission
cargo clippy --locked --all-targets --features persistence-sqlite,provider-admission -- -D warnings
```

Keep the small-stack deep-chain and exponential explanation-budget tests. Use synthetic inputs; routine validation must not require model credentials. Optional live-provider tests require explicit opt-in and bounded usage.

## Review Dependencies and Artifacts

Keep exact native dependency locks and versioned provider contracts. Review any dependency update with its advisory/licence impact, minimum compiler compatibility and relevant regressions. Refresh attribution texts and the reviewed release manifest deliberately. Proposed wheel variants must have distinct full versions and matching native-feature evidence.

Include the concrete behavior change, compatibility implications and actual validation results in a contribution. Clearly identify tests that were unavailable or skipped. Do not include secrets, private engineering evidence, generated binaries or unreviewed files. Follow the [security reporting policy](SECURITY.md) for vulnerabilities.

Changes are licensed under the project's Apache-2.0 licence; preserve applicable copyright and upstream notices. Publication, release tagging and release-environment approval remain maintainer decisions.
