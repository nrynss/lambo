#!/usr/bin/env bash
# The checks to run on this machine before every push. A pull request runs only
# formatting, clippy, and the script, docs and Lean checks; the Rust tests and
# the other feature builds run in CI for a release only, so a test that fails is
# caught here or not until then. See scripts/ci/README.md.
#
#   scripts/pre-push.sh          run what the change since origin/main needs
#   scripts/pre-push.sh --all    run everything, whatever changed
#
# Every check runs even after one fails, so one run lists every failure. The
# exit status is 0 only when all of them passed. Logs: target/pre-push/.
set -uo pipefail

all=false
case "${1:-}" in
  '') ;;
  --all) all=true ;;
  *) echo "usage: scripts/pre-push.sh [--all]" >&2; exit 2 ;;
esac

cd "$(dirname "$0")/.." || exit 2
logs=target/pre-push
mkdir -p "$logs" || exit 2
failed=()
light=()
trap 'kill $(jobs -p) 2>/dev/null' EXIT

# What is being tested, to tell at the end whether it changed meanwhile.
tree() {
  {
    git rev-parse HEAD
    git status --porcelain
    git diff HEAD
    git ls-files --others --exclude-standard -z | xargs -0 git hash-object -- 2>/dev/null
  } | git hash-object --stdin
}
tested=$(git rev-parse --short HEAD) || exit 2
[ -z "$(git status --porcelain)" ] || tested+=' plus uncommitted changes'
before=$(tree)

report() {
  local name=$1 status=$2 seconds=$3
  if [ "$status" = 0 ]; then
    printf '%-18s ok      %4ss' "$name" "$seconds"
    awk '/^test result:/ { p += $4; i += $8; n++ }
         END { if (n) printf "  %d passed, %d ignored", p, i }' "$logs/$name.log"
    echo
    # Drift is a reminder to re-read a model, not a failure (formal/README.md).
    [ "$name" != model-drift ] || grep -E 'no longer match' "$logs/$name.log" | sed 's/^/    /'
  else
    printf '%-18s FAILED  %4ss  %s\n' "$name" "$seconds" "$logs/$name.log"
    tail -n 25 "$logs/$name.log" | sed 's/^/    /'
    failed+=("$name")
  fi
}

run() {
  local name=$1 start=$SECONDS status=0
  shift
  "$@" > "$logs/$name.log" 2>&1 || status=$?
  report "$name" "$status" "$((SECONDS - start))"
}

# The checks that need no cargo run beside the cargo ones; finish_light waits
# for them and reports them. A check that left no status counts as failed.
run_light() {
  local name=$1
  shift
  light+=("$name")
  rm -f "$logs/$name.status"
  (
    start=$SECONDS status=0
    "$@" > "$logs/$name.log" 2>&1 &
    # The EXIT trap above stops this subshell; pass that on to the check.
    check=$!
    trap 'kill "$check" 2>/dev/null; exit 1' TERM
    wait "$check" || status=$?
    echo "$status $((SECONDS - start))" > "$logs/$name.status"
  ) &
}

finish_light() {
  local name status seconds
  wait
  for name in "${light[@]}"; do
    status=1 seconds=0
    [ -f "$logs/$name.status" ] && read -r status seconds < "$logs/$name.status"
    report "$name" "$status" "$seconds"
  done
}

# The suite of the release feature set. Its SQLite vector tests must run: an
# ignored one would pass unnoticed (ci.yml's ship row checks the same thing).
test_ship() {
  cargo test --locked --features ship,fixtures || return 1
  local log=$logs/test-ship.log
  grep -qF 'test store::sqlite::tests::vector_e2e::sqlite_vector_leg_fires_on_an_organically_derived_concept ... ok' "$log" || {
    echo 'The SQLite vector leg test did not run'
    return 1
  }
  if grep -E '^test store::sqlite::tests::vector[^ ]* \.\.\.' "$log" | grep -vE ' \.\.\. ok$'; then
    echo 'A SQLite vector test did not run successfully'
    return 1
  fi
}

# Ask CI's own classifier what the change needs: every path that differs from
# origin/main, in the commit or in the working tree. If that cannot be worked
# out, run everything.
changed_inputs() {
  python3 -I - <<'PY'
import importlib.util
import os
import subprocess

spec = importlib.util.spec_from_file_location("classify", "scripts/ci/classify_changes.py")
classify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(classify)


def git(*args):
    return subprocess.run(["git", *args], check=True, stdout=subprocess.PIPE).stdout


base = git("merge-base", "origin/main", "HEAD").decode().strip()
paths = git("diff", "--name-only", "--no-renames", "-z", base, "HEAD", "--")
paths += git("diff", "--name-only", "--no-renames", "-z", base, "--")
paths += git("ls-files", "--others", "--exclude-standard", "-z")
result = classify.classify_paths(os.fsdecode(p) for p in paths.split(b"\0") if p)
print("rust" if result["rust"] else "no-rust")
PY
}

run_light ci-scripts python3 -m unittest discover -s scripts/ci -p 'test_*.py'
run_light eval-scripts python3 -m unittest discover -s scripts/eval -p 'test_*.py'
run_light eval-blind python3 -I scripts/eval/check_blind.py
run_light docs-mirror bash scripts/docs/check-mirror-drift.sh
run_light docs-anchors python3 -I scripts/docs/check-doc-anchors.py
run_light docs-examples python3 -I scripts/docs/check-doc-examples.py
run_light docs-tests bash -c 'python3 -I scripts/docs/test_check_doc_anchors.py &&
  python3 -I scripts/docs/test_check_doc_examples.py'
run_light model-drift python3 -I scripts/formal/check-model-drift.py

if ! $all && [ "$(changed_inputs)" = no-rust ]; then
  echo 'No Rust input changed since origin/main: skipped the cargo checks (--all runs them).'
else
  # One at a time: they share target/, and cargo locks it. Quickest first.
  run fmt cargo fmt --all -- --check
  RUSTDOCFLAGS='-D warnings' run doc cargo doc --locked --no-deps --features fixtures
  export RUSTFLAGS='-D warnings'
  run clippy-ship cargo clippy --locked --all-targets --features ship,fixtures -- -D warnings
  run clippy-default cargo clippy --locked --all-targets -- -D warnings
  run clippy-postgres cargo clippy --locked --all-targets --no-default-features --features store-postgres -- -D warnings
  run check-no-features cargo check --locked --no-default-features
  run test-ship test_ship
  run test-default cargo test --locked --all --features fixtures
  run test-sqlite-only cargo test --locked --no-default-features --features store-sqlite
  run test-candle cargo test --locked --features embed-candle
  if [ "$(uname -s)" = Darwin ]; then
    run check-metal cargo check --locked --all-targets --features embed-candle-metal
  fi
fi
finish_light

if [ "${#failed[@]}" -gt 0 ]; then
  echo "FAILED: ${failed[*]}"
  exit 1
fi
if [ "$(tree)" != "$before" ]; then
  echo 'The tree changed while the checks ran. Run them again on what you push.'
  exit 1
fi
echo "All checks passed on $tested."
