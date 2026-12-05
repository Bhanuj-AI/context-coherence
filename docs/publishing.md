# Publish reviewed distributions

[06 — Reference](reference.md) · [Distribution contracts](distribution.md) · [Supported configurations](capabilities.md)

Co2 publication promotes an already reviewed candidate. Builds and tests stay in `release-candidate.yml`; the separate manually dispatched `release.yml` verifies and uploads its exact base distributions. Publishing never rebuilds, renames or repairs a wheel. Nothing in this guide announces an existing PyPI release.

```mermaid
flowchart TD
    C[Existing CI checks] --> R[Reviewed candidate build and tests]
    R --> B[Sealed source and base wheel bundle]
    B --> V[Manual release verification]
    V --> T[TestPyPI upload with OIDC]
    T --> I[Twelve clean installation checks]
    I --> A[Explicit production environment approval]
    A --> P[PyPI upload of the same bytes]
```

The same source commit and artifact bytes pass through both indexes; approval does not trigger another build.

## Identify the initial package

| Setting | Value |
| --- | --- |
| Python distribution / normalized index project | `context-coherence` |
| Python import | `co2` |
| Initial public version | `0.1.0` |
| Repository owner | `Bhanuj-AI` (organization) |
| Repository name | `context-coherence` |
| Publishing workflow filename | `release.yml` (stored at `.github/workflows/release.yml`) |
| Candidate workflow | `.github/workflows/release-candidate.yml` |
| Allowed workflow ref | Branch `main` only |
| Public native variant | `base` only |

A name lookup returning HTTP 404 means no project is currently listed, not that the name is reserved or guaranteed registrable. Configure pending publishers while the name remains available. A pending publisher does not reserve a name; ownership is established on first successful upload. See [PyPI pending publishers](https://docs.pypi.org/trusted-publishers/creating-a-project-through-oidc/).

## Configure owner-controlled publishers

These are **manual owner configuration instructions**, not settings created by Co2 tooling. Register the two pending publishers separately, under the account that should own each resulting project:

| Form field | Production PyPI | TestPyPI |
| --- | --- | --- |
| Form location | [PyPI account publishing](https://pypi.org/manage/account/publishing/) | [TestPyPI account publishing](https://test.pypi.org/manage/account/publishing/) |
| PyPI project name | `context-coherence` | `context-coherence` |
| GitHub Owner | `Bhanuj-AI` | `Bhanuj-AI` |
| Repository name | `context-coherence` | `context-coherence` |
| Workflow name | `release.yml` | `release.yml` |
| Environment name | `pypi` | `testpypi` |
| Initial version to upload | `0.1.0` | `0.1.0` |

Enter the **filename**, not the workflow's displayed title or full path, in the publisher form. Do not create persistent PyPI API tokens, provide a publishing password, or add token secrets. GitHub's short-lived OIDC identity authenticates the pinned PyPA publishing action. [PyPI documents the job-level permission model](https://docs.pypi.org/trusted-publishers/using-a-publisher/).

Create these GitHub environments under repository **Settings → Environments**:

| Environment | Required reviewers | Deployment branches and tags | Admin bypass |
| --- | --- | --- | --- |
| `release-candidate-review` | `thisisbhanuj` | Selected rule: type **Branch**, name **main**; no other rules | Disable |
| `testpypi` | Optional additional owner review | Selected rule: type **Branch**, name **main**; no other rules | No bypass needed for optional review; disable if adding review |
| `pypi` | `thisisbhanuj` | Selected rule: type **Branch**, name **main**; no other rules | Disable |

`Bhanuj-AI` is an organization and cannot be entered as a user reviewer. `thisisbhanuj` is the verified maintainer login. With a sole maintainer dispatching and reviewing, leave **Prevent self-review** off: approving the production environment is still an explicit separate action. For independent approval, add another authorized reviewer and enable Prevent self-review; the dispatcher then cannot approve their own deployment. No workflow or automation approves a deployment.

Reviewer rules must actually be supported by the repository's GitHub plan and visibility. GitHub restricts reviewer protection on private repositories for some plans. A missing environment can be created implicitly without protection; its name is insufficient. The publisher reads the actual environment restrictions and reviewer/bypass settings and checks recorded environment approvals. Unsupported/missing controls fail closed. See [GitHub environment management](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments).

Keep `main` protected through owner-reviewed repository settings, especially release tooling and workflow edits. Branch protection is a separate owner control; this workflow checks the explicit environment branch allowlist and routine CI, but cannot protect itself from a malicious repository administrator changing trusted code/settings. No repository settings are modified by these scripts.

## Complete the existing candidate review

The candidate workflow remains manual and retains its reviewed source, 12 memory jobs, one hosted macOS native job and dependency audits. Memory/native jobs consume the same canonical reviewed source archive, validating its full source inventory against the checkout. Existing native feature tests remain required; private native wheels are not included in the public upload bundle.

The public base release uses only GitHub-hosted runners. Its 12 base-wheel jobs cover Linux x86_64, Linux ARM64 and macOS ARM64. The hosted macOS/APFS native job retains private feature-variant, durable and provider regression checks; these variants are excluded from publication. Dedicated Linux/ext4 infrastructure is not a prerequisite for publishing the SQLite-free base SDK. Linux durable qualification remains a separate obligation for distributing or changing Linux persistence variants. Existing EBS-backed ext4 process-recovery evidence does not establish physical-local storage or power-loss guarantees, and this workflow does not broaden those guarantees.

A final `assemble` job runs only after source, every memory/native matrix entry and audits succeed. It produces one artifact named **`release-candidate-RUN_ID-RUN_ATTEMPT`** with:

- `dist/`: one source archive and 12 base wheels, exclusively.
- `evidence/`: the original source inventory, all wheel build sidecars and eight Linux auditwheel reports.
- `candidate.json`: versioned inventory binding repository, workflow, run/attempt, source commit/ref, package version, expiry and every file's SHA-256/size.

Copy the `candidate.json` SHA-256 from the assembly summary for owner review. Artifact transport digests are also verified by the pinned download action, with mismatch treated as an error. The per-file manifest does not replace trust in the reviewed builder/runner; it binds the retained bytes to that trusted process.

Before promotion, the publisher requires a completed successful candidate run, **all 16 expected candidate jobs** on the current attempt, successful latest push runs of all seven routine workflows for the same source commit, an unexpired sealed artifact and recorded candidate-review approval for the current environment identity. Partial job reruns missing the full current-attempt matrix reject; start a fresh complete candidate run instead. Do not add `continue-on-error` or skip native/audit gates to get a publishable bundle.

## Inspect the exact public matrix

Every release bundle must contain all of the following interpreter-specific base wheels and one `context_coherence-0.1.0.tar.gz` source distribution:

| Build/installation runner | Architecture | CPython / ABI pairs | Exact platform tag | Wheel count |
| --- | --- | --- | --- | --- |
| `ubuntu-24.04` | x86_64 | `cp311-cp311`, `cp312-cp312`, `cp313-cp313`, `cp314-cp314` | `manylinux_2_34_x86_64` | 4 |
| `ubuntu-24.04-arm` | ARM64 | Same four pairs | `manylinux_2_34_aarch64` | 4 |
| `macos-26` | Apple Silicon | Same four pairs | `macosx_11_0_arm64` | 4 |

Example: `context_coherence-0.1.0-cp314-cp314-manylinux_2_34_x86_64.whl`. Only standard GIL-enabled CPython 3.11–3.14 is in this matrix. There are no `abi3`, free-threaded, Windows, macOS Intel, musllinux or universal wheels. Configuring this matrix is not a claim that its unexecuted jobs passed. The [capability matrix](capabilities.md) distinguishes previously executed configurations from these required release checks.

`manylinux_2_34` promises a compatible glibc 2.34+ ABI on the named architecture, not glibc 2.17 / manylinux2014 or Alpine/musl portability. Retained native Linux artifacts have this tag and auditwheel reports identify GLIBC_2.34 requirements. The candidate must independently pass the same floor: mismatched tags or auditwheel reports block sealing. The publisher does not retag an artifact. A build on a newer host is not permission to claim an older manylinux floor. See [PyPA compatibility tags](https://packaging.python.org/en/latest/specifications/platform-compatibility-tags/#manylinux).

The macOS tag is the binary deployment target, not evidence of tests on every macOS version from 11 onward. Hosted clean installation is tested on the named runner; existing runtime qualification remains limited to documented hosts. Source installs require the pinned Maturin build backend, Rust/Cargo 1.95+ and a native toolchain; unsupported platforms do not become qualified merely because an sdist is available.

## Keep native variant identities separate

All variants own the same `co2` module through `context-coherence`; installing extras cannot change compiled native features. The private local-version suffixes remain unchanged and **are never sent to either public index by this workflow**:

| Variant | Version |
| --- | --- |
| `base` | `0.1.0` — public candidate |
| `persistence` | `0.1.0+native.persistence` |
| `expression` | `0.1.0+native.expression` |
| `wasmtime` | `0.1.0+native.wasmtime` |
| `reference` | `0.1.0+native.reference` |
| `persistence-expression` | `0.1.0+native.persistence.expression` |
| `persistence-wasmtime` | `0.1.0+native.persistence.wasmtime` |
| `persistence-reference` | `0.1.0+native.persistence.reference` |

Private feature wheels stay in their existing review artifacts/local distribution process. Do not strip their local version suffix, overwrite a base filename or publish overlapping native features as indistinguishable `0.1.0` wheels. The [existing installation contract](installation.md#choose-native-features) remains authoritative.

## Dispatch promotion deliberately

After owner approval to commit/push these changes and configure the required controls, run a new complete candidate from `main`. Freeze that source commit through TestPyPI and production promotion. Select **Publish reviewed distributions**, branch **main**, and enter:

| Dispatch input | Required value |
| --- | --- |
| `candidate_run_id` | The successful new candidate's numeric run ID |
| `source_commit` | Full 40-character SHA; must equal candidate source and this dispatched workflow's `github.sha` |
| `version` | `0.1.0` |
| `candidate_sha256` | Exact 64-character `candidate.json` digest from the candidate summary |
| `publish_to_pypi` | `false` for TestPyPI-only validation; `true` to request production promotion after the same validation and environment approval |

The workflow checks repository/ref/source/version, downloads the exact sealed artifact and rejects missing files, stale source inventories, unsupported metadata/tags, feature variants, failed/skipped jobs and expiry. It never checks out or executes a caller-selected candidate script. Checks run from the same reviewed main commit. Candidates expire after seven days; artifact deletion/expiry, changed attempts and inconsistent inventories block promotion.

TestPyPI receives the exact distributions using OIDC and publish attestations. Twelve clean installation jobs then download their compatible wheels **from TestPyPI**, compare bytes with the candidate, install without dependency/index mixing, run the existing installation verifier and execute the lending quickstart. The TestPyPI release's complete filename/digest set must match all 13 distributions. No source or wheel is rebuilt during this process.

Production needs every TestPyPI installation job to succeed, `publish_to_pypi=true`, and explicit `pypi` environment approval. After approval it rechecks controls, recorded approval, expiry, the completed candidate, TestPyPI digests and production absence before uploading. Only the two publishing jobs receive `id-token: write`; build/validation jobs have no OIDC write permission. The PyPA action generates PEP 740 publish attestations for the distribution digests. These identify the publishing workflow; they are not an independent proof of every compiler operation. [PyPI attestation documentation](https://docs.pypi.org/attestations/producing-attestations/).

Publication exposes distributions and attestation identity publicly. Review the [source allowlist and exclusions](distribution.md) before approving. Concurrency is serialized with cancellation of an active publisher disabled. The index also enforces immutable filenames; the workflow uses `skip-existing: false` and refuses an existing production version, including partial versions. Multiple-file uploads are not a cross-index atomic transaction and cannot be rolled back by Co2 tooling.

An already complete TestPyPI release may be reused only if every filename/hash matches this candidate exactly; the full installation validation still runs. This supports a later production request for the same frozen candidate without uploading duplicates. A partial/different/yanked TestPyPI release rejects. Partial uploads require explicit maintainer investigation; do not bypass checks or silently resume with `skip-existing`. A new source/version and newly qualified candidate may be required. If production already exists, promotion stops rather than claiming a second successful release.

## Install after publication

These commands are **prospective** and work only after the owner has actually published that version:

```sh
python -m pip install 'context-coherence==0.1.0'
python -m pip install 'context-coherence[langgraph]==0.1.0'
python -m pip install 'context-coherence[openai-agents]==0.1.0'
python -m pip install 'context-coherence[google-adk]==0.1.0'
python -m pip install 'context-coherence[claude-agents]==0.1.0'
```

For the base-only TestPyPI smoke check in a clean environment:

```sh
python -m pip install --index-url https://test.pypi.org/simple/ --no-deps --only-binary=:all: 'context-coherence==0.1.0'
```

Do not mix TestPyPI and production dependency indexes for this check. Optional extras install framework/runtime Python packages; they do not provide persistence or native runtime-provider factories absent from the public base wheel. Advanced native builds retain the [local variant installation instructions](installation.md).
