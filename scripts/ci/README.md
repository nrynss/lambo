# CI and release checks

| When | What runs |
|---|---|
| Before every push, on your machine | `scripts/pre-push.sh`: formatting, clippy on three feature sets, the docs build, every test suite, and the docs, CI script and evaluation set checks |
| Pull request, and push to `main` | `ci.yml`: the CI script and evaluation set checks (`changes`), formatting and clippy (`lint`), and the docs checks (`docs-mirror`) |
| Pull request that touches the Lean models, the Rust they describe, or the dependencies | `lean.yml` (also on `main`), `model-drift.yml`, `dependencies.yml` (also weekly) |
| Release | `ci.yml` started by hand: every test suite and feature build on Linux, and a compile check of the Metal build on macOS |

CI runs no Rust tests on a pull request or after a merge. **A failing test is caught
by `scripts/pre-push.sh` or not until the release**, so run it before every push.
With no option it skips the cargo checks when nothing that Rust reads has
changed since `origin/main`; `--all` runs everything.

On pull requests and pushes `ci.yml` first runs a lightweight changes
classifier. Rust inputs start `lint`. Docs pages, `scripts/docs/`, and the
sources the docs' anchors cite (the Lean models, the oracle vectors and any
`src/` file) start the docs job: the mirror drift check and the anchor and
example checks. Unknown or unavailable diff bases run both.

## Releasing

A manual run of `ci.yml` always runs full validation. Its `full-ci` job
succeeds only after every Rust validation job passes, and every other run skips
it. Release preflight requires both the newest matching main CI run and its
current attempt's `full-ci` job to succeed for the exact tagged commit, so a
green pull request or a green push to `main` does not qualify. Builds, checksums
and publishing follow; release does not rerun tests.

Merge the release commit to `main`, start the full run on it, and wait for it to
pass before you tag. Merge nothing else in between: the run tests the head of
`main`.

```sh
gh workflow run ci.yml --ref main
```

Tag the validated commit as `v<package.version>` to publish. A manual release
workflow run is a diagnostic dry run: it bypasses the green-CI gate, builds
assets and uploads workflow artifacts, and cannot publish.

## Changing the workflows

When adding an embedded file or test fixture outside the existing input
trees, update `classify_changes.py` and its independent input-boundary tests.
Keep the classifier's docs prefixes covering every file `scripts/docs/` reads.

Validate workflow changes locally with:

```sh
python3 -m unittest discover -s scripts/ci -p 'test_*.py'
actionlint -ignore 'constant expression "false" in condition' .github/workflows/*.yml
bash scripts/docs/check-mirror-drift.sh
```

The narrow actionlint exception preserves the deliberately disabled
CockroachDB live job. It does not enable that job or hide other findings.
