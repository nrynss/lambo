"""#190: the ledger sheet shows query text only, in an order no score chose.

    python3 -m unittest discover -s scripts/eval -p test_ledger_misses.py

The ledger here is made up in this file. No real ledger is read.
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
import ledger_misses as m


def recall(query, session="alpha", hits=(), hit_count=None, **extra):
    """One ledger line; `hits` is (content, cosine or None) pairs."""
    e = {"v": 1, "kind": "call", "tool": "lambo_recall", "query": query,
         "hits": [{"node_id": f"n{i}", "content": text, "score": 0.5,
                   "legs": {} if cos is None else {"vector_cosine": cos}}
                  for i, (text, cos) in enumerate(hits)], **extra}
    e["hit_count"] = len(hits) if hit_count is None else hit_count
    if session is not None:
        e["session"] = session
    return json.dumps(e)


LEDGER = [
    recall("[work project=p repo=none ticket=7 objective=o] how is the lease renewed",
           hits=[("HIT-TEXT-ONE", 0.91), ("HIT-TEXT-TWO", 0.42)]),
    recall("how is the lease renewed", hits=[("HIT-TEXT-TWO", 0.31)]),
    recall("what is the vector width", hits=[]),
    recall("which port does the writer use", hits=[("HIT-TEXT-THREE", None)]),
    recall("[work project=p repo=none ticket=none objective=o]"),
    recall("a query of another project", session="beta", hits=[("OTHER-PROJECT-HIT", 0.99)]),
    recall("a query with no session", session=None, hits=[("UNSTAMPED-HIT", 0.99)]),
    json.dumps({"kind": "call", "tool": "lambo_derive", "session": "alpha", "query": "not a recall"}),
    json.dumps({"kind": "stats", "session": "alpha"}),
    '{"kind": "call", "tool": "lambo_recall", "session": "alpha", "query": "torn li',
]


def run(lines, session="alpha", seed=190):
    with tempfile.TemporaryDirectory() as d:
        ledger, out, key = (str(Path(d) / n) for n in ("calls.jsonl", "sheet.json", "key.json"))
        Path(ledger).write_text("\n".join(lines) + "\n", encoding="utf-8")
        with contextlib.redirect_stdout(io.StringIO()):
            code = m.main(["--ledger", ledger, "--session", session, "--out", out, "--key", key,
                           "--seed", str(seed)])
        return code, Path(out).read_text(encoding="utf-8"), json.loads(Path(key).read_text(encoding="utf-8"))


class Sheet(unittest.TestCase):
    def test_a_row_holds_the_query_and_empty_labels_and_nothing_else(self):
        code, text, _ = run(LEDGER)
        self.assertEqual(code, 0)
        sheet = json.loads(text)
        for row in sheet:
            self.assertEqual(set(row), {"id", "query", "label", "private", "note"})
            self.assertIsNone(row["label"])
            self.assertIsNone(row["private"])
        self.assertEqual(sorted(r["query"] for r in sheet),
                         ["how is the lease renewed", "what is the vector width",
                          "which port does the writer use"])

    def test_no_score_hit_or_rank_reaches_the_sheet(self):
        _, text, _ = run(LEDGER)
        for leaked in ("HIT-TEXT", "0.91", "0.42", "0.31", "cosine", "hit", "score", "rank", "times",
                       "legs", "node"):
            self.assertNotIn(leaked, text)

    def test_only_the_named_session_is_read(self):
        _, text, key = run(LEDGER)
        self.assertNotIn("another project", text)
        self.assertNotIn("no session", text)
        self.assertNotIn("OTHER-PROJECT", json.dumps(key))
        self.assertNotIn("beta", json.dumps(key))
        self.assertEqual(key["counts"]["recalls_in_other_sessions"], 1)
        self.assertEqual(key["counts"]["recalls_without_session"], 1)
        self.assertEqual(key["counts"]["recalls_in_session"], 5)
        self.assertEqual(key["counts"]["unparseable"], 1)
        _, other, _ = run(LEDGER, session="beta")
        self.assertEqual([r["query"] for r in json.loads(other)], ["a query of another project"])

    def test_the_work_tag_is_cut_and_a_bare_tag_is_no_query(self):
        _, text, key = run(LEDGER)
        self.assertNotIn("[work", text)
        self.assertNotIn("objective", text)
        self.assertEqual(key["counts"]["only_a_work_tag"], 1)
        self.assertEqual(m.strip_work_tag("  [work a=b] [WORK c=d]  ask this [work x=y] "),
                         "ask this [work x=y]")

    def test_only_the_work_tag_is_cut_and_other_brackets_stay(self):
        for query in ("[work-around for the lease] is it still needed", "[workflow] stays",
                      "[working notes] stay", "[work] stays", "[work around the lease] stays",
                      "[work-around a=b] stays", "[work_item id=7] stays", "why [work a=b] in the middle"):
            self.assertEqual(m.strip_work_tag(query), query)
        self.assertEqual(m.strip_work_tag("[work a=b] [work-around for the lease] is it still needed"),
                         "[work-around for the lease] is it still needed")
        self.assertEqual(m.strip_work_tag("[work project=p repo=none ticket=o/r#7 objective=two words] ask"), "ask")
        _, text, _ = run([recall("[work-around for the lease] is it still needed")])
        self.assertEqual([r["query"] for r in json.loads(text)], ["[work-around for the lease] is it still needed"])

    def test_the_key_holds_what_the_sheet_leaves_out(self):
        _, text, key = run(LEDGER)
        ids = {r["query"]: r["id"] for r in json.loads(text)}
        self.assertEqual(set(key["queries"]), set(ids.values()))
        lease = key["queries"][ids["how is the lease renewed"]]
        self.assertEqual(lease, {"times": 2, "hit_counts": [2, 1], "best_vector_cosines": [0.91, 0.31]})
        self.assertEqual(key["queries"][ids["what is the vector width"]],
                         {"times": 1, "hit_counts": [0], "best_vector_cosines": [None]})
        self.assertNotIn("HIT-TEXT", json.dumps(key))
        self.assertEqual((key["session"], key["seed"], key["distinct_queries"]), ("alpha", 190, 3))


class Order(unittest.TestCase):
    QUERIES = [f"question number {i:02d}" for i in range(40)]

    def lines(self, cosine_of, order):
        return [recall(self.QUERIES[i], hits=[("h", cosine_of(i))]) for i in order]

    def test_the_order_is_the_seeds_and_no_score_or_ledger_order_moves_it(self):
        rising = self.lines(lambda i: round(0.30 + i / 100, 2), range(40))
        falling = self.lines(lambda i: round(0.70 - i / 100, 2), reversed(range(40)))
        a = [r["query"] for r in json.loads(run(rising)[1])]
        b = [r["query"] for r in json.loads(run(falling)[1])]
        self.assertEqual(a, b)
        expected = sorted(self.QUERIES)
        random.Random(190).shuffle(expected)
        self.assertEqual(a, expected)
        self.assertNotEqual(a, sorted(self.QUERIES))
        self.assertNotEqual(a, [r["query"] for r in json.loads(run(rising, seed=191)[1])])

    def test_ids_come_from_the_text_alone(self):
        rising = self.lines(lambda i: 0.5, range(40))
        one = {r["query"]: r["id"] for r in json.loads(run(rising)[1])}
        two = {r["query"]: r["id"] for r in json.loads(run(rising, seed=7)[1])}
        self.assertEqual(one, two)
        self.assertEqual(len(set(one.values())), 40)

    def test_sheet_and_key_must_be_two_files(self):
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            m.main(["--ledger", "x", "--session", "s", "--out", "same.json", "--key", "same.json"])

    def test_two_names_of_one_file_are_not_two_files(self):
        with tempfile.TemporaryDirectory() as d:
            ledger, sheet, inner = Path(d) / "calls.jsonl", Path(d) / "sheet.json", Path(d) / "in"
            ledger.write_text("\n".join(LEDGER) + "\n", encoding="utf-8")
            inner.mkdir()

            def refused(out, key):
                err = io.StringIO()
                with self.assertRaises(SystemExit, msg=(out, key)), contextlib.redirect_stderr(err), \
                        contextlib.redirect_stdout(io.StringIO()):
                    m.main(["--ledger", str(ledger), "--session", "alpha", "--out", out, "--key", key])
                self.assertIn("--out and --key must be two files", err.getvalue())
            for alias in (f"{d}/./sheet.json", f"{d}/in/../sheet.json"):       # neither file exists yet
                refused(str(sheet), alias)
                refused(alias, str(sheet))
            self.assertFalse(sheet.exists())
            sheet.write_text("filled in by hand", encoding="utf-8")
            (inner / "symbolic.json").symlink_to(sheet)
            (inner / "hard.json").hardlink_to(sheet)
            for alias in ("symbolic.json", "hard.json"):
                refused(str(sheet), str(inner / alias))
            self.assertEqual(sheet.read_text(encoding="utf-8"), "filled in by hand")


if __name__ == "__main__":
    unittest.main()
