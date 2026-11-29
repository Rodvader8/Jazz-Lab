"""The standard-theory analyser: known progressions get the functions a jazz player would write."""
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from jazzlab import rules  # noqa: E402


def chart(key, *bars):
    chords, beat = [], 0
    for bar in bars:
        names = bar.split()
        for name in names:
            root = name[:2] if len(name) > 1 and name[1] in "b#" else name[:1]
            chords.append({"beat": beat, "beats": 4 // len(names), "symbol": name, "root": root,
                           "quality": name[len(root):], "bass": None})
            beat += 4 // len(names)
    return {"title": "t", "key": key, "bars": len(bars), "meter": "4/4", "chords": chords}


def functions(song, key=None):
    return [c["function"] for c in rules.analyse(song, key=key)["chords"]]


class KnownProgressions(unittest.TestCase):
    def test_major_ii_v_i(self):
        self.assertEqual(functions(chart("C", "D-7 G7", "Cmaj7")), ["ii7", "V7", "Imaj7"])

    def test_minor_ii_v_i(self):
        self.assertEqual(functions(chart("c", "D-7b5 G7b9", "C-6")), ["ii7b5", "V7", "i"])

    def test_secondary_dominant_and_its_ii(self):
        f = functions(chart("F", "F7", "Bb7", "F7", "C-7 F7", "Bb7"))
        self.assertEqual(f[3:5], ["ii7/IV", "V7/IV"])

    def test_tritone_substitute(self):
        self.assertEqual(functions(chart("C", "D-7 Db7", "Cmaj7")), ["ii7", "subV7", "Imaj7"])

    def test_every_chord_gets_a_key_a_function_and_a_scale(self):
        out = rules.analyse(chart("Bb", "Bbmaj7 G-7", "C-7 F7", "D-7 G7", "C-7 F7"))
        for c in out["chords"]:
            self.assertTrue(c["key"] and c["function"] and c["scale"], c)

    def test_a_key_is_detected_when_the_chart_has_none(self):
        song = chart("", "G-7 C7", "Fmaj7", "G-7 C7", "Fmaj7")
        self.assertEqual(rules.analyse(song)["analysis"]["detected_key"], "F")

    def test_the_song_is_not_modified(self):
        song = chart("C", "D-7 G7", "Cmaj7")
        rules.analyse(song)
        self.assertNotIn("function", song["chords"][0])


if __name__ == "__main__":
    unittest.main()
