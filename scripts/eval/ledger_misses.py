#!/usr/bin/env python3
"""#190 owner tool: list the recall queries of one session from a
`lambo serve --ledger` file, as a sheet to label by text alone.

A ledger records no relevance judgement, so a "miss" cannot be read off it.
The sheet therefore holds every distinct recall query of the named session
and nothing else about it: the query text, in a seeded random order, with
empty `label`, `private` and `note`. Hit counts and cosines go to a separate
key file, which the labeller does not open, as `sample_store_pairs.py` does
for pairs. No query is chosen, dropped or ordered by a score, a rank or a
hit: a set picked by the measured system's own score cannot measure it.

    python3 scripts/eval/ledger_misses.py --ledger calls.jsonl \
        --session <session> --out misses.json --key misses-key.json

Only lines stamped with `--session` are read. A line that names another
session, or none, is counted and skipped: a ledger file can hold several
projects, and an unstamped line cannot be told apart. A leading work tag
(`[work project=... objective=...]`) is cut from the query, since it names
the task and is not part of the question; a query that is only a tag is
skipped. Only that shape is cut: `[work` followed by a `key=value` field. A
query that opens with other words in brackets, such as `[work-around ...]`,
stays whole.

Fill each row's `label` (`no_answer` when the store held no answer at the
time, `answerable`, or `skip`) and `private` (false only once the query is
confirmed publishable; a row left null or true is never folded in), then
fold the sheet in with `fold_owner_labels.py`. Keep both files outside the
repository: a ledger query is not public text.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import random
import re
import sys

# `[work`, then a first `key=value` field, then anything up to the bracket.
WORK_TAG = re.compile(r"^\s*\[work\s+[\w-]+=[^\]]*\]\s*", re.IGNORECASE)


def strip_work_tag(query: str) -> str:
    """The query without its leading `[work ...]` tags and outer spaces."""
    while True:
        cut = WORK_TAG.sub("", query, count=1)
        if cut == query:
            return query.strip()
        query = cut


def row_id(query: str) -> str:
    """An id from the text alone, so it says nothing about order or score."""
    return "ledger-" + hashlib.sha256(query.encode("utf-8")).hexdigest()[:10]


def read(paths: list[str], session: str) -> tuple[dict[str, dict], dict[str, int]]:
    """Per distinct query of `session`, what the ledger saw; and line counts."""
    seen: dict[str, dict] = {}
    counts = {"lines": 0, "unparseable": 0, "recalls_in_session": 0,
              "recalls_without_session": 0, "recalls_in_other_sessions": 0, "only_a_work_tag": 0}
    for path in paths:
        with open(path, encoding="utf-8") as f:
            for line in f:
                counts["lines"] += 1
                try:
                    e = json.loads(line)
                except json.JSONDecodeError:
                    counts["unparseable"] += 1
                    continue
                if (not isinstance(e, dict) or e.get("kind") != "call" or e.get("tool") != "lambo_recall"
                        or not isinstance(e.get("query"), str)):
                    continue
                if e.get("session") is None:
                    counts["recalls_without_session"] += 1
                    continue
                if e["session"] != session:
                    counts["recalls_in_other_sessions"] += 1
                    continue
                counts["recalls_in_session"] += 1
                q = strip_work_tag(e["query"])
                if not q:
                    counts["only_a_work_tag"] += 1
                    continue
                hits = e.get("hits") or []
                cos = [h.get("legs", {}).get("vector_cosine") for h in hits if isinstance(h, dict)]
                cos = [c for c in cos if isinstance(c, (int, float))]
                hit_count = e.get("hit_count") if isinstance(e.get("hit_count"), int) else len(hits)
                row = seen.setdefault(q, {"times": 0, "hit_counts": [], "best_vector_cosines": []})
                row["times"] += 1
                row["hit_counts"].append(hit_count)
                row["best_vector_cosines"].append(max(cos) if cos else None)
    return seen, counts


def build(paths: list[str], session: str, seed: int) -> tuple[list[dict], dict]:
    seen, counts = read(paths, session)
    # Sorted before the shuffle, so the order depends on the seed and the
    # texts only: not on the order of the ledger, and not on any score.
    queries = sorted(seen)
    random.Random(seed).shuffle(queries)
    sheet = [{"id": row_id(q), "query": q, "label": None, "private": None, "note": None} for q in queries]
    key = {"session": session, "seed": seed, "counts": counts, "distinct_queries": len(queries),
           "queries": {row_id(q): seen[q] for q in sorted(seen)}}
    return sheet, key


def same_file(a: str, b: str) -> bool:
    """Whether two paths name one file, by where they lead or, where both
    exist, by the file itself (a hard link has two real paths)."""
    if os.path.realpath(a) == os.path.realpath(b):
        return True
    return os.path.exists(a) and os.path.exists(b) and os.path.samefile(a, b)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ledger", required=True, nargs="+")
    ap.add_argument("--session", required=True, help="the one session whose recalls are listed")
    ap.add_argument("--out", required=True, help="the sheet: query text only")
    ap.add_argument("--key", required=True, help="hit counts and cosines, kept from the labeller")
    ap.add_argument("--seed", type=int, default=190)
    a = ap.parse_args(argv)
    if same_file(a.out, a.key):
        ap.error("--out and --key must be two files")
    sheet, key = build(a.ledger, a.session, a.seed)
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(sheet, f, indent=1, ensure_ascii=False)
        f.write("\n")
    with open(a.key, "w", encoding="utf-8") as f:
        json.dump(key, f, indent=1, ensure_ascii=False)
        f.write("\n")
    c = key["counts"]
    print(f"{len(sheet)} distinct recall queries of session {a.session} "
          f"({c['recalls_in_session']} recalls; skipped {c['recalls_without_session']} without a session, "
          f"{c['recalls_in_other_sessions']} of other sessions, {c['only_a_work_tag']} that were only a work tag)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
