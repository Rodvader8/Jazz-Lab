"""Bring your own instruments: a folder of note-named WAVs becomes a Multi Sampler patch.

The samples are synthesised sine waves, so no recording is needed. The pitch
checks need numpy and are skipped without it:

    PYTHONDONTWRITEBYTECODE=1 .venv/bin/python -m unittest tests.test_import_instrument
"""
from __future__ import annotations

import json
import math
import struct
import sys
import tempfile
import unittest
import wave
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import patches as bi  # noqa: E402
import import_instrument as II  # noqa: E402

sys.path.insert(0, str(ROOT))
try:
    from app import main as M
except Exception:  # noqa: BLE001 - FastAPI not installed here
    M = None
try:
    import numpy  # noqa: F401
    HAVE_NUMPY = True
except ImportError:
    HAVE_NUMPY = False

NOTES = {"C3": 48, "E3": 52, "G3": 55, "C4": 60, "E4": 64}


def write_sine(path: Path, midi: float, seconds: float = 1.0, sr: int = 44100) -> None:
    f = 440.0 * 2 ** ((midi - 69) / 12)
    n = int(sr * seconds)
    frames = b"".join(struct.pack("<h", int(12000 * math.sin(2 * math.pi * f * i / sr))) for i in range(n))
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(sr)
        w.writeframes(frames)


class ImportInstrument(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.out = self.tmp / "instruments"
        for attr, sub in (("OUT", ""), ("PRESETS", "multi_sampler"), ("SAMPLES", "samples")):
            p = mock.patch.object(bi, attr, self.out / sub if sub else self.out)
            p.start(); self.addCleanup(p.stop)

    def folder(self, label_shift: int = 0, name: str = "Sines") -> Path:
        """Notes sound at NOTES, but are named `label_shift` semitones lower."""
        d = self.tmp / name
        d.mkdir()
        for note, midi in NOTES.items():
            label = bi.note_name(midi - label_shift)
            write_sine(d / f"Sine_{label}.wav", midi)
        return d

    def test_builds_a_patch_the_engine_format_expects(self) -> None:
        r = II.import_folder(self.folder(), measure=False)
        self.assertEqual(r["name"], "User Sines")
        patch = json.loads(Path(r["path"]).read_text())
        self.assertEqual((patch["kind"], len(patch["params"]), len(patch["samples"])), ("MultiSampler", 103, 48))
        self.assertEqual(sorted(int(patch["params"][i * 6 + 2]) for i in range(5)), sorted(NOTES.values()))
        self.assertEqual(bi.verify(patch), [])
        for s in patch["samples"]:
            if s:
                self.assertTrue((self.out / s).is_file())
                self.assertTrue(s.startswith("samples/user/Sines/"))

    def test_zones_cover_the_keyboard_without_gaps(self) -> None:
        patch = json.loads(Path(II.import_folder(self.folder(), measure=False)["path"]).read_text())
        zones = sorted((patch["params"][i * 6], patch["params"][i * 6 + 1]) for i in range(5))
        self.assertEqual(zones[0][0], 0)
        self.assertEqual(zones[-1][1], 127)
        for (_, hi), (lo, _) in zip(zones, zones[1:]):
            self.assertEqual(lo, hi + 1)

    def test_more_than_sixteen_files_are_thinned_not_refused(self) -> None:
        d = self.tmp / "Many"
        d.mkdir()
        for midi in range(40, 60):
            write_sine(d / f"Many_{bi.note_name(midi)}.wav", midi, seconds=0.2)
        r = II.import_folder(d, measure=False)
        self.assertEqual((r["files"], r["zones"]), (20, 16))

    def test_refuses_what_it_cannot_map_and_says_why(self) -> None:
        d = self.tmp / "Bad"
        d.mkdir()
        write_sine(d / "kick.wav", 40, 0.2)
        write_sine(d / "snare.wav", 50, 0.2)
        with self.assertRaisesRegex(II.InstrumentError, "need at least 2"):
            II.import_folder(d)
        with self.assertRaisesRegex(II.InstrumentError, "not a folder"):
            II.import_folder(self.tmp / "nope")
        self.assertFalse((self.out / "multi_sampler").exists(), "a refused folder must leave no patch behind")

    def test_a_name_cannot_escape_the_instruments_folder(self) -> None:
        self.assertEqual(II.patch_name("../../etc/x"), "User etc x")
        self.assertEqual(II.patch_name("User Rhodes"), "User Rhodes")
        with self.assertRaises(II.InstrumentError):
            II.patch_name("///")

    @unittest.skipUnless(HAVE_NUMPY, "pitch measurement needs numpy")
    def test_correct_names_are_left_alone(self) -> None:
        r = II.import_folder(self.folder())
        self.assertEqual(r["shift"], 0, r["pitch"])
        self.assertTrue(r["pitch"].startswith("checked"), r["pitch"])

    @unittest.skipUnless(HAVE_NUMPY, "pitch measurement needs numpy")
    def test_names_an_octave_low_are_corrected(self) -> None:
        r = II.import_folder(self.folder(label_shift=12, name="LowNames"))
        self.assertEqual(r["shift"], 12, r["pitch"])
        patch = json.loads(Path(r["path"]).read_text())
        self.assertEqual(sorted(int(patch["params"][i * 6 + 2]) for i in range(5)), sorted(NOTES.values()))

    def test_without_numpy_it_still_builds_and_says_the_pitch_was_not_checked(self) -> None:
        with mock.patch.dict(sys.modules, {"build_library": None}):
            r = II.import_folder(self.folder(name="NoNumpy"))
        self.assertTrue(r["pitch"].startswith("not checked"), r["pitch"])

    @unittest.skipIf(M is None, "needs FastAPI")
    def test_the_app_endpoint_builds_and_refuses(self) -> None:
        from fastapi import HTTPException
        r = M.import_instrument_folder({"folder": str(self.folder(name="Web")), "name": "Web Sines"})
        self.assertEqual((r["name"], r["zones"]), ("User Web Sines", 5))
        self.assertTrue(Path(r["path"]).is_file())
        for bad in ({}, {"folder": str(self.tmp / "missing")}):
            with self.assertRaises(HTTPException) as ctx:
                M.import_instrument_folder(bad)
            self.assertEqual(ctx.exception.status_code, 400)


if __name__ == "__main__":
    unittest.main()
