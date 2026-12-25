#!/usr/bin/env python3
"""#190: check the blind slice in fixtures/eval/blind against its protocol.

    python3 scripts/eval/check_blind.py

It checks the files that exist, so it can run after each step of
PROTOCOL.md: the groups and the corpus; then the questions; then the labels
and the manifest. Each check names the fault it is there to catch.

- `groups.json`: the side and the corpus verdict of every group follow from
  the seed and the group's id; an issue or pull request is in one group only.
- `corpus.json`: the fields; ids in the order the protocol gives; every
  concept on its group's side and in a group the hash put in the corpus; a
  source of that group, dated after 2026-10-27; nothing that has the form of
  a home path, an address, a key or a handle; no text shared with the v0 set.
- `queries.json`: the fields; every question on its group's side, so no
  group is on both sides; no repeated question; no task with two questions in
  one batch; the same search for private forms; no text shared with v0.
- `labels-a.json`, `labels-b.json`: one entry for every question from each
  labeller, with its two lists, naming known concepts; two different labeller
  ids; every `kind` in `queries.json` is what the labels give, never a typed
  one; kappa on the calibration side not below 0.6 after any batch.
- `agreement.json`: every number and every dispute is what the questions and
  the two label files give, computed again here.
- `manifest.json`, which must be there once labels are: the seed, the
  labeller ids, what the sessions' standing context held, and the SHA-256 of
  every file; the counts, the number of questions and the number of batches
  are those of the questions; no more questions missing from a batch than the
  manifest says were removed. The stop rule: the last batch is the first after
  which both sides have 100 agreed no-answer questions, or it is batch 8 and
  the manifest says which side is short.

It cannot tell whether a text names a person, an employer or a machine: a name
has no form to search for. Nor can it check what the files do not hold: the
order in which the work was done, what a session read, which of a task's
questions came first, the questions removed before labelling, or that no score
was computed. The writer's model id and the labellers' family are only what the
manifest says: an invented one passes.
"""
from __future__ import annotations

import argparse
from fractions import Fraction
import hashlib
import json
import math
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import agreement  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
SEED = "lambo-190-blind-v1"
AFTER = "2026-10-27"
MAX_CONTENT_BYTES = 16_384  # src/surface/limits.rs
KINDS = {"decision", "constraint", "observation", "action"}
QUERY_KINDS = {"answerable", "no_answer", "partial", "disputed", "cross_side"}
SIDES = {"calibration", "evaluation"}
BATCHES = 8
TARGET = 100  # agreed no-answer questions a side needs (PROTOCOL.md section 8)
KAPPA_FLOOR = Fraction(3, 5)  # on the calibration side, after every batch (section 9)
# What the manifest says of the audit while no file of the slice holds one.
NOT_AUDITED = "model labels, not audited"
REPO_URL = re.compile(r"^https://github\.com/nrynss/lambo/(pull|issues)/(\d+)$")
# tests/eval_set.rs, `nothing_private_or_secret`, plus what the protocol adds.
MARKERS = ["/Users/", "/home/", "C:\\Users", "PRIVATE KEY", "ghp_", "gho_", "github_pat_", "xoxb-",
           "xoxp-", "AKIA", "AIza", "sk-ant-", "sk-proj-", "Bearer ", "password=", "[REDACTED",
           "~/", "/private/", "/tmp/", "/var/folders/"]
SPLIT = re.compile(r"[\s\"'`()\[\]{}<>,;|:/=]+")
HANDLE = re.compile(r"(?<![\w`.])@[A-Za-z0-9][A-Za-z0-9-]*\b(?!\.md)")


def digest(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def verdict(group: str, seed: str = SEED) -> tuple[str, bool]:
    """(side, in the corpus) of a group id, as PROTOCOL.md section 4."""
    h = digest(f"{seed}:{group}")
    return ("calibration" if int(h[:8], 16) % 2 == 0 else "evaluation"), int(h[8:16], 16) % 2 == 0


def ordered_ids(texts: list[str], prefix: str, width: int, seed: str = SEED) -> dict[str, str]:
    """text -> id, ids given in the order of SHA-256(seed:text)."""
    order = sorted(texts, key=lambda t: digest(f"{seed}:{t}"))
    return {t: f"{prefix}-{n:0{width}d}" for n, t in enumerate(order, 1)}


def norm(text: str) -> str:
    return " ".join(text.lower().split())


def is_ipv4(token: str) -> bool:
    parts = token.split(".")
    return len(parts) == 4 and all(p.isdigit() and len(p) <= 3 for p in parts)


def looks_like_email(token: str) -> bool:
    user, at, host = token.partition("@")
    host = re.sub(r"[^A-Za-z0-9]+$", "", host)
    return bool(at and user and re.fullmatch(r"[A-Za-z0-9._%+-]+", user) and "." in host
                and all(re.fullmatch(r"[A-Za-z0-9-]+", label) for label in host.split(".")))


def private(text: str) -> list[str]:
    """What in `text` looks private: a path, an address, a key, a handle."""
    found = [f"marker {m!r}" for m in MARKERS if m in text]
    for token in SPLIT.split(text):
        t = token.strip(".:")
        if is_ipv4(t) and t not in ("127.0.0.1", "0.0.0.0"):
            found.append(f"IP address {t}")
        if looks_like_email(t):
            found.append(f"address {t}")
    found += [f"handle {h}" for h in HANDLE.findall(text) if not looks_like_email(h)]
    return found


def v0_texts(root: Path) -> set[str]:
    d = root / "fixtures/eval"
    load = lambda n: json.loads((d / n).read_text(encoding="utf-8"))  # noqa: E731
    out = {norm(c["text"]) for c in load("corpus.json")} | {norm(q["query"]) for q in load("queries.json")}
    for p in load("pairs.json"):
        out |= {norm(p["a"]), norm(p["b"])}
    return out


def check_groups(groups: list[dict], seed: str = SEED) -> list[str]:
    bad, seen, ids = [], {}, set()
    for g in groups:
        gid = g.get("id", "?")
        if set(g) != {"id", "issues", "pulls", "side", "corpus", "concepts"}:
            bad.append(f"{gid}: fields {sorted(g)}")
            continue
        if gid in ids:
            bad.append(f"{gid}: repeated group")
        ids.add(gid)
        want = f"issue-{min(g['issues'])}" if g["issues"] else (f"pull-{min(g['pulls'])}" if g["pulls"] else None)
        if gid != want:
            bad.append(f"{gid}: a group is named after its lowest issue, else its lowest pull request ({want})")
        if (g["side"], g["corpus"]) != verdict(gid, seed):
            bad.append(f"{gid}: side and corpus must be {verdict(gid, seed)} by the hash, found "
                       f"{(g['side'], g['corpus'])}")
        if g["concepts"] and not g["corpus"]:
            bad.append(f"{gid}: a held-back group has concepts")
        for kind in ("issues", "pulls"):
            for n in g[kind]:
                if (kind, n) in seen:
                    bad.append(f"{kind[:-1]} {n} is in {seen[(kind, n)]} and in {gid}")
                seen[(kind, n)] = gid
    return bad


def check_corpus(corpus: list[dict], groups: list[dict], v0: set[str], seed: str = SEED) -> list[str]:
    bad = []
    by_id = {g["id"]: g for g in groups}
    fields = {"id", "group", "side", "kind", "text", "source", "source_date"}
    rows = [c for c in corpus if set(c) == fields and isinstance(c["text"], str)]
    bad += [f"{c.get('id', '?')}: fields {sorted(c)}" for c in corpus if c not in rows]
    texts = [c["text"] for c in rows]
    if len(set(texts)) != len(texts):
        bad.append("two concepts have the same text")
    if len({norm(t) for t in texts}) != len(set(texts)):
        bad.append("two concepts differ only in case or spacing")
    want = ordered_ids(sorted(set(texts)), "bc", 3, seed)
    count: dict[str, int] = {}
    for c in rows:
        cid, g = c["id"], by_id.get(c["group"])
        if cid != want[c["text"]]:
            bad.append(f"{cid}: the id for this text is {want[c['text']]}")
        if c["kind"] not in KINDS:
            bad.append(f"{cid}: kind {c['kind']!r}")
        if not c["text"].strip() or len(c["text"].encode("utf-8")) > MAX_CONTENT_BYTES:
            bad.append(f"{cid}: empty or over {MAX_CONTENT_BYTES} bytes")
        bad += [f"{cid}: {p}" for p in private(c["text"])]
        if norm(c["text"]) in v0:
            bad.append(f"{cid}: this text is in the v0 set")
        if not (isinstance(c["source_date"], str) and re.fullmatch(r"\d{4}-\d\d-\d\d", c["source_date"])
                and c["source_date"] > AFTER):
            bad.append(f"{cid}: source_date {c['source_date']!r} is not a date after {AFTER}")
        if g is None:
            bad.append(f"{cid}: unknown group {c['group']}")
            continue
        count[g["id"]] = count.get(g["id"], 0) + 1
        if c["side"] != g["side"]:
            bad.append(f"{cid}: side {c['side']} but its group {g['id']} is on {g['side']}")
        if not g["corpus"]:
            bad.append(f"{cid}: its group {g['id']} is held back")
        src = c["source"]
        m = REPO_URL.match(src.get("url", "")) if isinstance(src, dict) and set(src) == {"url"} else None
        if m:
            if int(m[2]) not in g["pulls" if m[1] == "pull" else "issues"]:
                bad.append(f"{cid}: source {src['url']} is not of group {g['id']}")
        elif not (isinstance(src, dict) and set(src) == {"file", "commit"} and src["file"] == "CHANGELOG.md"
                  and re.fullmatch(r"[0-9a-f]{7,40}", str(src["commit"]))):
            bad.append(f"{cid}: source {src!r} is neither a pull request or issue of nrynss/lambo "
                       "nor CHANGELOG.md at a commit")
    bad += [f"{g['id']}: says {g['concepts']} concepts, the corpus has {count.get(g['id'], 0)}"
            for g in groups if g["concepts"] != count.get(g["id"], 0)]
    return bad


def check_queries(queries: list[dict], groups: list[dict], v0: set[str], seed: str = SEED) -> list[str]:
    bad = []
    by_id = {g["id"]: g for g in groups}
    fields = {"id", "group", "side", "issue", "batch", "query", "kind"}
    rows = [q for q in queries if set(q) == fields and isinstance(q["query"], str)]
    bad += [f"{q.get('id', '?')}: fields {sorted(q)}" for q in queries if q not in rows]
    texts = [q["query"] for q in rows]
    if len({norm(t) for t in texts}) != len(texts):
        bad.append("two questions have the same text after trimming and lower-casing")
    want = ordered_ids(sorted(set(texts)), "bq", 4, seed)
    sides: dict[str, set[str]] = {}
    slots: dict[tuple, int] = {}
    for q in rows:
        slots[(q["issue"], q["batch"])] = slots.get((q["issue"], q["batch"]), 0) + 1
        qid, g = q["id"], by_id.get(q["group"])
        if qid != want[q["query"]]:
            bad.append(f"{qid}: the id for this text is {want[q['query']]}")
        if q["kind"] is not None and q["kind"] not in QUERY_KINDS:
            bad.append(f"{qid}: kind {q['kind']!r}")
        if not (isinstance(q["batch"], int) and 1 <= q["batch"] <= BATCHES):
            bad.append(f"{qid}: batch {q['batch']!r}")
        if not q["query"].strip() or len(q["query"].encode("utf-8")) > MAX_CONTENT_BYTES:
            bad.append(f"{qid}: empty or over {MAX_CONTENT_BYTES} bytes")
        bad += [f"{qid}: {p}" for p in private(q["query"])]
        if norm(q["query"]) in v0:
            bad.append(f"{qid}: this text is in the v0 set")
        sides.setdefault(q["group"], set()).add(q["side"])
        if g is None:
            bad.append(f"{qid}: unknown group {q['group']}")
        elif q["side"] != g["side"]:
            bad.append(f"{qid}: side {q['side']} but its group {g['id']} is on {g['side']}")
        elif q["issue"] not in g["issues"]:
            bad.append(f"{qid}: issue {q['issue']} is not in group {g['id']}")
    bad += [f"{g}: questions on both sides" for g, s in sorted(sides.items()) if len(s) > 1]
    bad += [f"issue {i}: {n} questions in batch {b}, but a batch holds one question of each task"
            for (i, b), n in slots.items() if n > 1]
    return bad


def kind_of(q: dict, a: dict, b: dict, side_of: dict[str, str]) -> str:
    """A question's kind from its two labels, as PROTOCOL.md section 7."""
    named = set(a["answers"]) | set(a["helps"]) | set(b["answers"]) | set(b["helps"])
    if any(side_of[c] != q["side"] for c in named):
        return "cross_side"
    cls = ["answerable" if x["answers"] else ("partial" if x["helps"] else "no_answer") for x in (a, b)]
    return cls[0] if cls[0] == cls[1] else "disputed"


def check_labels(queries: list[dict], corpus: list[dict], a: dict, b: dict) -> list[str]:
    bad = []
    side_of = {c["id"]: c["side"] for c in corpus}
    known = {q["id"] for q in queries}
    if not a.get("labeller") or not b.get("labeller") or a.get("labeller") == b.get("labeller"):
        bad.append(f"the two labellers must be two named models, found {a.get('labeller')!r} and "
                   f"{b.get('labeller')!r}")
    rows = []
    for name, f in (("a", a), ("b", b)):
        got = {}
        for row in f.get("labels", []):
            if set(row) != {"query", "answers", "helps"}:
                bad.append(f"labels {name}: fields {sorted(row)}")
                continue
            if row["query"] in got:
                bad.append(f"labels {name}: {row['query']} is labelled twice")
            got[row["query"]] = row
            if not agreement.is_label(row):
                bad.append(f"labels {name}: {row['query']} needs `answers` and `helps`, each a list of concept ids")
                continue
            named = row["answers"] + row["helps"]
            if len(set(named)) != len(named):
                bad.append(f"labels {name}: {row['query']} names a concept twice")
            bad += [f"labels {name}: {row['query']} names unknown concept {c}" for c in named if c not in side_of]
        if set(got) != known:
            bad.append(f"labels {name}: {len(known - set(got))} questions without a label, "
                       f"{len(set(got) - known)} labels for unknown questions")
        rows.append(got)
    if bad:
        return bad
    for q in queries:
        want = kind_of(q, rows[0][q["id"]], rows[1][q["id"]], side_of)
        if q["kind"] != want:
            bad.append(f"{q['id']}: kind {q['kind']!r}, but the labels give {want!r}")
    return bad


def calibration_kappa(questions: list[dict], a: dict[str, dict], b: dict[str, dict], batch: int) -> Fraction | None:
    """Kappa over the calibration questions of batches 1 to `batch`; `a` and
    `b` give each question id its label. None where only one class is used."""
    def cls(row: dict) -> str:
        return agreement.class_of(row["answers"], row["helps"])
    return agreement.exact_kappa([(cls(a[q["id"]]), cls(b[q["id"]])) for q in questions
                                  if q["side"] == "calibration" and q["batch"] <= batch])


def check_floor(queries: list[dict], a: dict, b: dict) -> list[str]:
    """The kappa rule of PROTOCOL.md section 9, which is asked after every
    batch: a later batch that lifts kappa again does not undo it."""
    rows = [{r["query"]: r for r in f["labels"]} for f in (a, b)]
    placed = [q for q in queries if isinstance(q["batch"], int)]     # check_queries names the others
    for batch in sorted({q["batch"] for q in placed}):
        k = calibration_kappa(placed, *rows, batch)
        if k is not None and k < KAPPA_FLOOR:
            return [f"kappa on the calibration side is {float(k):.3f} after batch {batch}, below {float(KAPPA_FLOOR)}: "
                    "the protocol asks for revised instructions and new batches, not a slice"]
    return []


def kind_counts(queries: list[dict]) -> dict[str, dict[str, int]]:
    """side -> kind -> how many questions, with every kind named."""
    return {s: {k: sum(q["side"] == s and q["kind"] == k for q in queries) for k in sorted(QUERY_KINDS)}
            for s in sorted(SIDES)}


def differences(found, want, at: str = "") -> list[str]:
    """The places where two JSON values differ. Two floats are the same within
    1e-9: Python 3.12 changed how `sum` rounds, so the last digit of a mean
    depends on the version that wrote the file."""
    if isinstance(found, dict) and isinstance(want, dict):
        keys = sorted(set(found) | set(want))
        return [d for k in keys for d in (
            differences(found[k], want[k], f"{at}.{k}".lstrip(".")) if k in found and k in want
            else [f"{at}.{k}".lstrip(".")])]
    if isinstance(found, list) and isinstance(want, list) and len(found) == len(want):
        return [d for n, (f, w) in enumerate(zip(found, want)) for d in differences(f, w, f"{at}[{n}]")]
    if isinstance(found, float) and isinstance(want, float):
        return [] if math.isclose(found, want, rel_tol=1e-9, abs_tol=1e-9) else [at]
    return [] if type(found) is type(want) and found == want else [at]


def check_agreement(found: dict, queries: list[dict], a: dict, b: dict) -> list[str]:
    """`agreement.json` against the report the committed labels give."""
    try:
        diff = differences(found, agreement.agreement(queries, a, b))
    except ValueError as e:
        return [f"agreement.json cannot be computed again: {e}"]
    return [f"agreement.json: {len(diff)} values are not what the labels give, the first at {diff[0]}"] if diff else []


def check_stop(queries: list[dict], batches: list[int], short: list[str], target: int) -> list[str]:
    """The stop rule of PROTOCOL.md section 8, from the kinds."""
    def count(side: str, last: int) -> int:
        return sum(q["side"] == side and q["kind"] == "no_answer" and q["batch"] <= last for q in queries)

    bad = []
    met = next((n for n in batches if all(count(s, n) >= target for s in SIDES)), None)
    if met is not None and met != batches[-1]:
        bad.append(f"the stop rule was met after batch {met}, but batches up to {batches[-1]} are here")
    for side in sorted(SIDES):
        n = count(side, batches[-1]) if batches else 0
        if n < target and side not in short:
            bad.append(f"{side}: {n} agreed no-answer questions, under {target}, and the manifest does not say so")
        if n < target and len(batches) < BATCHES:
            bad.append(f"{side}: {n} agreed no-answer questions after {len(batches)} batches, under {target}: a side "
                       f"may be short only when all {BATCHES} batches are labelled")
        if n >= target and side in short:
            bad.append(f"{side}: the manifest calls it short, but it has {n}")
    return bad


def check_manifest(manifest: dict, blind: Path, queries: list[dict], a: dict, b: dict,
                   seed: str = SEED, target: int = TARGET) -> list[str]:
    bad = []
    if manifest.get("seed") != seed:
        bad.append(f"manifest: seed {manifest.get('seed')!r}")
    lab = manifest.get("labellers", {})
    for slot, f in (("a", a), ("b", b)):
        if lab.get(slot, {}).get("model") != f.get("labeller") or not lab.get(slot, {}).get("family"):
            bad.append(f"manifest: labellers.{slot} must give the model of labels-{slot}.json and its family")
    if not manifest.get("writer", {}).get("model"):
        bad.append("manifest: writer.model is not filled in")
    standing = manifest.get("sessions", {}).get("standing_context")
    if not (isinstance(standing, list) and all(isinstance(x, str) and x.strip() for x in standing)):
        bad.append("manifest: sessions.standing_context must list what the writers' and labellers' "
                   "sessions held beyond the protocol (an empty list if nothing)")
    files = manifest.get("sha256", {})
    present = {p.name for p in blind.iterdir() if p.is_file()} - {"manifest.json", "reads.md"}
    if set(files) != present:
        bad.append(f"manifest: lists {sorted(files)}, the directory holds {sorted(present)}")
    for name in sorted(set(files) & present):
        if hashlib.sha256((blind / name).read_bytes()).hexdigest() != files[name]:
            bad.append(f"manifest: {name} was changed after the freeze")
    if manifest.get("questions") != len(queries):
        bad.append(f"manifest: says {manifest.get('questions')!r} questions, queries.json has {len(queries)}")
    batches = sorted({q["batch"] for q in queries if isinstance(q["batch"], int)})
    if batches != list(range(1, len(batches) + 1)):
        bad.append(f"queries.json holds batches {batches}, but batches are labelled in order from 1")
    if manifest.get("batches_labelled") != len(batches):
        bad.append(f"manifest: says {manifest.get('batches_labelled')!r} batches were labelled, "
                   f"queries.json has {len(batches)}")
    if manifest.get("counts") != kind_counts(queries):
        bad.append("manifest: counts are not the kinds in queries.json, which give "
                   + json.dumps(kind_counts(queries)))
    if manifest.get("audit") != NOT_AUDITED:
        bad.append(f"manifest: audit is {manifest.get('audit')!r}, but no file here holds an audit, so it must be "
                   f"{NOT_AUDITED!r}")
    removed = manifest.get("removed_before_labelling")
    if not (isinstance(removed, dict) and all(type(n) is int and n >= 0 for n in removed.values())):
        bad.append("manifest: removed_before_labelling must count the questions removed")
    else:
        slots = {(q["issue"], q["batch"]) for q in queries if q["batch"] in batches}
        missing = len({i for i, _ in slots}) * len(batches) - len(slots)
        if missing > sum(removed.values()):
            bad.append(f"{missing} questions are missing from a batch, but the manifest says "
                       f"{sum(removed.values())} were removed")
    bad += check_stop([q for q in queries if q["batch"] in batches], batches, manifest.get("short_sides", []), target)
    return bad


def check(blind: Path, root: Path = ROOT, seed: str = SEED, target: int = TARGET) -> tuple[list[str], list[str]]:
    """(problems, the checks that ran). `target` is the protocol's 100; only
    the tests, whose slices are small, pass another."""
    def load(name):
        p = blind / name
        return json.loads(p.read_text(encoding="utf-8")) if p.exists() else None

    groups, corpus, queries = load("groups.json"), load("corpus.json"), load("queries.json")
    a, b, manifest = load("labels-a.json"), load("labels-b.json"), load("manifest.json")
    report = load("agreement.json")
    if groups is None or corpus is None:
        return ["groups.json and corpus.json are needed"], []
    v0 = v0_texts(root)
    bad, ran = check_groups(groups, seed), ["groups", "corpus"]
    if not bad:
        bad += check_corpus(corpus, groups, v0, seed)
    if queries is not None:
        ran.append("queries")
        bad += check_queries(queries, groups, v0, seed)
    if a is not None or b is not None:
        ran.append("labels")
        if queries is None or a is None or b is None:
            bad.append("labels need queries.json and both label files")
        else:
            wrong = check_labels(queries, corpus, a, b)
            bad += wrong or check_floor(queries, a, b)
            if report is not None and not wrong:
                ran.append("agreement")
                bad += check_agreement(report, queries, a, b)
        bad += [f"there are labels but no {name}: the freeze commits both together"
                for name, f in (("agreement.json", report), ("manifest.json", manifest)) if f is None]
    elif queries is not None:
        bad += [f"{q['id']}: has a kind but there are no labels" for q in queries if q.get("kind") is not None]
    if manifest is not None:
        ran.append("manifest")
        if queries is None or a is None or b is None:
            bad.append("a manifest needs the questions and both label files")
        else:
            bad += check_manifest(manifest, blind, queries, a, b, seed, target)
    return bad, ran


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--blind", type=Path, help="the slice (default: fixtures/eval/blind)")
    ap.add_argument("--root", type=Path, default=ROOT, help="the repository, for the v0 files")
    a = ap.parse_args(argv)
    blind = a.blind or a.root / "fixtures/eval/blind"
    bad, ran = check(blind, a.root)
    if bad:
        print("\n".join(bad), file=sys.stderr)
        print(f"{len(bad)} problems in {blind}", file=sys.stderr)
        return 1
    print(f"blind slice: {', '.join(ran)} hold")
    return 0


if __name__ == "__main__":
    sys.exit(main())
