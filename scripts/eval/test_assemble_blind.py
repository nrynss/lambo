"""#190: the assembly steps on a made-up slice, and that they print no text.

    python3 -m unittest discover -s scripts/eval -p test_assemble_blind.py
"""
import contextlib
import io
import json
from pathlib import Path
import random
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import assemble_blind as ab
import check_blind as cb


def issue_with(side, corpus, start):
    n = start
    while cb.verdict(f"issue-{n}") != (side, corpus):
        n += 1
    return n


CAL = issue_with("calibration", True, 1)
EVA = issue_with("evaluation", True, 1)
CAL_HELD = issue_with("calibration", False, 1)
EVA_HELD = issue_with("evaluation", False, 1)
ISSUES = [CAL, EVA, CAL_HELD, EVA_HELD]
TEXT = {CAL: "The press is cleaned every night.", EVA: "Orders over 500 sheets go to the offset press."}
PROTOCOL = "# P\n\n## 5. Writers\n\nw\n\n## 6. For the labeller\n\nRead all.\n\n## 7. Kinds\n\nk\n\n## 8. Stop\n\ns\n"


def question(issue, batch):
    return f"What about matter {issue} in round {batch}?"


class Slice:
    """A made-up repository and a work folder beside it."""

    def __init__(self, test):
        d = tempfile.TemporaryDirectory()
        test.addCleanup(d.cleanup)
        self.root, self.work = Path(d.name) / "repo", Path(d.name) / "work"
        self.blind = self.root / "fixtures/eval/blind"
        self.blind.mkdir(parents=True)
        put = lambda p, v: p.write_text(json.dumps(v), encoding="utf-8")  # noqa: E731
        put(self.root / "fixtures/eval/corpus.json", [{"text": "old"}])
        put(self.root / "fixtures/eval/queries.json", [{"query": "old question"}])
        put(self.root / "fixtures/eval/pairs.json", [{"a": "old a", "b": "old b"}])
        ids = cb.ordered_ids(sorted(TEXT.values()), "bc", 3)
        self.concept = {n: ids[TEXT[n]] for n in TEXT}
        put(self.blind / "groups.json",
            [{"id": f"issue-{n}", "issues": [n], "pulls": [], "side": cb.verdict(f"issue-{n}")[0],
              "corpus": n in TEXT, "concepts": int(n in TEXT)} for n in ISSUES])
        put(self.blind / "corpus.json",
            [{"id": self.concept[n], "group": f"issue-{n}", "side": cb.verdict(f"issue-{n}")[0],
              "kind": "constraint", "text": TEXT[n],
              "source": {"url": f"https://github.com/nrynss/lambo/issues/{n}"}, "source_date": "2026-11-05"}
             for n in TEXT])
        (self.blind / "PROTOCOL.md").write_text(PROTOCOL, encoding="utf-8")
        self.tasks = Path(d.name) / "tasks.json"
        put(self.tasks, {"tasks": [{"group": f"issue-{n}", "issue": n, "title": "t", "first_paragraph": "p"}
                                   for n in ISSUES]})
        self.writers = [Path(d.name) / f"w{i}.json" for i in (1, 2)]
        self.write_writers()

    def write_writers(self, edit=lambda rows: None):
        rows = [{"group": f"issue-{n}", "issue": n, "questions": [question(n, b) for b in range(1, 9)]}
                for n in ISSUES]
        edit(rows)
        self.writers[0].write_text(json.dumps({"writer": "model-w", "tasks": rows[:2]}), encoding="utf-8")
        self.writers[1].write_text(json.dumps(rows[2:]), encoding="utf-8")

    def run(self, *argv, target=2, per_class=2):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                code = ab.main([argv[0], "--work", str(self.work), "--root", str(self.root), *argv[1:]], target, per_class)
            except SystemExit as e:
                code = e.code
        return code, out.getvalue() + err.getvalue()

    def questions(self):
        return self.run("questions", "--tasks", str(self.tasks), "--writers", *map(str, self.writers))

    def label(self, batch, b_differs=lambda text: False):
        """Both labellers answer the questions of CAL and EVA with that
        group's concept and find nothing for the held-back groups; where
        `b_differs`, labeller b finds nothing either."""
        code, out = self.run("sheets", "--batch", str(batch))
        for slot, model in (("a", "model-one"), ("b", "model-two")):
            sheet = json.loads((self.work / f"batch-{batch}" / f"sheet-{slot}.json").read_text(encoding="utf-8"))
            rows = []
            for q in sheet["questions"]:
                issue = int(q["query"].split()[3])
                answers = [self.concept[issue]] if issue in TEXT else []
                if slot == "b" and b_differs(q["query"]):
                    answers = []
                rows.append({"query": q["id"], "answers": answers, "helps": []})
            (self.work / f"batch-{batch}" / f"labels-{slot}.json").write_text(
                json.dumps({"labeller": model, "labels": rows}), encoding="utf-8")
        return code, out

    def freeze(self):
        return self.run("freeze", "--writer-model", "model-w", "--family", "F", "--standing-context",
                        "AGENTS.md of this repository", "--date", "2026-12-26", "--note", "a note")


def leaks(out, s):
    """Whether `out` shows a question, a concept text or a concept id."""
    return any(x in out for x in ("What about", "matter", "press", *s.concept.values()))


class Pool(unittest.TestCase):
    def test_batches_ids_and_counts(self):
        s = Slice(self)
        code, out = s.questions()
        self.assertEqual(code, 0)
        self.assertIn("32 questions written; removed 0 with private text and 0 repeats; 32 in the pool; "
                      "per batch 4, 4, 4, 4, 4, 4, 4, 4", out)
        self.assertFalse(leaks(out, s))
        pool = json.loads((s.work / "pool.json").read_text(encoding="utf-8"))
        self.assertEqual(pool["writers"], ["model-w"])
        by = {q["query"]: q for q in pool["questions"]}
        q = by[question(EVA_HELD, 3)]
        self.assertEqual((q["batch"], q["issue"], q["group"], q["side"]), (3, EVA_HELD, f"issue-{EVA_HELD}", "evaluation"))
        self.assertEqual({q["id"] for q in pool["questions"]},
                         set(cb.ordered_ids(sorted(by), "w", 4).values()))

    def test_private_text_and_repeats_are_removed_by_rule(self):
        s = Slice(self)

        def edit(rows):
            rows[0]["questions"][4] = "Is the store under /Users/someone/data?"
            rows[3]["questions"][6] = "  " + question(ISSUES[1], 2).upper()      # a repeat in a later batch
            rows[2]["questions"][0] = question(ISSUES[0], 1)                     # same batch: lower issue stays
        s.write_writers(edit)
        code, out = s.questions()
        self.assertEqual(code, 0)
        self.assertIn("removed 1 with private text and 2 repeats; 29 in the pool", out)
        self.assertNotIn("someone", out)
        pool = json.loads((s.work / "pool.json").read_text(encoding="utf-8"))
        kept = {(q["issue"], q["batch"]) for q in pool["questions"]}
        low, high = sorted((ISSUES[0], ISSUES[2]))
        self.assertNotIn((ISSUES[0], 5), kept)
        self.assertNotIn((ISSUES[3], 7), kept)
        self.assertIn((ISSUES[1], 2), kept)
        self.assertEqual(sum((n, 1) in kept for n in (ISSUES[0], ISSUES[2])), 1)
        self.assertIn(next(q for q in pool["questions"] if q["query"] == question(ISSUES[0], 1))["issue"], (low,))

    def test_every_task_once_with_eight_questions(self):
        s = Slice(self)
        for edit, message in [(lambda rows: rows.pop(), "1 tasks have no questions"),
                              (lambda rows: rows.insert(1, dict(rows[0])), "is in writer files 1 and"),
                              (lambda rows: rows[0]["questions"].pop(), "does not have 8 questions"),
                              (lambda rows: rows[0].update(issue=999999, group="issue-999999"), "not on the sheet")]:
            s.write_writers(edit)
            code, out = s.questions()
            self.assertEqual(code, 2, out)
            self.assertIn(message, out)
            self.assertFalse(leaks(out, s))

    def test_the_work_folder_must_be_outside_the_repository(self):
        s = Slice(self)
        s.work = s.root / "scratch"
        code, out = s.questions()
        self.assertEqual(code, 2)
        self.assertIn("outside the repository", out)


class Sheets(unittest.TestCase):
    def test_a_sheet_holds_ids_and_texts_in_the_slots_seeded_order(self):
        s = Slice(self)
        s.questions()
        code, out = s.run("sheets", "--batch", "2")
        self.assertEqual(code, 0)
        self.assertIn("batch 2: two sheets of 4 questions and 2 concepts", out)
        self.assertFalse(leaks(out, s))
        pool = json.loads((s.work / "pool.json").read_text(encoding="utf-8"))
        orders = {}
        for slot in "ab":
            sheet = json.loads((s.work / "batch-2" / f"sheet-{slot}.json").read_text(encoding="utf-8"))
            self.assertEqual(set(sheet), {"instructions", "return", "corpus", "questions"})
            self.assertTrue(sheet["instructions"].startswith("## 6. For the labeller"))
            self.assertIn("## 7. Kinds", sheet["instructions"])
            self.assertNotIn("## 8.", sheet["instructions"])
            self.assertNotIn("## 5.", sheet["instructions"])
            self.assertTrue(all(set(c) == {"id", "text"} for c in sheet["corpus"]))
            self.assertTrue(all(set(q) == {"id", "query"} for q in sheet["questions"]))
            want = sorted(q["id"] for q in pool["questions"] if q["batch"] == 2)
            random.Random(f"{cb.SEED}:{slot}:questions").shuffle(want)
            self.assertEqual([q["id"] for q in sheet["questions"]], want)
            orders[slot] = want
            text = json.dumps(sheet)
            for hidden in ("calibration", "evaluation", "issue-", "group", "side", "batch", "source"):
                self.assertNotIn(hidden, text.replace(sheet["instructions"], ""))
        self.assertNotEqual(orders["a"], orders["b"])


class StopAndFreeze(unittest.TestCase):
    def test_labelling_stops_at_the_first_batch_that_fills_both_sides(self):
        s = Slice(self)
        s.questions()
        code, out = s.run("status")
        self.assertIn("0 batches labelled. label batch 1", out)
        s.label(1)
        code, out = s.run("status")
        self.assertIn("after batch 1: 4 questions; agreed no-answer calibration 1, evaluation 1; "
                      "calibration kappa 1.000", out)
        self.assertIn("1 batches labelled. label batch 2", out)
        self.assertEqual(s.freeze()[0], 2)
        self.assertFalse((s.blind / "queries.json").exists())
        s.label(2)
        code, out = s.run("status")
        self.assertIn("stop: both sides reached the count after batch 2; freeze", out)
        self.assertFalse(leaks(out, s))
        s.label(3)
        code, out = s.freeze()
        self.assertEqual(code, 0, out)
        self.assertIn("batches 3 to 3 were labelled after the stop and are left out", out)
        self.assertIn("frozen: 8 questions in 2 batches; short sides none; "
                      "check_blind (groups, corpus, queries, labels, agreement, manifest): 0 problems", out)
        self.assertFalse(leaks(out, s))
        self.assertEqual(cb.check(s.blind, s.root, target=2)[0], [])
        # Against the protocol's 100 the same slice stopped too early.
        self.assertTrue(any("only when all 8 batches are labelled" in p for p in cb.check(s.blind, s.root)[0]))
        queries = json.loads((s.blind / "queries.json").read_text(encoding="utf-8"))
        self.assertEqual({q["batch"] for q in queries}, {1, 2})
        self.assertEqual(sorted(q["kind"] for q in queries), ["answerable"] * 4 + ["no_answer"] * 4)
        self.assertEqual([q["id"] for q in queries], [f"bq-{n:04d}" for n in range(1, 9)])
        self.assertEqual({q["id"] for q in queries},
                         set(cb.ordered_ids(sorted(q["query"] for q in queries), "bq", 4).values()))
        a = json.loads((s.blind / "labels-a.json").read_text(encoding="utf-8"))
        answered = {r["query"] for r in a["labels"] if r["answers"]}
        self.assertEqual(answered, {q["id"] for q in queries if q["issue"] in TEXT})
        m = json.loads((s.blind / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual((m["protocol_revision"], m["seed"], m["batches_labelled"], m["short_sides"]),
                         (3, cb.SEED, 2, []))
        self.assertEqual(m["labellers"], {"a": {"model": "model-one", "family": "F"},
                                          "b": {"model": "model-two", "family": "F"}})
        self.assertEqual(m["sessions"], {"standing_context": ["AGENTS.md of this repository"],
                                         "notes": ["a note"]})
        self.assertEqual(m["counts"]["evaluation"]["no_answer"], 2)
        self.assertEqual(m["dates"], {"frozen": "2026-12-26"})
        self.assertEqual(set(m["sha256"]), {"PROTOCOL.md", "agreement.json", "corpus.json", "groups.json",
                                            "labels-a.json", "labels-b.json", "queries.json"})
        agreed = json.loads((s.blind / "agreement.json").read_text(encoding="utf-8"))
        self.assertEqual(agreed["all"]["measures"]["raw_agreement"], 1.0)

    def test_a_side_still_short_after_every_batch_is_frozen_as_short(self):
        s = Slice(self)
        s.questions()
        for b in range(1, 9):
            s.label(b)
        code, out = s.run("status", target=9)
        self.assertIn("all batches are labelled and a side is short", out)
        code, out = s.run("freeze", "--writer-model", "w", "--family", "F", "--standing-context", target=9)
        self.assertEqual(code, 0, out)
        m = json.loads((s.blind / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(m["short_sides"], ["calibration", "evaluation"])
        self.assertEqual(m["sessions"], {"standing_context": [], "notes": []})
        self.assertEqual(cb.check(s.blind, s.root)[0], [])

    def test_disputes_are_kept_and_low_kappa_blocks_the_freeze(self):
        s = Slice(self)
        s.questions()
        s.label(1, b_differs=lambda text: f"matter {EVA} " in text)       # an evaluation dispute: no bar
        s.label(2)
        code, out = s.run("status")
        self.assertIn("after batch 1: 4 questions; agreed no-answer calibration 1, evaluation 1", out)
        self.assertIn("stop:", out)
        self.assertEqual(s.freeze()[0], 0)
        queries = json.loads((s.blind / "queries.json").read_text(encoding="utf-8"))
        self.assertEqual(sum(q["kind"] == "disputed" for q in queries), 1)
        t = Slice(self)
        t.questions()
        t.label(1, b_differs=lambda text: f"matter {CAL} " in text)       # calibration: kappa 0
        t.label(2, b_differs=lambda text: f"matter {CAL} " in text)
        code, out = t.run("status")
        self.assertIn("kappa on the calibration side is below 0.6 after batch", out)
        code, out = t.freeze()
        self.assertEqual(code, 2)
        self.assertIn("not ready to freeze", out)
        self.assertFalse((t.blind / "manifest.json").exists())

    def test_a_kappa_of_exactly_the_floor_is_not_below_it(self):
        def todo(both_no_answer):
            cells = [(["c"], ["c"])] * 2 + [(["c"], []), ([], ["c"])] + [([], [])] * both_no_answer
            pool = {"questions": [{"id": i, "side": "calibration", "batch": 1} for i in range(len(cells))]}
            rows = {s: {i: {"answers": c[n], "helps": []} for i, c in enumerate(cells)} for n, s in enumerate("ab")}
            return ab.verdict(1, ab.progress(pool, [{"id": "c", "side": "calibration"}], 1, rows))[0]
        self.assertEqual(todo(14), "label batch 2")                 # 54 / 90
        self.assertIn("is below 0.6 after batch 1", todo(13))       # 50 / 84

    def test_bad_label_files_are_refused_without_showing_them(self):
        s = Slice(self)
        s.questions()
        s.label(1)
        p = s.work / "batch-1" / "labels-b.json"
        good = json.loads(p.read_text(encoding="utf-8"))
        for edit, message in [
            (lambda f: f["labels"].pop(), "1 questions without a label"),
            (lambda f: f["labels"][0].update(helps=["bc-999"]), "an unknown concept"),
            (lambda f: f.update(labeller="model-one"), "two different models"),
            (lambda f: f["labels"][0].update(score=1), "is not {query, answers, helps}"),
        ]:
            f = json.loads(json.dumps(good))
            edit(f)
            p.write_text(json.dumps(f), encoding="utf-8")
            code, out = s.run("status")
            self.assertEqual(code, 2, out)
            self.assertIn(message, out)
            self.assertFalse(leaks(out, s))
        p.unlink()
        code, out = s.run("status")
        self.assertIn("batch 1 lacks a label file", out)


class Audit(unittest.TestCase):
    def frozen(self):
        s = Slice(self)
        s.questions()
        s.label(1)
        s.label(2)
        self.assertEqual(s.freeze()[0], 0)
        return s

    def test_the_sheet_is_drawn_with_the_seed_and_holds_no_label(self):
        s = self.frozen()
        code, out = s.run("audit-sheet")
        self.assertEqual(code, 0, out)
        self.assertIn("audit sheet: 4 questions and 2 concepts", out)
        self.assertFalse(leaks(out, s))
        path = s.work / "audit" / "sheet.json"
        sheet = json.loads(path.read_text(encoding="utf-8"))
        queries = json.loads((s.blind / "queries.json").read_text(encoding="utf-8"))
        kind = {q["id"]: q["kind"] for q in queries}
        self.assertEqual(sorted(kind[q["id"]] for q in sheet["questions"]), ["answerable"] * 2 + ["no_answer"] * 2)
        for q in sheet["questions"]:
            self.assertEqual(set(q), {"id", "query", "answers", "helps"})
            self.assertIsNone(q["answers"])
        rest = json.dumps(sheet).replace(json.dumps(sheet["instructions"]), "")
        for hidden in ("answerable", "no_answer", "kind", "model-one", "side", "issue"):
            self.assertNotIn(hidden, rest)
        first = path.read_text(encoding="utf-8")
        s.run("audit-sheet")
        self.assertEqual(path.read_text(encoding="utf-8"), first)
        want = random.Random(f"{cb.SEED}:audit:no_answer").sample(
            sorted(i for i, k in kind.items() if k == "no_answer"), 2)
        self.assertTrue(set(want) <= {q["id"] for q in sheet["questions"]})
        self.assertFalse((s.blind / "audit").exists())

    def test_the_score_counts_where_the_owner_differs(self):
        s = self.frozen()
        s.run("audit-sheet")
        path = s.work / "audit" / "sheet.json"
        sheet = json.loads(path.read_text(encoding="utf-8"))
        code, out = s.run("audit-score")
        self.assertEqual(code, 2)
        self.assertIn("4 of 4 questions are not filled in", out)
        queries = {q["id"]: q for q in json.loads((s.blind / "queries.json").read_text(encoding="utf-8"))}
        flipped = None
        for q in sheet["questions"]:
            issue = queries[q["id"]]["issue"]
            q["answers"], q["helps"] = ([s.concept[issue]] if issue in TEXT else []), []
            if flipped is None and issue in TEXT:       # the owner finds one "answerable" question unanswered
                flipped, q["answers"] = q["id"], []
        path.write_text(json.dumps(sheet), encoding="utf-8")
        code, out = s.run("audit-score")
        self.assertEqual(code, 0, out)
        self.assertIn("audit: 4 questions; answerable: 1 of 2 wrong; no_answer: 0 of 2 wrong", out)
        self.assertFalse(leaks(out, s))
        r = json.loads((s.work / "audit" / "result.json").read_text(encoding="utf-8"))
        self.assertEqual(r["wrong"], [{"id": flipped, "agreed": "answerable", "owner": "no_answer"}])
        self.assertEqual((r["error_rate"], r["classes"]["no_answer"]["error_rate"]), (0.25, 0.0))
        sheet["questions"][0]["helps"] = ["bc-999"]
        path.write_text(json.dumps(sheet), encoding="utf-8")
        self.assertIn("not in the corpus", s.run("audit-score")[1])

    def test_only_the_whole_drawn_sample_is_scored(self):
        s = self.frozen()
        s.run("audit-sheet")
        path, result = s.work / "audit" / "sheet.json", s.work / "audit" / "result.json"
        sheet = json.loads(path.read_text(encoding="utf-8"))
        for q in sheet["questions"]:
            q["answers"], q["helps"] = [], []
        drawn = [q["id"] for q in sheet["questions"]]
        kind = {q["id"]: q["kind"] for q in json.loads((s.blind / "queries.json").read_text(encoding="utf-8"))}
        other = next(i for i in kind if i not in drawn and kind[i] == kind[drawn[0]])
        rows = sheet["questions"]
        for edited, message in [
            (rows[1:], "1 of the 4 drawn questions are missing and 0 rows are not of the draw"),
            ([dict(rows[0], id=other), *rows[1:]], "1 of the 4 drawn questions are missing and 1 rows are not of the draw"),
            ([*rows, dict(rows[0], id=other)], "0 of the 4 drawn questions are missing and 1 rows are not of the draw"),
            ([*rows, rows[0]], "0 of the 4 drawn questions are missing and 1 rows are not of the draw"),
            ([], "4 of the 4 drawn questions are missing and 0 rows are not of the draw"),
        ]:
            path.write_text(json.dumps(dict(sheet, questions=edited)), encoding="utf-8")
            code, out = s.run("audit-score")
            self.assertEqual(code, 2, out)
            self.assertIn(message, out)
            self.assertFalse(leaks(out, s))
            self.assertFalse(result.exists())
        path.write_text(json.dumps(dict(sheet, questions=rows[::-1])), encoding="utf-8")
        self.assertEqual(s.run("audit-score")[0], 0)

    def test_wilson_interval(self):
        lo, hi = ab.wilson(0, 20)
        self.assertEqual(lo, 0.0)
        self.assertAlmostEqual(hi, 0.1611, places=3)       # 3.84 / 23.84
        lo, hi = ab.wilson(10, 20)
        self.assertAlmostEqual(lo, 0.2993, places=3)
        self.assertAlmostEqual(hi, 0.7007, places=3)
        self.assertIsNone(ab.wilson(0, 0))

    def test_too_few_agreed_questions_is_said(self):
        s = self.frozen()
        code, out = s.run("audit-sheet", per_class=20)
        self.assertEqual(code, 2)
        self.assertIn("only 4 agreed answerable questions, 20 are needed", out)


if __name__ == "__main__":
    unittest.main()
