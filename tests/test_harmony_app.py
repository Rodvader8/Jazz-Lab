"""Harmony in the app: presets, chosen substitutions and negative harmony reach the chart and the player.

Needs the app's environment (FastAPI); see tests/test_style_picker.py for how to run it.
"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(ROOT / "tests"))
try:
    from app import main as M
    from test_style_picker import check_project
except Exception:  # noqa: BLE001
    M = None

PLAYER = ROOT / "player" / "target" / "release" / "jazz-lab-player"
STYLES = M is not None and M.R is not None and M.PICKER.exists()
TUNE = "Rhythm Changes"          # a starter tune: 32 bars, plenty to substitute
STYLE = "modern_comp"


@unittest.skipIf(M is None, "needs FastAPI")
class HarmonyInTheApp(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self._saved = M.PROJECTS
        M.PROJECTS = Path(self._tmp.name)
        try:
            self.song = M.find(TUNE)
        except M.HTTPException:
            self.skipTest(f"needs the starter tune {TUNE!r}")

    def tearDown(self):
        M.PROJECTS = self._saved
        self._tmp.cleanup()

    def symbols(self, song):
        return [c["symbol"] for c in song["chords"] if c.get("root")]

    def test_as_written_is_untouched(self):
        same, token = M.harmonised(self.song, "", 1, "")
        self.assertIs(same, self.song)
        self.assertEqual(token, "")

    def test_presets_change_the_tune_more_as_they_get_stronger(self):
        base = self.symbols(self.song)
        changed = [sum(a != b for a, b in zip(base, self.symbols(M.harmonised(self.song, p, 1, "")[0])))
                   for p in ("light", "medium", "heavy")]
        self.assertGreater(changed[0], 0)
        self.assertLess(changed[0], changed[2])

    def test_a_new_seed_is_a_different_roll(self):
        a = self.symbols(M.harmonised(self.song, "medium", 1, "")[0])
        b = self.symbols(M.harmonised(self.song, "medium", 2, "")[0])
        self.assertNotEqual(a, b)

    def test_chosen_substitutions_are_applied_exactly(self):
        opts = M.harmony_options(self.song)
        pick = next(o for o in opts if o["rule"] == "tritone")
        out, token = M.harmonised(self.song, "", 1, pick["id"])
        self.assertTrue(token.startswith("subs"))
        self.assertIn(pick["now"][0], self.symbols(out))

    def test_every_new_chord_is_analysed(self):
        if not M.analysis_model():
            self.skipTest("no trained analyser")
        out, _ = M.harmonised(self.song, "heavy", 1, "")
        for c in out["chords"]:
            if c.get("root"):
                self.assertTrue(c["function"] and c["scale"], c["symbol"])

    def test_the_chart_endpoint_shows_the_harmonised_chords(self):
        plain = M.chart(TUNE)
        neg = M.chart(TUNE, harmony="negative")
        self.assertNotEqual([c["symbol"] for c in plain["chords"]], [c["symbol"] for c in neg["chords"]])
        self.assertEqual(plain["bars"], neg["bars"])

    def test_the_options_endpoint_lists_and_marks_a_preset(self):
        r = M.harmony_for(TUNE, strength=2, seed=1)
        self.assertGreater(r["count"], 50)
        picked = [o for o in r["options"] if o["picked"]]
        self.assertTrue(picked)
        self.assertTrue(all(o["strength"] <= 2 for o in picked))
        self.assertEqual(M.harmony_for(TUNE, strength=0)["options"][0]["picked"], False)
        # The page loops from one bar before an option to one bar after it, so it needs both ends.
        for o in r["options"]:
            self.assertGreater(o["end"], o["beat"], o["id"])

    def test_the_scale_endpoint_leads_with_the_usual_choice(self):
        scales = M.alt_scales("G", "7", "C")["scales"]
        self.assertEqual(scales[0]["scale"], "Mixolydian")
        with self.assertRaises(M.HTTPException):
            M.alt_scales("G", "nonsense", "C")

    def test_the_built_in_comping_plays_a_harmonised_tune(self):
        for mode in ("medium", "negative"):
            path = M.build_harmonised_project(self.song, M.DEFAULT_COLLECTION, "", mode, 1, "")
            check_project(self, json.loads(path.read_text()), f"built-in, {mode}")

    @unittest.skipUnless(STYLES, "needs styles")
    def test_a_style_plays_a_harmonised_tune_in_any_key(self):
        for mode in ("light", "heavy", "negative"):
            for key in ("", "F"):
                path = M.build_style_project(self.song, M.DEFAULT_COLLECTION, key, STYLE, 1, mode, 1, "")
                check_project(self, json.loads(path.read_text()), f"{STYLE}, {mode}, {key or 'as written'}")

    @unittest.skipUnless(STYLES and PLAYER.exists(), "needs styles and the player")
    def test_the_player_renders_a_harmonised_project(self):
        path = M.build_style_project(self.song, M.DEFAULT_COLLECTION, "", STYLE, 1, "heavy", 1, "")
        wav = Path(self._tmp.name) / "h.wav"
        run = subprocess.run([str(PLAYER), "--render", str(path), str(wav), "2"], cwd=ROOT / "instruments",
                             capture_output=True, text=True)
        self.assertTrue(json.loads(run.stdout.strip().splitlines()[-1]).get("ok"))
        self.assertGreater(wav.stat().st_size, 100_000)


if __name__ == "__main__":
    unittest.main()
