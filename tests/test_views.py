"""The fretboard and the keyboard are two views of one chord-scale.

Every chord of every tune is drawn on both, so the check runs on all of them:
the same pitch classes, the same degree labels, the same chord tones and root.
Run with: python3 -m unittest discover tests
"""
import json
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from jazzlab.scales import TUNINGS, keyboard, neck  # noqa: E402

DATA = ROOT / "data" / "collections"


def chords_of(dataset: str):
    path = DATA / dataset
    if not path.exists():
        return
    for song in json.loads(path.read_text()):
        for c in song["chords"]:
            if c.get("root"):
                yield c


def shapes(*datasets: str) -> dict:
    """Distinct (root, quality, scale) shapes, so 47,000 chords check as ~7,000."""
    out = {}
    for name in datasets:
        for c in chords_of(name):
            out[(c["root"], c.get("quality", ""), c.get("scale", ""))] = c
    return out


def view_of_neck(n: dict) -> dict:
    return {d["pc"]: (d["degree"], d["chord_tone"], d["root"]) for d in n["dots"]}


def view_of_keys(k: dict) -> dict:
    return {d["pc"]: (d["degree"], d["chord_tone"], d["root"]) for d in k["keys"]}


class ViewsAgree(unittest.TestCase):
    def test_every_chord_in_every_tune(self):
        found = shapes(*sorted(p.name for p in DATA.glob("*.json")))
        if not found:
            self.skipTest("no tunes in data/collections yet")
        for (root, quality, scale), _ in found.items():
            chord = {"root": root, "quality": quality, "scale": scale}
            keys = view_of_keys(keyboard(chord))
            for tuning in TUNINGS:
                self.assertEqual(view_of_neck(neck(chord, tuning)), keys,
                                 f"{root}{quality} {scale} on {tuning}")
        print(f"\n  {len(found)} distinct chord shapes: neck and keyboard agree on all")

    def test_a_known_chord(self):
        k = keyboard({"root": "G", "quality": "7", "scale": "Mixolydian"})
        marked = {d["pc"]: d for d in k["keys"]}
        # G A B C D E F: the scale, with G B D F as the chord.
        self.assertEqual(sorted(marked), [0, 2, 4, 5, 7, 9, 11])
        self.assertEqual({pc for pc, d in marked.items() if d["chord_tone"]}, {7, 11, 2, 5})
        self.assertTrue(marked[7]["root"])
        self.assertEqual(marked[11]["degree"], "3")

    def test_stays_inside_its_range(self):
        k = keyboard({"root": "C", "quality": "maj7", "scale": "Ionian"})
        midis = [d["midi"] for d in k["keys"]]
        self.assertTrue(all(k["low"] <= m <= k["high"] for m in midis))
        self.assertEqual(len(midis), len({m for m in midis}))


if __name__ == "__main__":
    unittest.main()
