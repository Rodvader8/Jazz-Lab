"""The style engine: every style plays every starter tune, inside its limits, the same way twice."""
import json
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / "src"))
from style_engine import realise as R  # noqa: E402

TUNES = json.loads((ROOT / "data" / "collections" / "starter.json").read_text())
STYLES = [p.stem for p in (ROOT / "data" / "styles").glob("*.json") if p.stem not in ("picker", "style_names")]


class EveryStyle(unittest.TestCase):
    def test_plays_every_tune_inside_its_range(self):
        for name in STYLES:
            style = R.load_style(name)
            low, high = style["comp"]["range"]
            for song in TUNES:
                res = R.Realiser(style, 1).realise(R.chart_from_jazzlab(song), choruses=2, ending=True)
                for part, notes in res["parts"].items():
                    self.assertTrue(notes, f"{name} {song['title']} {part}")
                    for n in notes:
                        self.assertTrue(0 <= n["start"] < res["total_beats"], (name, part, n))
                        self.assertTrue(0 < n["velocity"] <= 1, (name, part, n))
                for n in res["parts"]["piano"]:
                    self.assertTrue(low - 12 <= n["key"] <= high + 12, (name, song["title"], n))

    def test_the_same_seed_plays_the_same_take(self):
        for name in STYLES:
            style = R.load_style(name)
            chart = R.chart_from_jazzlab(TUNES[0])
            a = R.Realiser(style, 3).realise(chart, choruses=2)
            b = R.Realiser(style, 3).realise(chart, choruses=2)
            c = R.Realiser(style, 4).realise(chart, choruses=2)
            self.assertEqual(a, b)
            self.assertNotEqual(a["parts"]["piano"], c["parts"]["piano"])

    def test_one_hit_per_chord_unless_it_lasts_a_bar(self):
        """Rod's rule: a chord shorter than a bar is hit once at most; a longer one can
        be answered, but never within min_gap beats of the hit before."""
        for name in STYLES:
            style = R.load_style(name)
            if style.get("feel") == "even":       # a bossa guitar is an ostinato, not comping hits
                continue
            for tempo in (120, 200, 280):
                for song in TUNES:
                    chart = R.chart_from_jazzlab(song) | {"tempo": tempo}
                    res = R.Realiser(style, 2).realise(chart, choruses=2)
                    gap = R.Realiser(style, 2)._at_tempo(tempo)["min_gap"]
                    by_chord = {}
                    for t, start in res["hits"]:
                        by_chord.setdefault(start, []).append(t)
                    lengths = {c["beat"] + k * chart["total"]: c for k in range(2) for c in chart["chords"]}
                    for start, times in by_chord.items():
                        c = lengths[start]
                        if c["beats"] < chart["beats_per_bar"]:
                            self.assertEqual(len(times), 1, (name, tempo, song["title"], c["symbol"], times))
                        for a, b in zip(times, times[1:]):
                            self.assertGreaterEqual(b - a, gap - 1e-6, (name, tempo, song["title"], c["symbol"]))

if __name__ == "__main__":
    unittest.main()
