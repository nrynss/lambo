#!/usr/bin/env python3
"""#190 owner tool: draw candidate concept pairs from a dogfood store COPY for
labelling, stratified by cosine, without showing the cosines.

Writes a labelling sheet (pairs with empty labels, texts only) and a separate
key file (the cosines and node ids), so the labeller judges the texts blind,
as the labelling protocol in fixtures/eval/README.md asks. Never run it
against a live writer's file. The cosines are between the stored vectors,
which embed each concept framed by its derive prompt, so they are the
store's own similarities, not those of the bare texts on the sheet. With
numpy installed the scan is one matrix product; without it, a few thousand
concepts take minutes.

    python3 scripts/eval/sample_store_pairs.py --store /path/to/copy.db \
        --session lambo-dev --out sheet.json --key key.json

Then fill every row's `label` (related_distinct | paraphrase | unrelated |
skip), `family`, `relation` (identifier and correction families) and
`private` (false only once both texts are confirmed publishable; a row left
null or true is never folded in), and fold the sheet in
with `fold_owner_labels.py`.
"""
from __future__ import annotations

import argparse
import itertools
import json
import random
import sys

import _store
from ledger_misses import same_file

BINS = [0.55, 0.65, 0.75, 0.80, 0.85, 1.0001]


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--store", required=True)
    ap.add_argument("--session")
    ap.add_argument("--per-bin", type=int, default=60)
    ap.add_argument("--seed", type=int, default=190)
    ap.add_argument("--max-concepts", type=int, default=4000, help="O(n^2) scan cap")
    ap.add_argument("--out", required=True)
    ap.add_argument("--key", required=True)
    a = ap.parse_args(argv)
    if same_file(a.out, a.key):
        ap.error("--out and --key must be two files")

    rows = [(i, c, v) for i, c, v in _store.concepts(a.store, a.session) if v is not None]
    if len(rows) > a.max_concepts:
        print(f"{len(rows)} embedded concepts is over --max-concepts {a.max_concepts}", file=sys.stderr)
        return 2
    # One reservoir of --per-bin pairs per bin (memory stays bounded however
    # many pairs fall in a bin), plus the full count of each bin.
    rng = random.Random(a.seed)
    bins: dict[int, list[tuple[float, str, str, str, str]]] = {i: [] for i in range(len(BINS) - 1)}
    seen = {i: 0 for i in bins}
    cosines = _store.pairwise_cosines([v for _, _, v in rows])
    for (x, (ia, ca, va)), (y, (ib, cb, vb)) in itertools.combinations(enumerate(rows), 2):
        if len(va) != len(vb) or ca == cb:
            continue
        c = cosines(x, y)
        for k in range(len(BINS) - 1):
            if BINS[k] <= c < BINS[k + 1]:
                seen[k] += 1
                if len(bins[k]) < a.per_bin:
                    bins[k].append((c, ia, ca, ib, cb))
                else:
                    j = rng.randrange(seen[k])
                    if j < a.per_bin:
                        bins[k][j] = (c, ia, ca, ib, cb)
                break
    sheet, key = [], []
    for k, items in bins.items():
        for c, ia, ca, ib, cb in items:
            pid = f"store-{len(sheet) + 1:04d}"
            a_text, b_text = (ca, cb) if rng.random() < 0.5 else (cb, ca)
            sheet.append({"id": pid, "a": a_text, "b": b_text, "label": None, "family": None,
                          "relation": None, "private": None, "note": None})
            key.append({"id": pid, "cosine": round(c, 4), "bin": [BINS[k], BINS[k + 1]],
                        "node_ids": [ia, ib]})
    rng.shuffle(sheet)
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(sheet, f, indent=1, ensure_ascii=False)
    with open(a.key, "w", encoding="utf-8") as f:
        json.dump({"store_sha256": _store.sha256(a.store), "session": a.session, "seed": a.seed,
                   "embedded_concepts": len(rows),
                   "pairs_in_bin": {f"{BINS[k]}-{BINS[k + 1]}": seen[k] for k in bins}, "pairs": key}, f, indent=1)
    print(f"{len(sheet)} pairs from {len(rows)} embedded concepts; per bin "
          + ", ".join(f"[{BINS[k]}, {BINS[k + 1]}): {seen[k]}" for k in bins))
    return 0


if __name__ == "__main__":
    sys.exit(main())
