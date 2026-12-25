"""#190: agreement numbers against tables worked by hand.

    python3 -m unittest discover -s scripts/eval -p test_agreement.py
"""
import contextlib
from fractions import Fraction
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import agreement as g

ANS, NO, PART = "answerable", "no_answer", "partial"
LABEL = {ANS: (["c1"], []), NO: ([], []), PART: ([], ["c9"])}


def build(cells, groups=5, side="calibration"):
    """`cells` is [(A's label, B's label, count)], a label being a class name
    or an (answers, helps) pair. Returns (queries, labels a, labels b)."""
    queries, a, b = [], [], []
    for la, lb, count in cells:
        for _ in range(count):
            qid = f"q{len(queries):03d}"
            queries.append({"id": qid, "group": f"g{len(queries) % groups}", "side": side})
            for rows, label in ((a, la), (b, lb)):
                answers, helps = LABEL[label] if isinstance(label, str) else label
                rows.append({"query": qid, "answers": list(answers), "helps": list(helps)})
    return queries, {"labeller": "model-a", "labels": a}, {"labeller": "model-b", "labels": b}


# Twenty questions. A by B:
#               B answerable  B no_answer  B partial | A total
# A answerable       8            2            1     |   11
# A no_answer        1            6            0     |    7
# A partial          1            0            1     |    2
# B total           10            8            2     |   20
# The eight both call answerable: four with the same one concept, two where
# A adds a second concept (1 of 2 shared), one with no concept in common, one
# with two of four shared.
HAND = [
    ((["c1"], []), (["c1"], []), 4),
    ((["c1", "c2"], []), (["c1"], []), 2),
    ((["c1"], []), (["c2"], []), 1),
    ((["c1", "c2", "c3"], ["c7"]), (["c2", "c3", "c4"], []), 1),
    (ANS, NO, 2), (ANS, PART, 1), (NO, ANS, 1), (NO, NO, 6), (PART, ANS, 1), (PART, PART, 1),
]

# One hundred questions where no_answer dominates. A by B:
#               B answerable  B no_answer | A total
# A answerable       0            5       |    5
# A no_answer        5           90       |   95
DOMINANT = [(NO, NO, 90), (ANS, NO, 5), (NO, ANS, 5)]


class HandTable(unittest.TestCase):
    def setUp(self):
        self.r = g.agreement(*build(HAND), resamples=200)["all"]

    def test_table_and_agreed_counts(self):
        self.assertEqual(self.r["questions"], 20)
        self.assertEqual(self.r["table_a_by_b"], {
            ANS: {ANS: 8, NO: 2, PART: 1}, NO: {ANS: 1, NO: 6, PART: 0}, PART: {ANS: 1, NO: 0, PART: 1}})
        self.assertEqual(self.r["agreed"], {ANS: 8, NO: 6, PART: 1})

    def test_raw_agreement_is_15_of_20(self):
        self.assertAlmostEqual(self.r["measures"]["raw_agreement"], 0.75)

    def test_kappa(self):
        # Chance: (11*10 + 7*8 + 2*2) / 400 = 0.425. (0.75 - 0.425) / 0.575.
        self.assertAlmostEqual(self.r["measures"]["kappa"], 0.325 / 0.575)
        self.assertAlmostEqual(self.r["measures"]["kappa"], 0.5652, places=4)

    def test_exact_kappa_keeps_a_boundary_that_the_float_loses(self):
        # 18 questions, 16 agreed; chance (3*3 + 15*15) / 324. (288 - 234) / (324 - 234).
        pairs = [(ANS, ANS)] * 2 + [(ANS, NO), (NO, ANS)] + [(NO, NO)] * 14
        self.assertEqual(g.exact_kappa(pairs), Fraction(3, 5))
        self.assertLess(g.kappa(pairs), 0.6)
        self.assertEqual(g.exact_kappa(pairs[:-1]), Fraction(25, 42))
        self.assertIsNone(g.exact_kappa([(NO, NO)] * 4))
        self.assertIsNone(g.exact_kappa([]))

    def test_agreement_per_class(self):
        m = self.r["measures"]
        self.assertAlmostEqual(m["agreement_answerable"], 16 / 21)
        self.assertAlmostEqual(m["agreement_no_answer"], 12 / 15)
        self.assertAlmostEqual(m["agreement_partial"], 2 / 4)

    def test_overlap_of_the_answering_concepts(self):
        m = self.r["measures"]
        # (4 * 1 + 2 * 1/2 + 0 + 2/4) / 8
        self.assertAlmostEqual(m["answers_mean_jaccard"], 5.5 / 8)
        self.assertAlmostEqual(m["answers_same_set"], 4 / 8)
        self.assertAlmostEqual(m["answers_disjoint"], 1 / 8)
        self.assertEqual(len(self.r["answer_set_differences"]), 4)

    def test_every_dispute_is_listed_with_both_labels(self):
        d = self.r["disputes"]
        self.assertEqual(len(d), 5)
        self.assertEqual(sorted((x["a"], x["b"]) for x in d),
                         sorted([(ANS, NO), (ANS, NO), (ANS, PART), (NO, ANS), (PART, ANS)]))
        one = next(x for x in d if (x["a"], x["b"]) == (PART, ANS))
        self.assertEqual((one["a_answers"], one["a_helps"], one["b_answers"]), ([], ["c9"], ["c1"]))
        self.assertTrue(one["id"].startswith("q") and one["group"].startswith("g"))


class DominantClass(unittest.TestCase):
    def test_raw_agreement_is_high_and_kappa_is_below_zero(self):
        r = g.agreement(*build(DOMINANT), resamples=200)["all"]
        m = r["measures"]
        self.assertAlmostEqual(m["raw_agreement"], 0.90)
        # Chance: 0.95 * 0.95 + 0.05 * 0.05 = 0.905. (0.90 - 0.905) / 0.095.
        self.assertAlmostEqual(m["kappa"], -1 / 19)
        # The per-class numbers say what happened: they agree on what has no
        # answer and never on what has one.
        self.assertAlmostEqual(m["agreement_no_answer"], 180 / 190)
        self.assertEqual(m["agreement_answerable"], 0.0)
        self.assertIsNone(m["agreement_partial"])
        self.assertIsNone(m["answers_mean_jaccard"])
        self.assertEqual(r["agreed"][NO], 90)
        self.assertEqual(len(r["disputes"]), 10)

    def test_one_class_only_has_no_kappa(self):
        m = g.agreement(*build([(NO, NO, 12)]), resamples=50)["all"]
        self.assertEqual(m["measures"]["raw_agreement"], 1.0)
        self.assertIsNone(m["measures"]["kappa"])
        self.assertIsNone(m["intervals_95"]["kappa"])


class Intervals(unittest.TestCase):
    def two_groups(self):
        """Group g0 holds four agreed questions, g1 four disputed ones."""
        q, a, b = build([(NO, NO, 4), (ANS, NO, 4)])
        for i, row in enumerate(q):
            row["group"] = "g0" if i < 4 else "g1"
        return q, a, b

    def test_resampling_draws_whole_groups(self):
        # Two draws of two groups give raw agreement 1, 0.5, 0.5 or 0, each
        # pair equally likely, so 0 and 1 each hold a quarter of the draws
        # and the 95% interval is the whole range.
        r = g.agreement(*self.two_groups(), resamples=2000)["all"]
        self.assertEqual(r["measures"]["raw_agreement"], 0.5)
        self.assertEqual(r["intervals_95"]["raw_agreement"], [0.0, 1.0])
        self.assertEqual(r["groups"], 2)

    def test_questions_drawn_one_by_one_would_give_a_narrower_interval(self):
        q, a, b = self.two_groups()
        for row in q:
            row["group"] = row["id"]
        lo, hi = g.agreement(q, a, b, resamples=2000)["all"]["intervals_95"]["raw_agreement"]
        self.assertGreater(lo, 0.0)
        self.assertLess(hi, 1.0)

    def test_one_group_gives_no_spread_and_a_seed_repeats(self):
        q, a, b = build(HAND, groups=1)
        r = g.agreement(q, a, b, resamples=100)["all"]
        self.assertEqual(r["intervals_95"]["raw_agreement"], [0.75, 0.75])
        many = build(HAND, groups=7)
        self.assertEqual(g.agreement(*many, resamples=300, seed=5), g.agreement(*many, resamples=300, seed=5))
        lo, hi = g.agreement(*many, resamples=300, seed=5)["all"]["intervals_95"]["kappa"]
        self.assertLess(lo, 0.325 / 0.575)
        self.assertGreater(hi, 0.325 / 0.575)

    def test_percentile(self):
        self.assertEqual(g.percentile([1.0, 2.0, 3.0, 4.0, 5.0], 0.5), 3.0)
        self.assertAlmostEqual(g.percentile([0.0, 1.0], 0.025), 0.025)
        self.assertEqual(g.percentile([7.0], 0.975), 7.0)


class SidesAndInput(unittest.TestCase):
    def test_each_side_is_reported_on_its_own(self):
        q1, a1, b1 = build(HAND, side="calibration")
        q2, a2, b2 = build(DOMINANT, side="evaluation")
        for rows in (q2, a2["labels"], b2["labels"]):
            for row in rows:
                key = "id" if "id" in row else "query"
                row[key] = "e" + row[key]
        for row in q2:
            row["group"] = "e" + row["group"]
        out = g.agreement(q1 + q2, {"labeller": "model-a", "labels": a1["labels"] + a2["labels"]},
                          {"labeller": "model-b", "labels": b1["labels"] + b2["labels"]}, resamples=50)
        self.assertEqual(out["labellers"], {"a": "model-a", "b": "model-b"})
        self.assertAlmostEqual(out["sides"]["calibration"]["measures"]["raw_agreement"], 0.75)
        self.assertAlmostEqual(out["sides"]["evaluation"]["measures"]["kappa"], -1 / 19)
        self.assertEqual(out["all"]["questions"], 120)
        self.assertAlmostEqual(out["all"]["measures"]["raw_agreement"], 105 / 120)

    def test_class_follows_from_the_grades(self):
        self.assertEqual(g.class_of(["c1"], ["c2"]), ANS)
        self.assertEqual(g.class_of([], ["c2"]), PART)
        self.assertEqual(g.class_of([], []), NO)

    def test_bad_label_files_are_refused(self):
        q, a, b = build([(NO, NO, 3)])
        for change, message in [
            (lambda: a["labels"].pop(), "no label for q002"),
            (lambda: a["labels"].append({"query": "q000", "answers": [], "helps": []}), "labelled twice"),
            (lambda: a["labels"].__setitem__(0, {"query": "zz", "answers": [], "helps": []}), "unknown question"),
            (lambda: a["labels"].__setitem__(0, {"query": "q000", "answers": ["c1"], "helps": ["c1"]}),
             "names a concept twice"),
        ]:
            saved = json.loads(json.dumps(a["labels"]))
            change()
            with self.assertRaisesRegex(ValueError, message):
                g.agreement(q, a, b, resamples=10)
            a["labels"][:] = saved

    def test_a_label_without_two_lists_is_an_error_and_not_a_no_answer(self):
        q, a, b = build([(NO, NO, 3)])
        for row in ({}, {"answers": []}, {"helps": []}, {"answers": None, "helps": []}, {"answers": [], "helps": ""},
                    {"answers": "c1", "helps": []}, {"answers": {}, "helps": []}, {"answers": [], "helps": [1]}):
            broken = {"labeller": "model-a", "labels": [dict(row, query="q000"), *a["labels"][1:]]}
            for files in ((broken, b), (b, broken)):
                with self.assertRaisesRegex(ValueError, "question q000 needs `answers` and `helps`", msg=row):
                    g.agreement(q, *files, resamples=10)
        self.assertEqual(g.agreement(q, a, b, resamples=10)["all"]["agreed"][NO], 3)      # two empty lists are a label

    def test_command_line_writes_the_report(self):
        q, a, b = build(HAND)
        with tempfile.TemporaryDirectory() as d:
            paths = {n: str(Path(d) / f"{n}.json") for n in ("q", "a", "b", "out")}
            for n, v in (("q", q), ("a", a), ("b", b)):
                Path(paths[n]).write_text(json.dumps(v), encoding="utf-8")
            printed = io.StringIO()
            with contextlib.redirect_stdout(printed):
                code = g.main(["--queries", paths["q"], "--a", paths["a"], "--b", paths["b"],
                               "--out", paths["out"], "--resamples", "100"])
            self.assertEqual(code, 0)
            out = json.loads(Path(paths["out"]).read_text(encoding="utf-8"))
            self.assertAlmostEqual(out["all"]["measures"]["raw_agreement"], 0.75)
            self.assertIn("raw 0.750 [", printed.getvalue())
            self.assertIn("5 disputes", printed.getvalue())
            a["labels"].pop()
            Path(paths["a"]).write_text(json.dumps(a), encoding="utf-8")
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(g.main(["--queries", paths["q"], "--a", paths["a"], "--b", paths["b"],
                                         "--out", paths["out"]]), 2)


if __name__ == "__main__":
    unittest.main()
