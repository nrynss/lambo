#!/usr/bin/env python3
"""#190: the mechanical steps of the blind slice, after the corpus.

The person who runs this also works on the engine, so it never prints a
question, a concept or a label: only counts. Texts go to files, and the files
for the labellers go to a work folder outside the repository.

    W=/some/folder/outside/the/repository

    # 1. The writers' files into a pool, with batches, removals and ids.
    python3 scripts/eval/assemble_blind.py questions --work $W \
        --tasks tasks.json --writers w1.json w2.json w3.json

    # 2. One sheet per labeller for the next batch (1, then 2, ...).
    python3 scripts/eval/assemble_blind.py sheets --work $W --batch 1
    #    Each labeller reads $W/batch-1/sheet-a.json (or -b) and writes
    #    $W/batch-1/labels-a.json (or -b).

    # 3. After each batch: has the stop rule fired?
    python3 scripts/eval/assemble_blind.py status --work $W

    # 4. At the stop: the committed files and the manifest.
    python3 scripts/eval/assemble_blind.py freeze --work $W \
        --writer-model <id> --family Claude \
        --standing-context "AGENTS.md of this repository" "the operator's agent rules" \
        --note "anything about how the sessions were run that a reader must know"
    python3 scripts/eval/check_blind.py

    # 5. The owner's audit (PROTOCOL.md section 10): 20 agreed questions of
    #    each class, drawn with the seed, without the model labels.
    python3 scripts/eval/assemble_blind.py audit-sheet --work $W
    #    The owner fills `answers` and `helps` of every row of
    #    $W/audit/sheet.json (two empty lists mean "no answer"), then:
    python3 scripts/eval/assemble_blind.py audit-score --work $W
    #    which writes $W/audit/result.json. The sheet stays out of the repository.

A writer file is a list of `{"group", "issue", "questions": [eight texts]}`,
or `{"writer": model id, "tasks": that list}`. Each task of the sheet must be
in exactly one writer file. Every rule here is PROTOCOL.md's: batch `b` is
every question numbered `b`; a question with private text is removed; of two
questions with the same text after trimming and lower-casing, the one in the
lower batch, then the lower issue number, is kept; orders are drawn with the
seed; kinds follow from the two labels; labelling stops after the first batch
at which both sides hold 100 agreed no-answer questions.
"""
from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import random
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import agreement  # noqa: E402
import check_blind as cb  # noqa: E402

PER_TASK = cb.BATCHES
TARGET = cb.TARGET
PROTOCOL_REVISION = 4
SLOTS = ("a", "b")


class Problem(Exception):
    """A fault in the input, worded without any question or label text."""


def load(path: Path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def dump(path: Path, value) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")


def build_pool(writers: list, tasks: dict, groups: list[dict]) -> dict:
    """Every usable question of every batch, with a work id."""
    side = {g["id"]: g["side"] for g in groups}
    on_sheet = {(t["group"], t["issue"]) for t in tasks["tasks"]}
    seen: dict[tuple, int] = {}
    models, rows = [], []
    for n, w in enumerate(writers, 1):
        if isinstance(w, dict):
            if w.get("writer"):
                models.append(w["writer"])
            w = w.get("tasks")
        if not isinstance(w, list):
            raise Problem(f"writer file {n}: not a list of tasks")
        for r in w:
            key = (r.get("group"), r.get("issue")) if isinstance(r, dict) else (None, None)
            if key not in on_sheet:
                raise Problem(f"writer file {n}: a task that is not on the sheet (issue {key[1]!r})")
            if key in seen:
                raise Problem(f"issue {key[1]} is in writer files {seen[key]} and {n}")
            qs = r.get("questions")
            if not (isinstance(qs, list) and len(qs) == PER_TASK
                    and all(isinstance(q, str) and q.strip() for q in qs)):
                raise Problem(f"writer file {n}: issue {key[1]} does not have {PER_TASK} questions")
            seen[key] = n
            rows += [(b, key[1], key[0], q.strip()) for b, q in enumerate(qs, 1)]
    missing = sorted(i for _, i in on_sheet - set(seen))
    if missing:
        raise Problem(f"{len(missing)} tasks have no questions (the first is issue {missing[0]})")
    kept, texts, removed = [], set(), {"private": 0, "repeated": 0}
    for batch, issue, group, text in sorted(rows):
        if cb.private(text):
            removed["private"] += 1
        elif cb.norm(text) in texts:
            removed["repeated"] += 1
        else:
            texts.add(cb.norm(text))
            kept.append({"group": group, "side": side[group], "issue": issue, "batch": batch, "query": text})
    ids = cb.ordered_ids(sorted(q["query"] for q in kept), "w", 4)
    for q in kept:
        q["id"] = ids[q["query"]]
    return {"seed": cb.SEED, "writers": sorted(set(models)), "written": len(rows), "removed": removed,
            "questions": sorted(kept, key=lambda q: q["id"])}


def labeller_text(protocol: str) -> str:
    """Sections 6 and 7 of PROTOCOL.md, which a labeller works from."""
    start, end = protocol.index("## 6. For the labeller"), protocol.index("## 8. ")
    return protocol[start:end].strip()


def sheet(pool: dict, corpus: list[dict], batch: int, slot: str, instructions: str) -> dict:
    """Ids and texts only, each list in the slot's own seeded order."""
    concepts = sorted(corpus, key=lambda c: c["id"])
    random.Random(f"{cb.SEED}:{slot}:corpus").shuffle(concepts)
    questions = sorted((q for q in pool["questions"] if q["batch"] == batch), key=lambda q: q["id"])
    random.Random(f"{cb.SEED}:{slot}:questions").shuffle(questions)
    return {"instructions": instructions,
            "return": {"labeller": "your exact model id",
                       "labels": [{"query": "a question id", "answers": ["concept ids"], "helps": ["concept ids"]}]},
            "corpus": [{"id": c["id"], "text": c["text"]} for c in concepts],
            "questions": [{"id": q["id"], "query": q["query"]} for q in questions]}


def read_labels(work: Path, pool: dict, corpus: list[dict]) -> tuple[int, dict, dict]:
    """(batches labelled by both, labeller ids, slot -> question id -> row),
    over batches 1, 2, ... while both label files are there."""
    known = {c["id"] for c in corpus}
    models: dict[str, str] = {}
    rows: dict[str, dict] = {s: {} for s in SLOTS}
    done = 0
    for batch in range(1, PER_TASK + 1):
        paths = {s: work / f"batch-{batch}" / f"labels-{s}.json" for s in SLOTS}
        if not all(p.exists() for p in paths.values()):
            later = [b for b in range(batch + 1, PER_TASK + 1)
                     if any((work / f"batch-{b}" / f"labels-{s}.json").exists() for s in SLOTS)]
            if any(p.exists() for p in paths.values()) or later:
                raise Problem(f"batch {batch} lacks a label file, though it or a later batch has one")
            break
        want = {q["id"] for q in pool["questions"] if q["batch"] == batch}
        for s, p in paths.items():
            f = load(p)
            where = f"batch {batch}, labeller {s}"
            if not isinstance(f, dict) or not f.get("labeller") or not isinstance(f.get("labels"), list):
                raise Problem(f"{where}: needs a labeller id and a list of labels")
            if models.setdefault(s, f["labeller"]) != f["labeller"]:
                raise Problem(f"{where}: the labeller's model changed between batches")
            got = {}
            for r in f["labels"]:
                if not (isinstance(r, dict) and set(r) == {"query", "answers", "helps"}
                        and isinstance(r["answers"], list) and isinstance(r["helps"], list)):
                    raise Problem(f"{where}: an entry is not {{query, answers, helps}}")
                named = r["answers"] + r["helps"]
                if r["query"] in got or len(set(named)) != len(named) or not set(named) <= known:
                    raise Problem(f"{where}: a question labelled twice, a concept named twice, or an unknown concept")
                got[r["query"]] = {"query": r["query"], "answers": sorted(r["answers"]), "helps": sorted(r["helps"])}
            if set(got) != want:
                raise Problem(f"{where}: {len(want - set(got))} questions without a label, "
                              f"{len(set(got) - want)} labels for questions not in the batch")
            rows[s].update(got)
        done = batch
    if done and models["a"] == models["b"]:
        raise Problem("the two labellers must be two different models")
    return done, models, rows


def progress(pool: dict, corpus: list[dict], done: int, rows: dict, target: int = TARGET) -> dict:
    """Kinds, and after each labelled batch: the agreed no-answer count per
    side and kappa on the calibration side. `stop` is the first batch at
    which both sides reach `target`."""
    side_of = {c["id"]: c["side"] for c in corpus}
    kinds = {q["id"]: cb.kind_of(q, rows["a"][q["id"]], rows["b"][q["id"]], side_of)
             for q in pool["questions"] if q["batch"] <= done}
    after, stop = [], None
    for batch in range(1, done + 1):
        qs = [q for q in pool["questions"] if q["batch"] <= batch]
        count = {s: sum(q["side"] == s and kinds[q["id"]] == "no_answer" for q in qs) for s in sorted(cb.SIDES)}
        after.append({"batch": batch, "questions": len(qs), "agreed_no_answer": count,
                      "calibration_kappa": cb.calibration_kappa(qs, rows["a"], rows["b"], batch)})
        if stop is None and all(n >= target for n in count.values()):
            stop = batch
    return {"kinds": kinds, "after": after, "stop": stop}


def verdict(done: int, prog: dict) -> tuple[str, int]:
    """(what to do, how many batches the slice keeps)."""
    keep = prog["stop"] or done
    low = [a["batch"] for a in prog["after"][:keep]
           if a["calibration_kappa"] is not None and a["calibration_kappa"] < cb.KAPPA_FLOOR]
    if low:
        return (f"kappa on the calibration side is below {float(cb.KAPPA_FLOOR)} after batch {low[0]}: the protocol "
                "asks for revised instructions, not a freeze"), keep
    if prog["stop"]:
        return f"stop: both sides reached the count after batch {prog['stop']}; freeze", keep
    if done == PER_TASK:
        return "all batches are labelled and a side is short; freeze, and the manifest will say so", keep
    return f"label batch {done + 1}", keep


def frozen(pool: dict, corpus: list[dict], models: dict, rows: dict, prog: dict, keep: int) -> tuple:
    """(queries, labels a, labels b) for the kept batches, under final ids."""
    qs = [q for q in pool["questions"] if q["batch"] <= keep]
    final = cb.ordered_ids(sorted(q["query"] for q in qs), "bq", 4)
    queries = sorted(({"id": final[q["query"]], "group": q["group"], "side": q["side"], "issue": q["issue"],
                       "batch": q["batch"], "query": q["query"], "kind": prog["kinds"][q["id"]]} for q in qs),
                     key=lambda q: q["id"])
    new = {q["id"]: final[q["query"]] for q in qs}
    labels = [{"labeller": models[s],
               "labels": sorted((dict(rows[s][old], query=new[old]) for old in new), key=lambda r: r["query"])}
              for s in SLOTS]
    return queries, labels[0], labels[1]


def freeze(blind: Path, pool: dict, corpus, models, rows, prog, keep, writer: str, family: str,
           standing: list[str], date: str, notes: list[str] = (), target: int = TARGET) -> dict:
    queries, a, b = frozen(pool, corpus, models, rows, prog, keep)
    dump(blind / "queries.json", queries)
    dump(blind / "labels-a.json", a)
    dump(blind / "labels-b.json", b)
    dump(blind / "agreement.json", agreement.agreement(queries, a, b))
    counts = cb.kind_counts(queries)
    manifest = {
        "protocol_revision": PROTOCOL_REVISION, "seed": cb.SEED, "dates": {"frozen": date},
        "labellers": {s: {"model": models[s], "family": family} for s in SLOTS},
        "writer": {"model": writer},
        "sessions": {"standing_context": standing, "notes": list(notes)},
        "audit": cb.NOT_AUDITED,
        "batches_labelled": keep, "questions": len(queries), "removed_before_labelling": pool["removed"],
        "counts": counts,
        "short_sides": [s for s in sorted(cb.SIDES) if counts[s]["no_answer"] < target],
        "sha256": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(blind.iterdir())
                   if p.is_file() and p.name not in ("manifest.json", "reads.md")}}
    dump(blind / "manifest.json", manifest)
    return manifest


AUDIT_PER_CLASS = 20
AUDIT_CLASSES = ("answerable", "no_answer")


def audit_draw(queries: list[dict], per_class: int = AUDIT_PER_CLASS) -> list[str]:
    """The ids of `per_class` agreed questions of each class, drawn with the
    seed, in a seeded order."""
    drawn = []
    for cls in AUDIT_CLASSES:
        ids = sorted(q["id"] for q in queries if q["kind"] == cls)
        if len(ids) < per_class:
            raise Problem(f"only {len(ids)} agreed {cls} questions, {per_class} are needed")
        drawn += random.Random(f"{cb.SEED}:audit:{cls}").sample(ids, per_class)
    random.Random(f"{cb.SEED}:audit:order").shuffle(drawn)
    return drawn


def audit_sheet(queries: list[dict], corpus: list[dict], instructions: str, per_class: int = AUDIT_PER_CLASS) -> dict:
    """The drawn questions with the corpus and without any model label."""
    drawn = audit_draw(queries, per_class)
    text = {q["id"]: q["query"] for q in queries}
    concepts = sorted(corpus, key=lambda c: c["id"])
    random.Random(f"{cb.SEED}:audit:corpus").shuffle(concepts)
    return {"instructions": instructions,
            "how_to_fill": "For every question set `answers` and `helps` to lists of concept ids. Two empty "
                           "lists mean no concept answers or helps. Leave nothing as null.",
            "corpus": [{"id": c["id"], "text": c["text"]} for c in concepts],
            "questions": [{"id": i, "query": text[i], "answers": None, "helps": None} for i in drawn]}


def wilson(errors: int, n: int) -> list[float] | None:
    """The 95% Wilson interval of errors / n."""
    if not n:
        return None
    z, p = 1.959964, errors / n
    mid, half = p + z * z / (2 * n), z * ((p * (1 - p) + z * z / (4 * n)) / n) ** 0.5
    return [max(0.0, (mid - half) / (1 + z * z / n)), min(1.0, (mid + half) / (1 + z * z / n))]


def audit_score(filled: dict, queries: list[dict], corpus: list[dict], per_class: int = AUDIT_PER_CLASS) -> dict:
    """The owner's class of each audited question against the agreed one. The
    sheet must hold the questions that were drawn, each once and no other: an
    error rate over a part of them is not that of the sample."""
    kind = {q["id"]: q["kind"] for q in queries}
    known = {c["id"] for c in corpus}
    rows = filled.get("questions", [])
    drawn = set(audit_draw(queries, per_class))
    found = drawn & {r.get("id") for r in rows}
    if len(found) != len(drawn) or len(rows) != len(drawn):
        raise Problem(f"{len(drawn) - len(found)} of the {len(drawn)} drawn questions are missing and "
                      f"{len(rows) - len(found)} rows are not of the draw or are repeats: score the whole sheet "
                      "that audit-sheet wrote")
    blank = sum(not (isinstance(r.get("answers"), list) and isinstance(r.get("helps"), list)) for r in rows)
    if blank:
        raise Problem(f"{blank} of {len(rows)} questions are not filled in")
    if any(not set(r["answers"] + r["helps"]) <= known for r in rows):
        raise Problem("the sheet names a concept that is not in the corpus")
    out = {"audited": len(rows), "classes": {}, "wrong": []}
    for cls in AUDIT_CLASSES:
        mine = [(r["id"], agreement.class_of(r["answers"], r["helps"])) for r in rows if kind[r["id"]] == cls]
        wrong = [(i, c) for i, c in mine if c != cls]
        out["classes"][cls] = {"audited": len(mine), "wrong": len(wrong),
                               "error_rate": len(wrong) / len(mine) if mine else None,
                               "interval_95": wilson(len(wrong), len(mine))}
        out["wrong"] += [{"id": i, "agreed": cls, "owner": c} for i, c in wrong]
    total = sum(c["wrong"] for c in out["classes"].values())
    out["error_rate"] = total / len(rows) if rows else None
    out["interval_95"] = wilson(total, len(rows))
    return out


def main(argv: list[str] | None = None, target: int = TARGET, per_class: int = AUDIT_PER_CLASS) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("step", choices=["questions", "sheets", "status", "freeze", "audit-sheet", "audit-score"])
    ap.add_argument("--work", type=Path, required=True, help="a folder outside the repository")
    ap.add_argument("--root", type=Path, default=cb.ROOT)
    ap.add_argument("--tasks", type=Path)
    ap.add_argument("--writers", type=Path, nargs="+")
    ap.add_argument("--batch", type=int)
    ap.add_argument("--writer-model")
    ap.add_argument("--family")
    ap.add_argument("--standing-context", nargs="*")
    ap.add_argument("--note", action="append", default=[], help="a fact about the sessions, for the manifest")
    ap.add_argument("--date", default=datetime.date.today().isoformat())
    a = ap.parse_args(argv)
    root, work = a.root.resolve(), a.work.resolve()
    blind = root / "fixtures/eval/blind"
    if work == root or root in work.parents:
        ap.error("--work must be outside the repository")
    try:
        groups, corpus = load(blind / "groups.json"), load(blind / "corpus.json")
        if a.step == "questions":
            if not a.tasks or not a.writers:
                ap.error("questions needs --tasks and --writers")
            pool = build_pool([load(p) for p in a.writers], load(a.tasks), groups)
            dump(work / "pool.json", pool)
            per = {b: sum(q["batch"] == b for q in pool["questions"]) for b in range(1, PER_TASK + 1)}
            print(f"{pool['written']} questions written; removed {pool['removed']['private']} with private text "
                  f"and {pool['removed']['repeated']} repeats; {len(pool['questions'])} in the pool; per batch "
                  + ", ".join(str(per[b]) for b in sorted(per)))
            return 0
        if a.step.startswith("audit"):
            queries = load(blind / "queries.json")
            if a.step == "audit-sheet":
                text = labeller_text((blind / "PROTOCOL.md").read_text(encoding="utf-8"))
                made = audit_sheet(queries, corpus, text, per_class)
                dump(work / "audit" / "sheet.json", made)
                print(f"audit sheet: {len(made['questions'])} questions and {len(corpus)} concepts in "
                      f"{work / 'audit' / 'sheet.json'}")
                return 0
            result = audit_score(load(work / "audit" / "sheet.json"), queries, corpus, per_class)
            dump(work / "audit" / "result.json", result)
            print(f"audit: {result['audited']} questions; "
                  + "; ".join(f"{c}: {v['wrong']} of {v['audited']} wrong" for c, v in result["classes"].items())
                  + f"; result in {work / 'audit' / 'result.json'}")
            return 0
        pool = load(work / "pool.json")
        if a.step == "sheets":
            if not a.batch or not 1 <= a.batch <= PER_TASK:
                ap.error(f"sheets needs --batch 1 to {PER_TASK}")
            text = labeller_text((blind / "PROTOCOL.md").read_text(encoding="utf-8"))
            for s in SLOTS:
                dump(work / f"batch-{a.batch}" / f"sheet-{s}.json", sheet(pool, corpus, a.batch, s, text))
            n = sum(q["batch"] == a.batch for q in pool["questions"])
            print(f"batch {a.batch}: two sheets of {n} questions and {len(corpus)} concepts in "
                  f"{work / f'batch-{a.batch}'}")
            return 0
        done, models, rows = read_labels(work, pool, corpus)
        prog = progress(pool, corpus, done, rows, target)
        todo, keep = verdict(done, prog)
        for x in prog["after"]:
            k = x["calibration_kappa"]
            print(f"after batch {x['batch']}: {x['questions']} questions; agreed no-answer "
                  + ", ".join(f"{s} {n}" for s, n in x["agreed_no_answer"].items())
                  + f"; calibration kappa {'n/a' if k is None else format(float(k), '.3f')}")
        if a.step == "status":
            print(f"{done} batches labelled. {todo}")
            return 0
        if not todo.startswith(("stop", "all batches")):
            raise Problem(f"not ready to freeze: {todo}")
        if not a.writer_model or not a.family or a.standing_context is None:
            ap.error("freeze needs --writer-model, --family and --standing-context (which may be empty)")
        if done > keep:
            print(f"batches {keep + 1} to {done} were labelled after the stop and are left out")
        m = freeze(blind, pool, corpus, models, rows, prog, keep, a.writer_model, a.family,
                   a.standing_context, a.date, a.note, target)
        bad, ran = cb.check(blind, root, target=target)
        print(f"frozen: {m['questions']} questions in {keep} batches; short sides {m['short_sides'] or 'none'}; "
              f"check_blind ({', '.join(ran)}): {len(bad)} problems")
        return 1 if bad else 0
    except Problem as e:
        print(e, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
