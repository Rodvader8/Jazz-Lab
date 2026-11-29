"""Importing charts through the app: read, analyse, list, play, remove.

Needs the app's environment (FastAPI); run it with .venv/bin/python -m unittest.
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
try:
    from app import main as M
except Exception:  # noqa: BLE001
    M = None

FIXTURE = ROOT / "tests" / "fixtures" / "ireal" / "starter_playlist.html"    # made from the starter tunes
MODEL = (ROOT / "data" / "analysis" / "model.json").exists()


@unittest.skipIf(M is None, "needs FastAPI")
@unittest.skipUnless(FIXTURE.exists(), "needs the starter-tune iReal fixture")
class ImportFlow(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self._saved = (M.IMPORTED, M.PROJECTS, M._imported)
        M.IMPORTED, M.PROJECTS, M._imported = Path(self._tmp.name) / "imported", Path(self._tmp.name) / "projects", ((), [])
        self.text = FIXTURE.read_text(errors="replace")

    def tearDown(self):
        M.IMPORTED, M.PROJECTS, M._imported = self._saved
        self._tmp.cleanup()

    def test_a_playlist_imports_and_is_listed(self):
        r = M.import_charts({"text": self.text})
        self.assertEqual(len(r["imported"]), 14)
        self.assertEqual(r["failed"], [])
        listed = M.tunes(q="", collection=M.DEFAULT_COLLECTION, limit=5000)["tunes"]
        self.assertEqual(sum(1 for t in listed if t["source"] == "imported"), 14)

    @unittest.skipUnless(MODEL, "needs the trained analyser")
    def test_imported_charts_are_analysed(self):
        for t in M.import_charts({"text": self.text})["imported"]:
            self.assertTrue(t["analysed"], t["title"])
        song = M.find("Test")
        self.assertTrue(all(c["function"] and c["scale"] for c in song["chords"] if c["root"]))

    def test_a_title_that_clashes_with_the_library_never_hides_it(self):
        r = M.import_charts({"text": self.text})
        titles = [t["title"] for t in r["imported"]]
        self.assertIn("Imagination (iReal)", titles)
        self.assertEqual(M.find("Imagination")["title"].upper(), "IMAGINATION")     # the Library's, still
        self.assertTrue(M.find("Imagination (iReal)").get("ireal"))

    def test_importing_twice_does_not_duplicate(self):
        M.import_charts({"text": self.text})
        M.import_charts({"text": self.text})
        self.assertEqual(len(list(M.IMPORTED.glob("*.json"))), 14)

    @unittest.skipIf(M is None or M.R is None or not M.PICKER.exists(), "needs styles")
    def test_an_imported_chart_plays_in_a_style_and_in_another_key(self):
        M.import_charts({"text": self.text})
        song = M.find("Test")                                   # a 3/4 chart
        style = M.styles_list(3)["groups"][0]["styles"][0]["name"]
        for key in ("", "F"):
            path = M.build_style_project(song, M.DEFAULT_COLLECTION, key, style, 1)
            self.assertTrue(json.loads(path.read_text())["song"]["tracks"], f"{style} in {key or 'as written'}")

    def test_nothing_to_import_is_a_clear_error(self):
        with self.assertRaises(M.HTTPException) as e:
            M.import_charts({"text": "   "})
        self.assertEqual(e.exception.status_code, 400)

    def test_an_imported_chart_can_be_removed_but_a_library_tune_cannot(self):
        M.import_charts({"text": self.text})
        self.assertTrue(M.remove_import("Test")["ok"])
        with self.assertRaises(M.HTTPException):
            M.find("Test")
        with self.assertRaises(M.HTTPException):
            M.remove_import("Blues in F")


if __name__ == "__main__":
    unittest.main()
