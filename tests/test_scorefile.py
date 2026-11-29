"""MusicXML, MIDI and Guitar Pro files read into Jazz Lab songs.

Fixtures (tests/fixtures/scorefile/) were made for this project: a ii-V-I in C as MIDI
and as two Guitar Pro files (with and without chord names), and a MusicXML with chord
symbols, a repeat and two endings. Guitar Pro tests need pyguitarpro and skip without it;
the endpoint test needs the app's environment (FastAPI).
"""
from __future__ import annotations

import base64
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT))
from jazzlab import ireal, scorefile as S  # noqa: E402

try:
    import guitarpro  # noqa: F401
    HAVE_GP = True
except ImportError:
    HAVE_GP = False
try:
    from app import main as M
except Exception:  # noqa: BLE001 - FastAPI not installed here
    M = None

FIX = ROOT / "tests" / "fixtures" / "scorefile"


def symbols(song: dict) -> list[str]:
    return [c["symbol"] for c in song["chords"]]


class ChordSpelling(unittest.TestCase):
    def test_guitar_pro_chord_names(self):
        for gp, want in {"Gm7": "G-7", "Bb7M": "Bb^7", "Dm9": "D-9", "A7#5#9": "A7#5#9", "F6add9": "F6add9",
                         "Db79-": "Db7b9", "Bb7M/5-": "Bb^7b5", "Cm7M": "C-^7", "C7/9+": "C7#9", "C": "C", "Fm7/Bb": "F-7/Bb", "Ebdim": "Ebo", "G7sus4": "G7sus4"}.items():
            got = S.gp_chord_name(gp)
            self.assertEqual(got, want, gp)

    def test_every_quality_the_inference_can_name_is_one_the_importer_reads_back(self):
        from jazzlab.scales import CHORD
        for q, spelled in S._IREAL.items():
            self.assertEqual(ireal.map_quality(spelled)[0], q, f"{q!r} -> {spelled!r}")
        self.assertEqual(set(S._IREAL), set(CHORD))

    def test_key_from_fifths(self):
        self.assertEqual((S._key_from_fifths(0, False), S._key_from_fifths(-3, True), S._key_from_fifths(2, False)),
                         ("C", "C-", "D"))


class MusicXml(unittest.TestCase):
    def test_chord_symbols_repeats_and_endings(self):
        s = S.read_file(FIX / "turnaround.musicxml")
        self.assertEqual((s["title"], s["composer"], s["key"], s["tempo"], s["bars"]),
                         ("Turnaround Test", "Test Composer", "C", 140, 6))
        self.assertEqual(symbols(s), ["D-7", "E-7b5", "A7", "D-7", "E-7b5", "A7", "Cmaj7"])
        self.assertEqual([c["beat"] for c in s["chords"]], [0, 4, 6, 8, 16, 18, 20])
        self.assertEqual(s["import_report"]["problems"], [])

    def test_a_non_music_xml_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            f = Path(tmp) / "x.xml"
            f.write_text("<ps><p/></ps>")
            with self.assertRaisesRegex(S.ScoreError, "isn't a MusicXML"):
                S.read_file(f)

    def test_a_compressed_mxl_reads_the_same(self):
        import zipfile
        with tempfile.TemporaryDirectory() as tmp:
            f = Path(tmp) / "t.mxl"
            with zipfile.ZipFile(f, "w") as z:
                z.writestr("META-INF/container.xml", "<container/>")
                z.writestr("score.xml", (FIX / "turnaround.musicxml").read_text())
            self.assertEqual(symbols(S.read_file(f)), symbols(S.read_file(FIX / "turnaround.musicxml")))


class Midi(unittest.TestCase):
    def test_chords_are_worked_out_from_the_notes(self):
        s = S.read_file(FIX / "changes.mid")
        self.assertEqual((s["tempo"], s["key"], s["meter"]), (120, "C", "4/4"))
        self.assertEqual(symbols(s), ["D-7", "G7", "Cmaj7"])
        self.assertTrue(any("worked out from the notes" in n for n in s["import_report"]["notes"]))

    def test_it_reads_the_real_thing(self):
        sc = S.read_score(FIX / "changes.mid")
        self.assertEqual((len(sc.bars), len(sc.notes)), (4, 20))

    def test_junk_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            f = Path(tmp) / "x.mid"
            f.write_bytes(b"not midi at all")
            with self.assertRaisesRegex(S.ScoreError, "not a MIDI"):
                S.read_file(f)


@unittest.skipUnless(HAVE_GP, "needs pyguitarpro")
class GuitarPro(unittest.TestCase):
    def test_chord_names_in_the_file_are_used(self):
        s = S.read_file(FIX / "changes_named.gp5")
        self.assertEqual(symbols(s), ["D-7", "G7", "Cmaj7"])
        self.assertTrue(any("chord symbols in the file" in n for n in s["import_report"]["notes"]))

    def test_without_names_it_works_them_out(self):
        s = S.read_file(FIX / "changes_plain.gp5")
        self.assertEqual(symbols(s), ["D-7", "G7", "Cmaj7"])
        self.assertTrue(any("worked out" in n for n in s["import_report"]["notes"]))

    def test_the_newer_formats_are_refused_with_the_way_out(self):
        with self.assertRaisesRegex(S.ScoreError, "save it as .gp5"):
            S.read_guitarpro(Path("x.gpx"))

    def test_junk_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            f = Path(tmp) / "x.gp5"
            f.write_bytes(b"\x00" * 40)
            with self.assertRaises(S.ScoreError):
                S.read_file(f)


class Inference(unittest.TestCase):
    def notes(self, pcs, bass):
        return [(0.0, 4.0, bass)] + [(0.0, 4.0, 60 + p) for p in pcs]

    def test_the_common_jazz_chords(self):
        for pcs, bass, want in [([0, 4, 7, 11], 36, "C^7"), ([0, 3, 7, 10], 38, "D-7"), ([0, 4, 7, 10], 43, "G7"),
                                ([0, 3, 6, 10], 35, "Bh7"), ([0, 4, 8, 10], 43, "G7#5")]:
            sc = S.Score(bars=[S.Bar(0.0)], notes=[(0.0, 4.0, bass)] + [(0.0, 4.0, 60 + (bass % 12) + p) for p in pcs])
            self.assertEqual(S.infer_chords(sc)[0][1], want)

    def test_silence_holds_the_previous_chord(self):
        sc = S.Score(bars=[S.Bar(0.0), S.Bar(4.0)], notes=[(0.0, 4.0, 48), (0.0, 4.0, 64), (0.0, 4.0, 67)])
        self.assertEqual([c for _, c in S.infer_chords(sc)], ["C", "C"])

    def test_a_fast_change_inside_a_bar_is_split(self):
        notes = [(0.0, 2.0, 38), (0.0, 2.0, 60), (0.0, 2.0, 65), (0.0, 2.0, 69),
                 (2.0, 2.0, 43), (2.0, 2.0, 59), (2.0, 2.0, 62), (2.0, 2.0, 65)]
        sc = S.Score(bars=[S.Bar(0.0)], notes=notes)
        self.assertEqual([c for _, c in S.infer_chords(sc)], ["D-7", "G7"])

    def test_no_notes_and_no_symbols_is_refused(self):
        with self.assertRaisesRegex(S.ScoreError, "no chord symbols and no notes"):
            S.to_song(S.Score(bars=[S.Bar(0.0)]))


class DispatchAndApp(unittest.TestCase):
    def test_unknown_extension(self):
        with self.assertRaisesRegex(S.ScoreError, "don't know how to read"):
            S.read_score("thing.docx")

    def test_it_builds_into_a_playable_project(self):
        import build_project
        s = S.read_file(FIX / "turnaround.musicxml")
        self.assertTrue(build_project.build(s, s["tempo"]))

    @unittest.skipIf(M is None, "needs FastAPI")
    def test_the_endpoint(self):
        from fastapi import HTTPException
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        saved = M.IMPORTED
        M.IMPORTED = Path(tmp.name)
        self.addCleanup(setattr, M, "IMPORTED", saved)
        data = base64.b64encode((FIX / "turnaround.musicxml").read_bytes()).decode()
        r = M.import_score_file({"name": "turnaround.musicxml", "data": data})
        self.assertEqual((r["imported"][0]["title"], r["imported"][0]["bars"]), ("Turnaround Test", 6))
        with self.assertRaises(HTTPException) as ctx:
            M.import_score_file({"name": "x.mid", "data": base64.b64encode(b"nope").decode()})
        self.assertEqual(ctx.exception.status_code, 400)
        with self.assertRaises(HTTPException):
            M.import_score_file({})


if __name__ == "__main__":
    unittest.main()
