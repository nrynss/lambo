"""#190: the blind-slice check passes a well-formed slice and names each fault.

    python3 -m unittest discover -s scripts/eval -p test_check_blind.py

Every slice here is made up in a temporary directory.
"""
import contextlib
import copy
import hashlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import agreement as ag
import check_blind as cb


def group_with(side, corpus, start=1):
    """The first `issue-N` from `start` on that the hash gives this verdict."""
    n = start
    while cb.verdict(f"issue-{n}") != (side, corpus):
        n += 1
    return n


CAL, EVA, HELD = group_with("calibration", True), group_with("evaluation", True), group_with("evaluation", False)
TEXTS = {"cal": "The press is cleaned every night.", "eva": "Orders over 500 sheets go to the offset press.",
         "eva2": "The price table is loaded once at start."}


def slice_():
    """Three groups, three concepts, four questions, two labellers."""
    groups = [{"id": f"issue-{CAL}", "issues": [CAL], "pulls": [9001], "side": "calibration", "corpus": True,
               "concepts": 1},
              {"id": f"issue-{EVA}", "issues": [EVA, EVA + 5000], "pulls": [], "side": "evaluation",
               "corpus": True, "concepts": 2},
              {"id": f"issue-{HELD}", "issues": [HELD], "pulls": [9002], "side": "evaluation", "corpus": False,
               "concepts": 0}]
    cid = cb.ordered_ids(sorted(TEXTS.values()), "bc", 3)
    corpus = [
        {"id": cid[TEXTS["cal"]], "group": f"issue-{CAL}", "side": "calibration", "kind": "constraint",
         "text": TEXTS["cal"], "source": {"url": "https://github.com/nrynss/lambo/pull/9001"},
         "source_date": "2026-11-02"},
        {"id": cid[TEXTS["eva"]], "group": f"issue-{EVA}", "side": "evaluation", "kind": "decision",
         "text": TEXTS["eva"], "source": {"url": f"https://github.com/nrynss/lambo/issues/{EVA}"},
         "source_date": "2026-11-03"},
        {"id": cid[TEXTS["eva2"]], "group": f"issue-{EVA}", "side": "evaluation", "kind": "observation",
         "text": TEXTS["eva2"], "source": {"file": "CHANGELOG.md", "commit": "0123abc"},
         "source_date": "2026-10-28"}]
    asked = [("When is the press cleaned?", CAL, "calibration"), ("Which press prints 800 sheets?", EVA, "evaluation"),
             ("Who approves a discount?", HELD, "evaluation"), ("How are prices reloaded?", HELD, "evaluation")]
    qid = cb.ordered_ids(sorted(t for t, _, _ in asked), "bq", 4)
    queries = [{"id": qid[t], "group": f"issue-{n}", "side": side, "issue": n, "batch": 1, "query": t, "kind": None}
               for t, n, side in asked]
    by = {q["query"]: q["id"] for q in queries}
    c, e, e2 = (cid[TEXTS[k]] for k in ("cal", "eva", "eva2"))

    def labels(model, rows):
        return {"labeller": model, "labels": [{"query": by[t], "answers": a, "helps": h} for t, a, h in rows]}
    a = labels("model-one", [(asked[0][0], [c], []), (asked[1][0], [e], []), (asked[2][0], [], []),
                             (asked[3][0], [e2], [])])
    b = labels("model-two", [(asked[0][0], [c], []), (asked[1][0], [e], [e2]), (asked[2][0], [], []),
                             (asked[3][0], [], [e2])])
    return groups, corpus, queries, a, b


def write(d, groups, corpus, queries=None, a=None, b=None, manifest=None, v0=("an old v0 text",)):
    """A made-up repository under `d`: the v0 files and the slice."""
    root = Path(d)
    blind = root / "fixtures/eval/blind"
    blind.mkdir(parents=True, exist_ok=True)
    put = lambda p, v: p.write_text(json.dumps(v), encoding="utf-8")  # noqa: E731
    put(root / "fixtures/eval/corpus.json", [{"text": t} for t in v0])
    put(root / "fixtures/eval/queries.json", [{"query": "an old v0 question"}])
    put(root / "fixtures/eval/pairs.json", [{"a": "an old pair text", "b": "its partner"}])
    for name, v in (("groups.json", groups), ("corpus.json", corpus), ("queries.json", queries),
                    ("labels-a.json", a), ("labels-b.json", b), ("manifest.json", manifest)):
        if v is not None:
            put(blind / name, v)
    return root, blind


def problems(*parts, **kw):
    with tempfile.TemporaryDirectory() as d:
        root, blind = write(d, *parts, **kw)
        return cb.check(blind, root)


def labelled():
    """The slice with each question's kind set from its labels."""
    groups, corpus, queries, a, b = slice_()
    side_of = {c["id"]: c["side"] for c in corpus}
    for q in queries:
        la = next(r for r in a["labels"] if r["query"] == q["id"])
        lb = next(r for r in b["labels"] if r["query"] == q["id"])
        q["kind"] = cb.kind_of(q, la, lb, side_of)
    return groups, corpus, queries, a, b


def freeze(d, parts, report=None, drop=(), **extra):
    """The labelled slice `parts` with its agreement report and its manifest,
    whose hashes are taken last. `report` edits the report before that,
    `extra` replaces fields of the manifest and `drop` leaves fields out."""
    root, blind = write(d, *parts)
    r = json.loads(json.dumps(ag.agreement(*parts[2:])))
    if report:
        report(r)
    (blind / "agreement.json").write_text(json.dumps(r), encoding="utf-8")
    m = {"seed": cb.SEED, "protocol_revision": 1, "writer": {"model": "model-w"},
         "labellers": {"a": {"model": "model-one", "family": "F"}, "b": {"model": "model-two", "family": "F"}},
         "short_sides": ["calibration", "evaluation"],
         "sessions": {"standing_context": ["AGENTS.md of this repository"]},
         "audit": "model labels, not audited", "questions": 4, "batches_labelled": 1,
         "counts": {"calibration": {"answerable": 1, "cross_side": 0, "disputed": 0, "no_answer": 0, "partial": 0},
                    "evaluation": {"answerable": 1, "cross_side": 0, "disputed": 1, "no_answer": 1, "partial": 0}},
         "sha256": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in blind.iterdir()}, **extra}
    (blind / "manifest.json").write_text(json.dumps({k: v for k, v in m.items() if k not in drop}), encoding="utf-8")
    return root, blind


def frozen_problems(parts, **kw):
    with tempfile.TemporaryDirectory() as d:
        root, blind = freeze(d, parts, **kw)
        return cb.check(blind, root)[0]


class GroupsAndCorpus(unittest.TestCase):
    def test_a_well_formed_corpus_passes(self):
        groups, corpus, *_ = slice_()
        self.assertEqual(problems(groups, corpus), ([], ["groups", "corpus"]))

    def test_the_hash_rule_is_the_protocols(self):
        h = hashlib.sha256(b"lambo-190-blind-v1:issue-374").hexdigest()
        self.assertEqual(cb.verdict("issue-374"),
                         ("calibration" if int(h[:8], 16) % 2 == 0 else "evaluation", int(h[8:16], 16) % 2 == 0))
        self.assertEqual({cb.verdict(f"issue-{n}")[0] for n in range(1, 40)}, {"calibration", "evaluation"})
        self.assertNotEqual([cb.verdict(f"issue-{n}", "another seed") for n in range(1, 40)],
                            [cb.verdict(f"issue-{n}") for n in range(1, 40)])

    def expect(self, change, message, part=1):
        parts = list(slice_())[:2]
        change(*parts)
        bad, _ = problems(*parts)
        self.assertTrue(any(message in p for p in bad), f"{message!r} not in {bad}")

    def test_a_group_moved_to_the_other_side_is_caught(self):
        def move(groups, corpus):
            groups[0]["side"] = "evaluation"
        self.expect(move, "by the hash")

    def test_a_held_back_group_cannot_be_let_into_the_corpus(self):
        def admit(groups, corpus):
            groups[2]["corpus"] = True
        self.expect(admit, "by the hash")

        def take(groups, corpus):
            corpus[0]["group"], corpus[0]["side"] = groups[2]["id"], "evaluation"
            corpus[0]["source"] = {"url": "https://github.com/nrynss/lambo/pull/9002"}
            groups[0]["concepts"], groups[2]["concepts"] = 0, 1
        self.expect(take, "a held-back group has concepts")

    def test_an_issue_in_two_groups_is_caught(self):
        def share(groups, corpus):
            groups[2]["pulls"].append(9001)
        self.expect(share, "pull 9001 is in")

    def test_a_group_is_named_after_its_lowest_issue(self):
        def rename(groups, corpus):
            groups[1]["issues"].append(1)
        self.expect(rename, "named after its lowest issue")

    def test_a_concept_on_the_wrong_side_is_caught(self):
        def flip(groups, corpus):
            corpus[0]["side"] = "evaluation"
        self.expect(flip, "but its group")

    def test_an_id_must_follow_from_the_text(self):
        def swap(groups, corpus):
            corpus[0]["id"], corpus[1]["id"] = corpus[1]["id"], corpus[0]["id"]
        self.expect(swap, "the id for this text is")

    def test_a_source_must_be_public_of_the_group_and_recent(self):
        def other(groups, corpus):
            corpus[0]["source"] = {"url": "https://github.com/nrynss/lambo/pull/9002"}
        self.expect(other, "is not of group")

        def elsewhere(groups, corpus):
            corpus[0]["source"] = {"url": "https://example.com/notes/9001"}
        self.expect(elsewhere, "neither a pull request or issue")

        def old(groups, corpus):
            corpus[0]["source_date"] = "2026-10-27"
        self.expect(old, "is not a date after 2026-10-27")

    def test_private_text_is_caught(self):
        for text, message in [("The store is at /Users/someone/lambo.db.", "marker '/Users/'"),
                              ("Run it from ~/work.", "marker '~/'"),
                              ("Write to dev@example.org about it.", "address dev@example.org"),
                              ("Thanks to @somebody for the fix.", "handle @somebody"),
                              ("The writer listens on 10.1.2.3.", "IP address 10.1.2.3")]:
            def edit(groups, corpus, text=text):
                corpus[0]["text"] = text
                ids = cb.ordered_ids(sorted(c["text"] for c in corpus), "bc", 3)
                for c in corpus:
                    c["id"] = ids[c["text"]]
            self.expect(edit, message)
        self.assertEqual(cb.private("`CLAUDE.md` holds `@AGENTS.md`; bind 0.0.0.0 or 127.0.0.1; 1.0.157."), [])

    def test_a_text_of_v0_is_caught_whatever_its_case_or_spacing(self):
        groups, corpus, *_ = slice_()
        bad, _ = problems(groups, corpus, v0=("The  press is CLEANED every night.",))
        self.assertTrue(any("is in the v0 set" in p for p in bad), bad)

    def test_two_concepts_with_one_text_are_caught(self):
        def repeat(groups, corpus):
            corpus[2]["text"] = corpus[1]["text"]
        self.expect(repeat, "two concepts have the same text")

    def test_a_wrong_count_or_kind_or_field_is_caught(self):
        def count(groups, corpus):
            groups[1]["concepts"] = 3
        self.expect(count, "says 3 concepts, the corpus has 2")

        def kind(groups, corpus):
            corpus[0]["kind"] = "fact"
        self.expect(kind, "kind 'fact'")

        def field(groups, corpus):
            corpus[0]["score"] = 0.9
        self.expect(field, "fields")


class Questions(unittest.TestCase):
    def test_questions_without_labels_pass(self):
        groups, corpus, queries, *_ = slice_()
        self.assertEqual(problems(groups, corpus, queries), ([], ["groups", "corpus", "queries"]))

    def test_a_group_on_both_sides_is_caught(self):
        groups, corpus, queries, *_ = slice_()
        moved = next(q for q in queries if q["issue"] == HELD)
        moved["side"] = "calibration"
        bad, _ = problems(groups, corpus, queries)
        self.assertTrue(any("questions on both sides" in p for p in bad), bad)
        self.assertTrue(any("but its group" in p for p in bad), bad)

    def test_a_repeat_a_typed_kind_and_a_foreign_issue_are_caught(self):
        groups, corpus, queries, *_ = slice_()
        extra = dict(queries[0], id="bq-0009", query="  " + queries[0]["query"].upper())
        bad, _ = problems(groups, corpus, queries + [extra])
        self.assertTrue(any("same text after trimming" in p for p in bad), bad)
        queries[0]["kind"] = "no_answer"
        bad, _ = problems(groups, corpus, queries)
        self.assertTrue(any("has a kind but there are no labels" in p for p in bad), bad)
        queries[0]["kind"], queries[1]["issue"] = None, CAL
        bad, _ = problems(groups, corpus, queries)
        self.assertTrue(any("is not in group" in p for p in bad), bad)


class LabelsAndManifest(unittest.TestCase):
    def test_kinds_follow_from_the_labels(self):
        groups, corpus, queries, a, b = labelled()
        kinds = {q["query"]: q["kind"] for q in queries}
        self.assertEqual(kinds, {"When is the press cleaned?": "answerable",
                                 "Which press prints 800 sheets?": "answerable",
                                 "Who approves a discount?": "no_answer",
                                 "How are prices reloaded?": "disputed"})
        parts = (groups, corpus, queries, a, b)
        self.assertEqual(frozen_problems(parts), [])
        queries[3]["kind"] = "no_answer"
        counts = {"calibration": {"answerable": 1, "cross_side": 0, "disputed": 0, "no_answer": 0, "partial": 0},
                  "evaluation": {"answerable": 1, "cross_side": 0, "disputed": 0, "no_answer": 2, "partial": 0}}
        bad = frozen_problems(parts, counts=counts)
        self.assertEqual(len(bad), 1)
        self.assertIn("but the labels give 'disputed'", bad[0])

    def test_a_concept_of_the_other_side_sets_the_question_aside(self):
        groups, corpus, queries, a, b = slice_()
        cal_concept = next(c["id"] for c in corpus if c["side"] == "calibration")
        q = next(q for q in queries if q["query"] == "Who approves a discount?")
        row = {"query": q["id"], "answers": [], "helps": [cal_concept]}
        side_of = {c["id"]: c["side"] for c in corpus}
        self.assertEqual(cb.kind_of(q, row, {"query": q["id"], "answers": [], "helps": []}, side_of), "cross_side")
        same = {"query": q["id"], "answers": [], "helps": [next(c["id"] for c in corpus if c["side"] == "evaluation")]}
        self.assertEqual(cb.kind_of(q, same, same, side_of), "partial")

    def test_labels_must_cover_every_question_from_two_models(self):
        groups, corpus, queries, a, b = labelled()
        short = copy.deepcopy(a)
        short["labels"].pop()
        bad, _ = problems(groups, corpus, queries, short, b)
        self.assertTrue(any("1 questions without a label" in p for p in bad), bad)
        bad, _ = problems(groups, corpus, queries, a, dict(b, labeller="model-one"))
        self.assertTrue(any("two named models" in p for p in bad), bad)
        unknown = copy.deepcopy(a)
        unknown["labels"][0]["helps"] = ["bc-999"]
        bad, _ = problems(groups, corpus, queries, unknown, b)
        self.assertTrue(any("unknown concept bc-999" in p for p in bad), bad)
        bad, _ = problems(groups, corpus, queries, a)
        self.assertTrue(any("both label files" in p for p in bad), bad)

    def test_a_file_changed_after_the_freeze_is_caught(self):
        with tempfile.TemporaryDirectory() as d:
            root, blind = freeze(d, labelled())
            self.assertEqual(cb.check(blind, root), ([], ["groups", "corpus", "queries", "labels", "agreement",
                                                                "manifest"]))
            (blind / "reads.md").write_text("a read\n", encoding="utf-8")
            self.assertEqual(cb.check(blind, root)[0], [])
            p = blind / "labels-b.json"
            p.write_text(p.read_text(encoding="utf-8") + "\n", encoding="utf-8")
            self.assertEqual(cb.check(blind, root)[0], ["manifest: labels-b.json was changed after the freeze"])

    def test_a_short_side_must_be_declared_and_the_models_named(self):
        with tempfile.TemporaryDirectory() as d:
            root, blind = freeze(d, labelled(), short_sides=["calibration"])
            bad, _ = cb.check(blind, root)
            self.assertEqual(bad, ["evaluation: 1 agreed no-answer questions, under 100, and the manifest "
                                   "does not say so"])
        with tempfile.TemporaryDirectory() as d:
            root, blind = freeze(d, labelled(), writer={},
                                        labellers={"a": {"model": "model-one"}, "b": {"model": "x", "family": "F"}})
            bad, _ = cb.check(blind, root)
            self.assertEqual(len([p for p in bad if "labellers." in p]), 2, bad)
            self.assertTrue(any("writer.model" in p for p in bad), bad)

    def test_the_manifest_must_say_what_the_sessions_held(self):
        for sessions, ok in [({"standing_context": []}, True), ({"standing_context": ["rules"]}, True),
                             ({}, False), ({"standing_context": "none"}, False),
                             ({"standing_context": [""]}, False)]:
            with tempfile.TemporaryDirectory() as d:
                root, blind = freeze(d, labelled(), sessions=sessions)
                bad, _ = cb.check(blind, root)
                self.assertEqual(not any("sessions.standing_context" in p for p in bad), ok, (sessions, bad))

    def test_wrong_counts_are_caught(self):
        swapped = {"calibration": {"answerable": 1, "cross_side": 0, "disputed": 0, "no_answer": 0, "partial": 0},
                   "evaluation": {"answerable": 2, "cross_side": 0, "disputed": 0, "no_answer": 1, "partial": 0}}
        for bad in (frozen_problems(labelled(), counts=swapped), frozen_problems(labelled(), drop=["counts"])):
            self.assertEqual(len(bad), 1, bad)
            self.assertIn("manifest: counts are not the kinds in queries.json", bad[0])

    def test_a_wrong_number_of_questions_is_caught(self):
        self.assertEqual(frozen_problems(labelled(), questions=5),
                         ["manifest: says 5 questions, queries.json has 4"])
        self.assertEqual(frozen_problems(labelled(), drop=["questions"]),
                         ["manifest: says None questions, queries.json has 4"])

    def test_a_wrong_number_of_batches_is_caught(self):
        self.assertEqual(frozen_problems(labelled(), batches_labelled=2),
                         ["manifest: says 2 batches were labelled, queries.json has 1"])
        parts = labelled()
        parts[2][0]["batch"] = 3
        self.assertEqual(frozen_problems(parts, batches_labelled=2),
                         ["queries.json holds batches [1, 3], but batches are labelled in order from 1"])

    def test_an_audit_no_file_holds_is_caught(self):
        for bad in (frozen_problems(labelled(), audit="audited by the owner"),
                    frozen_problems(labelled(), drop=["audit"])):
            self.assertEqual(len(bad), 1, bad)
            self.assertIn("no file here holds an audit", bad[0])

    def test_labels_without_a_manifest_or_a_report_are_caught(self):
        with tempfile.TemporaryDirectory() as d:
            root, blind = freeze(d, labelled())
            (blind / "manifest.json").unlink()
            self.assertEqual(cb.check(blind, root)[0],
                             ["there are labels but no manifest.json: the freeze commits both together"])
            (blind / "agreement.json").unlink()
            self.assertEqual(cb.check(blind, root)[0],
                             [f"there are labels but no {n}: the freeze commits both together"
                              for n in ("agreement.json", "manifest.json")])

    def test_an_edited_agreement_report_is_caught_even_when_rehashed(self):
        def kappa(r):
            r["all"]["measures"]["kappa"] = 0.99

        def dispute(r):
            r["sides"]["evaluation"]["disputes"].clear()

        def resamples(r):
            r["resamples"] = 10

        def extra(r):
            r["note"] = "added by hand"
        for edit, at in [(kappa, "all.measures.kappa"), (dispute, "sides.evaluation.disputes"),
                         (resamples, "resamples"), (extra, "note")]:
            self.assertEqual(frozen_problems(labelled(), report=edit),
                             [f"agreement.json: 1 values are not what the labels give, the first at {at}"])

    def test_the_last_digit_of_a_float_is_no_difference(self):
        self.assertEqual(cb.differences({"a": [0.1 + 0.2, None, 3]}, {"a": [0.3, None, 3]}), [])
        self.assertEqual(cb.differences({"a": [0.3001, None, 3], "b": 1}, {"a": [0.3, 0.0, 3]}),
                         ["a[0]", "a[1]", "b"])

    def test_command_line(self):
        groups, corpus, *_ = slice_()
        with tempfile.TemporaryDirectory() as d:
            root, _ = write(d, groups, corpus)
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                self.assertEqual(cb.main(["--root", str(root)]), 0)
                corpus[0]["side"] = "evaluation"
                write(d, groups, corpus)
                self.assertEqual(cb.main(["--root", str(root)]), 1)
            self.assertIn("groups, corpus hold", out.getvalue())
            self.assertIn("1 problems in", err.getvalue())


if __name__ == "__main__":
    unittest.main()
