#!/usr/bin/env python3
"""Reduce two `eval_measure --detail` files (the identifier guard before and
after #374) to runs/guard-pairs.json: per label, how many labelled pairs the
guard passes and how many would merge at the default threshold, and the pairs
whose answer changed. Stdlib only.

usage: guard.py BEFORE.detail.json AFTER.detail.json [OUT]

The detail files quote no text, only pair ids, labels and cosines. They are
12 MB each and are not committed; this summary is.
"""
import json
import pathlib
import sys

THRESHOLD = 0.85  # SEMANTIC_MATCH_THRESHOLD_DEFAULT
HERE = pathlib.Path(__file__).parent
SPLITS = {p["id"]: p["split"] for p in json.loads(
    (HERE / "../../fixtures/eval/pairs.json").read_text())}


def pairs(path):
    # Self-framed: what a one-concept derive stores and a merge compares.
    rows = json.loads(pathlib.Path(path).read_text())["pairs"]
    return {p["id"]: p for p in rows if p["framing"] == "self"}


before, after = pairs(sys.argv[1]), pairs(sys.argv[2])
out = pathlib.Path(sys.argv[3]) if len(sys.argv) > 3 else HERE / "runs/guard-pairs.json"
assert before.keys() == after.keys()
by_label, changed, newly_allowed = {}, [], []
for pid, b in before.items():
    a = after[pid]
    assert abs(a["cosine"] - b["cosine"]) < 1e-9, pid
    if b["review"]:
        continue
    r = by_label.setdefault(b["label"], dict.fromkeys(
        ["pairs", "same_before", "same_after", "merge_before", "merge_after"], 0))
    near = b["cosine"] >= THRESHOLD
    r["pairs"] += 1
    r["same_before"] += b["same_identifiers"]
    r["same_after"] += a["same_identifiers"]
    r["merge_before"] += b["same_identifiers"] and near
    r["merge_after"] += a["same_identifiers"] and near
    if a["same_identifiers"] != b["same_identifiers"]:
        changed.append({
            "id": pid, "label": b["label"], "family": b["family"], "split": SPLITS[pid],
            "cosine": b["cosine"], "same_before": b["same_identifiers"],
            "same_after": a["same_identifiers"],
        })
    if a["same_identifiers"] and not b["same_identifiers"]:
        newly_allowed.append(pid)
result = {
    "issue": 374,
    "framing": "self",
    "threshold": THRESHOLD,
    "by_label": dict(sorted(by_label.items())),
    "changed": changed,
    "newly_allowed": newly_allowed,
}
out.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n")
print(json.dumps(result["by_label"], indent=2))
print("changed:", [p["id"] for p in changed], "newly allowed:", newly_allowed)
