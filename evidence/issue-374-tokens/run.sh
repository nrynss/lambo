#!/usr/bin/env bash
# Regenerate the #374 runs: the keyword index's rule for the edges of a word,
# and the identifier guard's comparison before a number, before and after.
#
# Usage:
#   BEFORE=/path/to/before-tree CONFIG=embedder.toml [CACHE_DIR=dir] \
#     bash evidence/issue-374-tokens/run.sh
#
# BEFORE is a checkout of the commit before the two changes (the parent of
# "Recall: the keyword index drops punctuation at the edges of a word"), with
# this tree's examples/eval_fusion and examples/eval_measure copied over it:
# the harness is the same on both sides and only the library differs.
#
#   git worktree add "$BEFORE" <that commit>
#   cp -R examples/eval_fusion examples/eval_measure "$BEFORE/examples/"
#
# CONFIG is a lambo.toml whose [embedder] table names the model. The committed
# runs used BGE-M3 through candle on the CPU, from the Hugging Face cache:
#
#   [embedder]
#   kind = "candle"
#   device = "cpu"
#   repo = "BAAI/bge-m3"
#   revision = "5617a9f61b028005a4858fdac845db406aefb181"
#   weights_file = "pytorch_model.bin"
#   offline = true
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${BEFORE:?set BEFORE to the checkout of the commit before the change}"
: "${CONFIG:?set CONFIG to a lambo.toml with the [embedder] table}"
# Writes to a new directory by default: the archived runs/ is the evidence.
OUT="${OUT:-evidence/issue-374-tokens/runs-rerun}"
CACHE_DIR="${CACHE_DIR:-$OUT}"
real() { python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$1"; }
if [ "$(real "$OUT")" = "$(real evidence/issue-374-tokens/runs)" ]; then
  echo "refusing to overwrite the archived runs/; set OUT to a new directory" >&2
  exit 2
fi
mkdir -p "$OUT" "$CACHE_DIR"
FEATURES=embed-candle,store-sqlite
cargo build --release --features "$FEATURES" --example eval_fusion --example eval_measure
(cd "$BEFORE" && cargo build --release --features "$FEATURES" --example eval_fusion --example eval_measure)
AFTER_BIN="${CARGO_TARGET_DIR:-target}/release/examples"
BEFORE_BIN="$BEFORE/target/release/examples"
run() {
  env -u LAMBO_EMBEDDER -u LAMBO_EMBED_DIM -u LAMBO_LLAMA_EMBED_URL -u LAMBO_LLAMA_MODEL \
    -u LAMBO_EMBED_DEVICE -u LAMBO_CONFIG EVAL_EMBEDDER_CONFIG="$CONFIG" "$@"
}
THREE="--variant max --variant rrf --variant keyword"
SWEEP="--variant rrf:k=1 --variant rrf:k=2 --variant rrf --variant rrf:k=5 --variant rrf:k=10"
# dev first, both rules; then held-out, once for each. It was not unseen: the
# README says what had scored it before.
# shellcheck disable=SC2086
run "$BEFORE_BIN/eval_fusion" --cache "$CACHE_DIR/fusion.jsonl" $THREE --out "$OUT/before-dev.json"
# shellcheck disable=SC2086
run "$AFTER_BIN/eval_fusion" --cache "$CACHE_DIR/fusion.jsonl" $THREE $SWEEP --out "$OUT/final-dev.json"
# shellcheck disable=SC2086
run "$BEFORE_BIN/eval_fusion" --cache "$CACHE_DIR/fusion.jsonl" $SWEEP --out "$OUT/before-dev-k.json"
# shellcheck disable=SC2086
run "$BEFORE_BIN/eval_fusion" --held-out --cache "$CACHE_DIR/fusion.jsonl" $THREE --out "$OUT/before-confirm.json"
# shellcheck disable=SC2086
run "$AFTER_BIN/eval_fusion" --held-out --cache "$CACHE_DIR/fusion.jsonl" $THREE --out "$OUT/after-confirm.json"
# The archived after-dev.json came from a build with the new search rule and
# the old guard; final-dev.json, from this tree, has the same three variants.
cp "$OUT/final-dev.json" "$OUT/after-dev.json"
# The identifier guard: the same cosines, the guard's answer per pair.
run "$BEFORE_BIN/eval_measure" --cache "$CACHE_DIR/measure.jsonl" \
  --out "$OUT/pairs-before.json" --detail "$CACHE_DIR/pairs-before.detail.json"
run "$AFTER_BIN/eval_measure" --cache "$CACHE_DIR/measure.jsonl" \
  --out "$OUT/pairs-after.json" --detail "$CACHE_DIR/pairs-after.detail.json"
python3 evidence/issue-374-tokens/guard.py "$CACHE_DIR/pairs-before.detail.json" \
  "$CACHE_DIR/pairs-after.detail.json" "$OUT/guard-pairs.json"
python3 evidence/issue-374-tokens/summarise.py "$OUT"
