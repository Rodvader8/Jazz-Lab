"""The built-in comping only plays on a beat or its swung upbeat."""
import json
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
sys.path.insert(0, str(ROOT / "tools"))
import build_project as B  # noqa: E402

STANDARDS = ROOT / "data" / "collections" / "starter.json"


def meter(song: dict) -> int:
    last = song["chords"][-1]
    total = last["beat"] + last["beats"]
    if song.get("meter"):
        return int(song["meter"].split("/")[0])
    return 3 if song["bars"] and round(total / song["bars"]) == 3 else 4


class SwingGrid(unittest.TestCase):
    def test_an_answer_after_an_upbeat_stays_on_the_grid(self):
        # The first eight bars of Autumn Leaves. Bar 4's Cmaj7 is first hit on
        # the and of 1, and the old code put its answer at beat 3.333 - a
        # third into the beat.
        chords = [
            {"root": "A", "quality": "-7", "function": "ii7/bIII", "beat": 0, "beats": 4.0},
            {"root": "D", "quality": "7", "function": "V7/bIII", "beat": 4, "beats": 4.0},
            {"root": "G", "quality": "maj7", "function": "bIIImaj7", "beat": 8, "beats": 4.0},
            {"root": "C", "quality": "maj7", "function": "bVImaj7", "beat": 12, "beats": 4.0},
            {"root": "F#", "quality": "-7b5", "function": "ii7b5", "beat": 16, "beats": 4.0},
            {"root": "B", "quality": "7b9", "function": "V7", "beat": 20, "beats": 4.0},
            {"root": "E", "quality": "-6", "function": "i", "beat": 24, "beats": 8.0},
        ]
        for n in B.comping(chords, 4):
            self.assertTrue(B.on_swing_grid(n["start"]), n)

    @unittest.skipUnless(STANDARDS.exists(), "needs the starter tunes")
    def test_every_hit_of_every_tune_is_on_the_grid(self):
        songs = json.loads(STANDARDS.read_text())
        songs = songs if isinstance(songs, list) else list(songs.values())
        off = []
        for song in songs:
            chords = [c for c in song["chords"] if c["root"]]
            off += [(song["title"], n["start"]) for n in B.comping(chords, meter(song))
                    if not B.on_swing_grid(n["start"])]
        self.assertEqual(off, [])


if __name__ == "__main__":
    unittest.main()
