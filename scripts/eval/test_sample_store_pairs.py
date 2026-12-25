"""#190: the pair sheet and its key are two files, however they are named.

    python3 -m unittest discover -s scripts/eval -p test_sample_store_pairs.py

The store here is made up in this file. No real store is read.
"""
import contextlib
import io
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import sample_store_pairs as m


class SheetAndKey(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.dir = Path(d.name)
        self.store, self.sheet = self.dir / "copy.db", self.dir / "sheet.json"
        con = sqlite3.connect(self.store)
        con.execute("CREATE TABLE concepts (id TEXT, session_id TEXT, content TEXT, embedding TEXT)")
        con.executemany("INSERT INTO concepts VALUES (?, 's', ?, ?)",
                        [("n1", "The press is cleaned every night.", "[1.0, 0.0]"),
                         ("n2", "The press is cleaned at night.", "[0.9, 0.1]")])
        con.commit()
        con.close()

    def run_main(self, out, key):
        err = io.StringIO()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
            try:
                code = m.main(["--store", str(self.store), "--session", "s", "--out", str(out), "--key", str(key)])
            except SystemExit as e:
                code = e.code
        return code, err.getvalue()

    def test_the_sheet_holds_texts_and_the_key_holds_cosines(self):
        key = self.dir / "key.json"
        self.assertEqual(self.run_main(self.sheet, key), (0, ""))
        sheet, k = (json.loads(p.read_text(encoding="utf-8")) for p in (self.sheet, key))
        self.assertEqual(len(sheet), 1)
        self.assertNotIn("cosine", json.dumps(sheet))
        self.assertEqual((k["pairs"][0]["id"], k["pairs"][0]["cosine"]), (sheet[0]["id"], 0.9939))

    def test_two_names_of_one_file_are_not_two_files(self):
        def refused(out, key):
            code, err = self.run_main(out, key)
            self.assertEqual(code, 2, (out, key))
            self.assertIn("--out and --key must be two files", err)
        (self.dir / "in").mkdir()
        for alias in (str(self.sheet), f"{self.dir}/./sheet.json", f"{self.dir}/in/../sheet.json"):
            refused(self.sheet, alias)
            refused(alias, self.sheet)
        self.assertFalse(self.sheet.exists())
        self.sheet.write_text("filled in by hand", encoding="utf-8")
        (self.dir / "symbolic.json").symlink_to(self.sheet)
        (self.dir / "hard.json").hardlink_to(self.sheet)
        for alias in ("symbolic.json", "hard.json"):
            refused(self.sheet, self.dir / alias)
        self.assertEqual(self.sheet.read_text(encoding="utf-8"), "filled in by hand")


if __name__ == "__main__":
    unittest.main()
