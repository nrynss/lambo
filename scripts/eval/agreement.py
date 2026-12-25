#!/usr/bin/env python3
"""#190: how far two labellers of the blind slice agree.

Each labeller names, per question, the concepts that answer it (grade 2) and
the concepts that help (grade 1). A question's class follows from that and
from nothing else: any grade 2 is `answerable`, no concept at all is
`no_answer`, grade 1 only is `partial` (fixtures/eval/blind/PROTOCOL.md).

    python3 scripts/eval/agreement.py --queries queries.json \
        --a labels-a.json --b labels-b.json --out agreement.json

`queries.json` is a list of `{id, group, side, ...}`. A label file is
`{"labeller": ..., "labels": [{"query": id, "answers": [concept ids],
"helps": [concept ids]}]}` with one entry per question. Two empty lists
say that no concept answers or helps; a missing list is an error, not a
no-answer. The report is given for each side and for all questions:

- the table of classes, labeller A by labeller B;
- raw agreement: the share of questions both put in the same class;
- agreement per class: 2 x (both chose it) / (A chose it + B chose it). Read
  it beside kappa, which misleads when one class holds most questions;
- Cohen's kappa over the three classes;
- for questions both call answerable, how far the grade-2 sets overlap: the
  mean of |both| / |either|, the share with the same set, and the share with
  no concept in common;
- a 95% interval for each of these, from resampling whole groups with
  replacement, since questions about one subject are not independent;
- every dispute: a question the two put in different classes.

Agreement shows that the instructions can be followed the same way twice.
It does not show that the labels are right.
"""
from __future__ import annotations

import argparse
from fractions import Fraction
import json
import random
import sys

CLASSES = ("answerable", "no_answer", "partial")


def is_label(row: dict) -> bool:
    """Whether `row` gives both grades, each as a list of concept ids."""
    return all(isinstance(row.get(k), list) and all(isinstance(c, str) for c in row[k]) for k in ("answers", "helps"))


def class_of(answers: list, helps: list) -> str:
    if answers:
        return "answerable"
    return "partial" if helps else "no_answer"


def table(pairs: list[tuple[str, str]]) -> dict[str, dict[str, int]]:
    """Counts of (A's class, B's class)."""
    t = {a: {b: 0 for b in CLASSES} for a in CLASSES}
    for a, b in pairs:
        t[a][b] += 1
    return t


def raw_agreement(pairs: list[tuple[str, str]]) -> float | None:
    return sum(a == b for a, b in pairs) / len(pairs) if pairs else None


def class_agreement(pairs: list[tuple[str, str]], c: str) -> float | None:
    """2 x both / (A's count + B's count); None when neither used the class."""
    both = sum(a == c and b == c for a, b in pairs)
    used = sum(a == c for a, _ in pairs) + sum(b == c for _, b in pairs)
    return 2 * both / used if used else None


def kappa(pairs: list[tuple[str, str]]) -> float | None:
    """Cohen's kappa; None when chance agreement is 1 (both use one class)."""
    n = len(pairs)
    if not n:
        return None
    po = sum(a == b for a, b in pairs) / n
    pe = sum(sum(a == c for a, _ in pairs) * sum(b == c for _, b in pairs) for c in CLASSES) / (n * n)
    return (po - pe) / (1 - pe) if pe < 1 else None


def exact_kappa(pairs: list[tuple[str, str]]) -> Fraction | None:
    """`kappa` as a fraction, for a comparison with a limit: the float of a
    kappa of exactly 3/5 can be 0.5999999999999999."""
    n = len(pairs)
    agreed = sum(a == b for a, b in pairs)
    chance = sum(sum(a == c for a, _ in pairs) * sum(b == c for _, b in pairs) for c in CLASSES)
    return Fraction(agreed * n - chance, n * n - chance) if chance < n * n else None


def overlap(sets: list[tuple[frozenset, frozenset]]) -> dict[str, float | None]:
    """Over questions both call answerable: grade-2 sets of A and of B."""
    if not sets:
        return {"mean_jaccard": None, "same_set": None, "disjoint": None}
    n = len(sets)
    return {"mean_jaccard": sum(len(a & b) / len(a | b) for a, b in sets) / n,
            "same_set": sum(a == b for a, b in sets) / n,
            "disjoint": sum(not (a & b) for a, b in sets) / n}


def measures(items: list[dict]) -> dict[str, float | None]:
    pairs = [(i["a"], i["b"]) for i in items]
    both = [(i["a_answers"], i["b_answers"]) for i in items if i["a"] == i["b"] == "answerable"]
    out = {"raw_agreement": raw_agreement(pairs), "kappa": kappa(pairs)}
    for c in CLASSES:
        out[f"agreement_{c}"] = class_agreement(pairs, c)
    out.update({f"answers_{k}": v for k, v in overlap(both).items()})
    return out


def percentile(sorted_values: list[float], q: float) -> float:
    """Linear interpolation between the two nearest ranks."""
    pos = q * (len(sorted_values) - 1)
    lo = int(pos)
    hi = min(lo + 1, len(sorted_values) - 1)
    return sorted_values[lo] + (sorted_values[hi] - sorted_values[lo]) * (pos - lo)


def intervals(items: list[dict], resamples: int, seed: int) -> dict[str, list[float] | None]:
    """95% percentile intervals from resampling groups with replacement. A
    resample in which a measure is undefined is left out of that measure."""
    by_group: dict[str, list[dict]] = {}
    for i in items:
        by_group.setdefault(i["group"], []).append(i)
    groups = sorted(by_group)
    rng = random.Random(seed)
    draws: dict[str, list[float]] = {}
    for _ in range(resamples):
        sample = [i for g in rng.choices(groups, k=len(groups)) for i in by_group[g]]
        for k, v in measures(sample).items():
            if v is not None:
                draws.setdefault(k, []).append(v)
    out = {}
    for k in measures(items):
        vals = sorted(draws.get(k, []))
        out[k] = [percentile(vals, 0.025), percentile(vals, 0.975)] if vals else None
    return out


def join(queries: list[dict], a: dict, b: dict) -> list[dict]:
    """One item per question, refusing a question either labeller missed, a
    label for an unknown question, a label without its two lists, a repeat, or
    a concept named twice."""
    known = {q["id"]: q for q in queries}
    if len(known) != len(queries):
        raise ValueError("queries.json repeats an id")
    sides = []
    for name, f in (("a", a), ("b", b)):
        got: dict[str, tuple[frozenset, frozenset]] = {}
        for row in f["labels"]:
            q = row["query"]
            if q not in known:
                raise ValueError(f"labels {name}: unknown question {q}")
            if not is_label(row):
                raise ValueError(f"labels {name}: question {q} needs `answers` and `helps`, each a list of concept ids")
            answers, helps = row["answers"], row["helps"]
            if q in got:
                raise ValueError(f"labels {name}: question {q} is labelled twice")
            if len(set(answers) | set(helps)) != len(answers) + len(helps):
                raise ValueError(f"labels {name}: question {q} names a concept twice")
            got[q] = (frozenset(answers), frozenset(helps))
        missing = sorted(set(known) - set(got))
        if missing:
            raise ValueError(f"labels {name}: no label for {', '.join(missing[:5])}"
                             + (f" and {len(missing) - 5} more" if len(missing) > 5 else ""))
        sides.append(got)
    return [{"id": q["id"], "group": q["group"], "side": q["side"],
             "a": class_of(*sides[0][q["id"]]), "b": class_of(*sides[1][q["id"]]),
             "a_answers": sides[0][q["id"]][0], "b_answers": sides[1][q["id"]][0],
             "a_helps": sides[0][q["id"]][1], "b_helps": sides[1][q["id"]][1]} for q in queries]


def report(items: list[dict], resamples: int, seed: int) -> dict:
    pairs = [(i["a"], i["b"]) for i in items]
    return {"questions": len(items), "groups": len({i["group"] for i in items}),
            "table_a_by_b": table(pairs),
            "agreed": {c: sum(a == b == c for a, b in pairs) for c in CLASSES},
            "measures": measures(items),
            "intervals_95": intervals(items, resamples, seed) if items else None,
            "disputes": [{"id": i["id"], "group": i["group"], "a": i["a"], "b": i["b"],
                          "a_answers": sorted(i["a_answers"]), "b_answers": sorted(i["b_answers"]),
                          "a_helps": sorted(i["a_helps"]), "b_helps": sorted(i["b_helps"])}
                         for i in items if i["a"] != i["b"]],
            "answer_set_differences": [{"id": i["id"], "group": i["group"],
                                        "a_answers": sorted(i["a_answers"]),
                                        "b_answers": sorted(i["b_answers"])}
                                       for i in items
                                       if i["a"] == i["b"] == "answerable" and i["a_answers"] != i["b_answers"]]}


def agreement(queries: list[dict], a: dict, b: dict, resamples: int = 2000, seed: int = 190) -> dict:
    items = join(queries, a, b)
    sides = sorted({i["side"] for i in items})
    return {"labellers": {"a": a.get("labeller"), "b": b.get("labeller")},
            "resamples": resamples, "seed": seed,
            "sides": {s: report([i for i in items if i["side"] == s], resamples, seed) for s in sides},
            "all": report(items, resamples, seed)}


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--queries", required=True)
    ap.add_argument("--a", required=True)
    ap.add_argument("--b", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--resamples", type=int, default=2000)
    ap.add_argument("--seed", type=int, default=190)
    a = ap.parse_args(argv)

    def load(path):
        with open(path, encoding="utf-8") as f:
            return json.load(f)

    try:
        out = agreement(load(a.queries), load(a.a), load(a.b), a.resamples, a.seed)
    except ValueError as e:
        print(e, file=sys.stderr)
        return 2
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(out, f, indent=1, ensure_ascii=False)
        f.write("\n")
    for name, r in [*out["sides"].items(), ("all", out["all"])]:
        m, ci = r["measures"], r["intervals_95"] or {}
        fmt = lambda k: "n/a" if m[k] is None else (  # noqa: E731
            f"{m[k]:.3f}" + (f" [{ci[k][0]:.3f}, {ci[k][1]:.3f}]" if ci.get(k) else ""))
        print(f"{name}: {r['questions']} questions in {r['groups']} groups; raw {fmt('raw_agreement')}; "
              f"kappa {fmt('kappa')}; no_answer {fmt('agreement_no_answer')}; "
              f"answerable {fmt('agreement_answerable')}; agreed no_answer {r['agreed']['no_answer']}; "
              f"{len(r['disputes'])} disputes")
    return 0


if __name__ == "__main__":
    sys.exit(main())
