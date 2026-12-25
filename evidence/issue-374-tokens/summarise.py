#!/usr/bin/env python3
"""Print the #374 tables from the run files in runs/ (stdlib only)."""
import json
import pathlib
import sys

RUNS = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else pathlib.Path(__file__).parent / "runs"
SLICES = ["exact-identifier", "vocabulary-mismatch", "contrast", "fact-lookup", "rationale",
          "superseded"]
COLS = ["ndcg@10", "mrr@10", "hit@1", "hit@5", "hit@10"]


def load(name):
    return json.loads((RUNS / name).read_text())["variants"]


def cells(m):
    return " | ".join(f"{m[c]:.3f}" for c in COLS)


def table(before, after, split, variants):
    print(f"\n### {split}\n")
    print("| variant | rule | nDCG@10 | MRR@10 | hit@1 | hit@5 | hit@10 |")
    print("|---|---|---|---|---|---|---|")
    for v in variants:
        for rule, run in (("before", before), ("after", after)):
            print(f"| `{v}` | {rule} | {cells(run[v]['metrics'][f'split/{split}'])} |")
    print(f"\nnDCG@10 by query family (n), {split}:\n")
    print("| variant | rule | " + " | ".join(SLICES) + " |")
    print("|---|---|" + "---|" * len(SLICES))
    for v in variants:
        for rule, run in (("before", before), ("after", after)):
            m = run[v]["metrics"]
            row = []
            for f in SLICES:
                a = m.get(f"{split}/family/{f}")
                row.append(f"{a['ndcg@10']:.3f} ({a['n']})" if a else "-")
            print(f"| `{v}` | {rule} | " + " | ".join(row) + " |")


def no_answer(before, after, split, variants):
    print(f"\nTop score of answerable against no-answer queries, {split}:\n")
    print("| variant | rule | median top score, answerable | no-answer | no-answer AUC | "
          "no-answer past gate |")
    print("|---|---|---|---|---|---|")
    for v in variants:
        for rule, run in (("before", before), ("after", after)):
            na = run[v]["no_answer"][split]
            print(f"| `{v}` | {rule} | {na['median_top1_answerable']:.3f} | "
                  f"{na['median_top1_no_answer']:.3f} | {na['auc_top1']:.3f} | "
                  f"{na['gate_pass_no_answer']:.3f} |")


def answerable(run, split):
    return run["keyword"]["metrics"][f"split/{split}"]["n"]


def keyword_tail(before, after, split, dev=None):
    """`dev` is the (before, after) pair of dev runs: a held-out run reports the
    zero-score hits over both splits, so the dev part is taken out of it."""
    print(f"\n`keyword`, {split}: the ten hits against the hits the keyword leg scored\n")
    print("| rule | hits | nDCG@10 | MRR@10 | hit@1 | hit@5 | hit@10 | zero-score hits in the top 10 |")
    print("|---|---|---|---|---|---|---|---|")
    for i, (rule, run) in enumerate((("before", before), ("after", after))):
        k = run["keyword"]
        zero = k["zero_score_hits_in_top_10"]
        if dev:
            n_dev, n = answerable(run, "dev"), answerable(run, split)
            zero_dev = dev[i]["keyword"]["zero_score_hits_in_top_10"]
            zero = (zero * (n_dev + n) - zero_dev * n_dev) / n
        print(f"| {rule} | all ten | {cells(k['metrics'][f'split/{split}'])} | {zero:.2f} |")
        print(f"| {rule} | scored only | {cells(k['metrics_scored_only'][f'split/{split}'])} | |")


VARIANTS = ["max", "rrf", "keyword"]
table(load("before-dev.json"), load("after-dev.json"), "dev", VARIANTS)
no_answer(load("before-dev.json"), load("after-dev.json"), "dev", ["max", "rrf"])
keyword_tail(load("before-dev.json"), load("after-dev.json"), "dev")
table(load("before-confirm.json"), load("after-confirm.json"), "held_out", VARIANTS)
no_answer(load("before-confirm.json"), load("after-confirm.json"), "held_out", ["max", "rrf"])
keyword_tail(load("before-confirm.json"), load("after-confirm.json"), "held_out",
             dev=(load("before-dev.json"), load("after-dev.json")))

final, before_k = load("final-dev.json"), load("before-dev-k.json")
print("\n### dev: `k` under `rrf`\n")
print("| variant | rule | nDCG@10 | MRR@10 | hit@1 | hit@5 | hit@10 |")
print("|---|---|---|---|---|---|---|")
for v in ["rrf:k=1", "rrf:k=2", "rrf", "rrf:k=5", "rrf:k=10"]:
    print(f"| `{v}` | before | {cells(before_k[v]['metrics']['split/dev'])} |")
    print(f"| `{v}` | after | {cells(final[v]['metrics']['split/dev'])} |")

guard = json.loads((RUNS / "guard-pairs.json").read_text())
print("\n### The identifier guard on the labelled pairs\n")
print("| label | pairs | passed the guard, before | after | would merge at 0.85, before | after |")
print("|---|---|---|---|---|---|")
for label, r in guard["by_label"].items():
    print(f"| {label} | {r['pairs']} | {r['same_before']} | {r['same_after']} | "
          f"{r['merge_before']} | {r['merge_after']} |")
print("\nPairs whose answer changed:\n")
print("| pair | label | family | split | cosine | before | after |")
print("|---|---|---|---|---|---|---|")
for p in guard["changed"]:
    print(f"| `{p['id']}` | {p['label']} | {p['family']} | {p['split']} | {p['cosine']:.4f} | "
          f"{'same' if p['same_before'] else 'differ'} | {'same' if p['same_after'] else 'differ'} |")
