"""Transposing: every starter tune into all twelve keys, roots moved by exactly the interval."""
import json
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from jazzlab.notation import PITCH_CLASS  # noqa: E402
from jazzlab.transpose import KEYS, interval, transpose  # noqa: E402

TUNES = json.loads((ROOT / "data" / "collections" / "starter.json").read_text())
FUNCTIONS = json.loads((ROOT / "data" / "functions.json").read_text())


class EveryKey(unittest.TestCase):
    def test_every_starter_tune_in_every_key(self):
        for song in TUNES:
            for key in KEYS:
                target = key.lower() if song["key"][0].islower() else key
                out = transpose(song, target, FUNCTIONS)
                shift = interval(song["key"], target)
                for a, b in zip(song["chords"], out["chords"]):
                    if not a["root"]:
                        continue
                    self.assertEqual((PITCH_CLASS[b["root"]] - PITCH_CLASS[a["root"]]) % 12, shift,
                                     (song["title"], key, a["symbol"], b["symbol"]))
                    self.assertEqual(b["quality"], a["quality"])

    def test_every_function_the_starter_tunes_use_is_in_the_table(self):
        from jazzlab.notation import skeleton
        have = {e["skeleton"] for e in FUNCTIONS.values()}
        for song in TUNES:
            for c in song["chords"]:
                if c["root"]:
                    self.assertIn(skeleton(c["function"]), have, (song["title"], c["function"]))

    def test_spelling_follows_the_key(self):
        blues = next(s for s in TUNES if s["title"] == "Blues in F")
        self.assertEqual(transpose(blues, "A", FUNCTIONS)["chords"][0]["symbol"], "A7")
        self.assertEqual(transpose(blues, "Db", FUNCTIONS)["chords"][1]["symbol"], "Gb7")
        self.assertEqual(transpose(blues, "E", FUNCTIONS)["chords"][1]["symbol"], "A7")


if __name__ == "__main__":
    unittest.main()
