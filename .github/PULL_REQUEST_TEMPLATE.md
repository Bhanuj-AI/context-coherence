## Summary

Describe the problem, the resulting behavior and why this change is needed.
Link related issues and include a small before/after example where useful.

## Type of Change

- [ ] Bug fix
- [ ] Feature
- [ ] API change
- [ ] Runtime provider SPI or contract change
- [ ] Documentation
- [ ] Refactor
- [ ] Test coverage
- [ ] Maintenance

## Areas Affected

- [ ] Resource versions, dependencies or context validity
- [ ] Recomputation planning or execution semantics
- [ ] Atomic publication or concurrency
- [ ] Lifecycle or memory management
- [ ] Optional persistence or recovery
- [ ] Runtime provider SPI, broker or evidence admission
- [ ] Rust API or private dependency engine
- [ ] Python SDK or native bindings
- [ ] Framework integrations or examples
- [ ] Distribution, CI or release tooling
- [ ] Documentation

## Validation

- [ ] Ran checks appropriate to the affected components.
- [ ] Added or updated tests where behavior changed.
- [ ] Updated documentation where behavior or contributor workflows changed.

List exact commands and results, including focused or integration tests.
Explain relevant checks that were not run or were skipped and why. Distinguish
mock execution from actual framework/runtime or live-provider validation.
Use CONTRIBUTING.md for component-specific commands; a documentation change
does not require every optional integration or a live model call.

## Compatibility Notes

Describe affected Rust/Python APIs, provider SPI versions, package identities,
native feature variants, supported platforms and persisted records. Identify any
migration, build or rollout requirements. State whether existing consumers and
historical artifacts remain compatible, or mark this section not applicable.

## Coherence and Trust Notes

Describe relevant effects on full-snapshot validation, immutable dependency
provenance, replay/ABA protection, dependency assurance and conservative fallback.
Explain any changes to probabilistic recomputation policy, side-effect safety,
human revalidation, provider enrollment or recovery reconciliation.

Identify host assertions and trusted boundaries separately from enforced
guarantees. Co2 owns validity and publication; the host retains execution and
orchestration. Mark this section not applicable when these contracts are unaffected.

## Checklist

- [ ] Public APIs and documentation use consistent terminology.
- [ ] Examples and fixtures use synthetic data and omit credentials or sensitive payloads.
- [ ] New public files are included in the reviewed release inventory and source-package rules where required.
- [ ] The change preserves architectural ownership, or explicitly documents a proposed boundary change.
