"""Chord-grid charts (PDF text layer or plain text) read into Jazz Lab songs.

The fixtures in tests/fixtures/pdfchart/ were made for this project (autumn.pdf
is typed text; scan.pdf is a picture of it, with no text layer). Reading a PDF
needs pdftotext (poppler-utils); those tests skip without it. The endpoint test
needs the app's environment (FastAPI).
"""
from __future__ import annotations

import base64
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT))
from jazzlab import pdfchart as P  # noqa: E402

try:
    from app import main as M
except Exception:  # noqa: BLE001 - FastAPI not installed here
    M = None

FIX = ROOT / "tests" / "fixtures" / "pdfchart"
POPPLER = shutil.which("pdftotext") is not None

AUTUMN = """Autumn Leaves                      Key: Gm   Tempo: 120   4/4
Joseph Kosma

A  |: Cm7 | F7 | Bbmaj7 | Ebmaj7 |
   | Am7b5 | D7b9 | Gm7 | % :|
B  | Am7b5 | D7b9 | Gm7 | Gm7 |
   | Cm7 | F7 | Bbmaj7 | Ebmaj7 |
   | Am7b5 | D7b9 | Gm6 | Gm6 |]
"""


class ChordNames(unittest.TestCase):
    def test_the_usual_ways_of_printing_a_chord(self):
        for printed, ireal in {
            "Dm7": "D-7", "D-7": "D-7", "Dmin7": "D-7", "Dmi7": "D-7", "C△7": "C^7", "CΔ7": "C^7",
            "Cmaj7": "C^7", "CM7": "C^7", "Cmaj7#11": "C^7#11", "Bø": "Bh", "Bm7b5": "Bh7", "Bø7": "Bh7",
            "C°7": "Co7", "Cdim7": "Co7", "Caug": "C+", "G7(b9)": "G7b9", "Bb7": "Bb7", "F#m": "F#-",
            "E♭maj7": "Ebmaj7".replace("maj7", "^7"), "C/E": "C/E", "Dm7/G": "D-7/G", "G7sus4": "G7sus4",
        }.items():
            self.assertEqual(P.chord_to_ireal(printed), ireal, printed)

    def test_words_are_not_chords(self):
        for word in ("Fine", "Coda", "Intro", "swing", "A.", "1.", "x4", "Key:"):
            self.assertIsNone(P.chord_to_ireal(word), word)


class Grid(unittest.TestCase):
    def test_a_whole_chart(self):
        s = P.parse_text(AUTUMN, "autumn.txt")
        self.assertEqual((s["title"], s["composer"], s["key"], s["tempo"], s["meter"]),
                         ("Autumn Leaves", "Joseph Kosma", "g", 120, "4/4"))
        self.assertEqual(s["bars"], 28)                       # 8 repeated + 12
        self.assertEqual([x["label"] for x in s["sections"]], ["A", "A", "B"])
        self.assertEqual([c["symbol"] for c in s["chords"]][:4], ["C-7", "F7", "Bbmaj7", "Ebmaj7"])
        self.assertEqual(s["import_report"]["problems"], [])
        self.assertTrue(s["source"].startswith("PDF chart"))

    def test_percent_repeats_the_bar_and_two_chords_share_a_bar(self):
        s = P.parse_text("T\n| Dm7 G7 | % | Cmaj7 |", "t")
        self.assertEqual([(c["symbol"], c["beat"], c["beats"]) for c in s["chords"]],
                         [("D-7", 0, 2), ("G7", 2, 2), ("D-7", 4, 2), ("G7", 6, 2), ("Cmaj7", 8, 4)])

    def test_endings_follow_the_repeat(self):
        s = P.parse_text("| Cmaj7 | Dm7 | [1. G7 :| [2. Cmaj7 |]", "t")
        self.assertEqual([c["symbol"] for c in s["chords"]], ["Cmaj7", "D-7", "G7", "Cmaj7", "D-7", "Cmaj7"])

    def test_section_labels_and_no_chord(self):
        s = P.parse_text("[A] | Cmaj7 | N.C. |\nBridge\n| G7 | Cmaj7 |", "t")
        self.assertEqual([x["label"] for x in s["sections"]], ["A", "B"])
        self.assertEqual(s["bars"], 4)

    def test_a_chord_at_the_start_of_a_bar_is_not_a_section(self):
        s = P.parse_text("A | Dm7 | G7 |", "t")
        self.assertEqual(s["sections"], [])
        self.assertEqual(s["chords"][0]["symbol"], "A")

    def test_a_missing_key_is_guessed_and_said(self):
        s = P.parse_text("| Dm7 | G7 | Cmaj7 |", "t")
        self.assertEqual(s["key"], "C")
        self.assertTrue(any("no key printed" in n for n in s["import_report"]["notes"]))

    def test_directions_are_noted_not_followed_and_not_called_problems(self):
        s = P.parse_text("| Cmaj7 | G7 | D.S. al Fine", "t")
        self.assertEqual(s["import_report"]["problems"], [])
        self.assertTrue(any("D.S." in n for n in s["import_report"]["notes"]))

    def test_it_refuses_what_has_no_grid(self):
        with self.assertRaisesRegex(P.ChartError, "no chord grid"):
            P.parse_text("Dm7        G7\nSome words to a song", "t")

    def test_it_builds_into_a_playable_project(self):
        import build_project
        s = P.parse_text(AUTUMN, "autumn.txt")
        self.assertTrue(build_project.build(s, s["tempo"]))


@unittest.skipUnless(POPPLER, "needs pdftotext (poppler-utils)")
class RealPdf(unittest.TestCase):
    def test_a_text_pdf_reads_like_the_text(self):
        s = P.read_pdf(FIX / "autumn.pdf")
        self.assertEqual((s["title"], s["key"], s["bars"]), ("Autumn Leaves", "g", 28))
        self.assertEqual(s["import_report"]["problems"], [])

    def test_a_scan_is_refused_with_the_reason(self):
        with self.assertRaisesRegex(P.ChartError, "no text layer"):
            P.read_pdf(FIX / "scan.pdf")


@unittest.skipIf(M is None or not POPPLER, "needs FastAPI and pdftotext")
class InTheApp(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        saved = M.IMPORTED
        M.IMPORTED = Path(tmp.name)
        self.addCleanup(setattr, M, "IMPORTED", saved)

    def test_a_pdf_upload_is_imported_and_a_scan_refused(self):
        from fastapi import HTTPException
        data = base64.b64encode((FIX / "autumn.pdf").read_bytes()).decode()
        r = M.import_pdf_chart({"name": "autumn.pdf", "data": data})
        self.assertEqual(r["imported"][0]["bars"], 28)
        self.assertTrue(r["imported"][0]["analysed"] or not M.analysis.load_model())
        self.assertIn("Autumn Leaves", r["imported"][0]["title"])     # "(PDF)" is added only on a clash
        with self.assertRaises(HTTPException) as ctx:
            M.import_pdf_chart({"name": "scan.pdf", "data": base64.b64encode((FIX / "scan.pdf").read_bytes()).decode()})
        self.assertEqual(ctx.exception.status_code, 400)

    def test_pasted_text_is_imported(self):
        r = M.import_pdf_chart({"text": "Blue Thing\n| Cm7 | Fm7 | G7 | Cm7 |"})
        self.assertEqual((r["imported"][0]["title"], r["imported"][0]["bars"]), ("Blue Thing", 4))


if __name__ == "__main__":
    unittest.main()
