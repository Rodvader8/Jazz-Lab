"""Harmony tools: negative harmony, alternate scales and substitutions.

The exact properties (a mirror is its own inverse; every offered scale contains its chord's
tones; a substitution never changes the length of the tune) are checked directly, and over
every starter tune once they exist.
"""
import json
import sys
import unittest
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from jazzlab import analyse as A  # noqa: E402
from jazzlab import harmony as H  # noqa: E402
from jazzlab.notation import PITCH_CLASS  # noqa: E402
from jazzlab.scales import CHORD, scale_table, resolve  # noqa: E402

TUNES = ROOT / "data" / "collections" / "starter.json"


class NegativeHarmony(unittest.TestCase):
    def test_a_mirror_is_its_own_inverse_in_every_key(self):
        for tonic in range(12):
            for pc in range(12):
                self.assertEqual(H.reflect_pc(H.reflect_pc(pc, tonic), tonic), pc)

    def test_the_axis_in_c(self):
        mirror = {0: 7, 2: 5, 4: 3, 9: 10, 11: 8}          # C<->G, D<->F, E<->Eb, A<->Bb, B<->Ab
        for a, b in mirror.items():
            self.assertEqual(H.reflect_pc(a, 0), b)
            self.assertEqual(H.reflect_pc(b, 0), a)

    def test_every_chord_in_every_key_reflects_to_the_mirror_of_its_notes(self):
        exact = approximate = 0
        for tonic in H.NAMES:
            t = PITCH_CLASS[tonic]
            for root in H.NAMES:
                for quality in CHORD:
                    r = H.reflect_chord(root, quality, tonic)
                    want = frozenset(H.reflect_pc(p, t) for p in H.tones(PITCH_CLASS[root], quality))
                    if r["approximate"]:
                        approximate += 1
                        continue
                    exact += 1
                    have = H.tones(PITCH_CLASS[r["root"]], r["quality"])
                    self.assertEqual(have, want, f"{root}{quality} in {tonic}: {r['symbol']}")
                    # Mirroring the mirror gets back to the same notes.
                    back = frozenset(H.reflect_pc(p, t) for p in have)
                    self.assertEqual(back, H.tones(PITCH_CLASS[root], quality))
        self.assertGreater(exact, 2000)
        print(f"\n  {exact} chord/key pairs mirror to an exactly-named chord, {approximate} need an approximate name")

    def test_the_standard_examples_in_c(self):
        cases = {("G", "7"): "F-6/C", ("D", "-7"): "Bb6/F", ("D", "-7b5"): "G7/F", ("B", "-7b5"): "Bb7/Ab"}
        for (root, quality), want in cases.items():
            self.assertEqual(H.reflect_chord(root, quality, "C")["symbol"], want, f"{root}{quality}")

    def test_an_altered_dominant_is_flagged_not_misnamed(self):
        r = H.reflect_chord("G", "7b9", "C")
        self.assertTrue(r["approximate"])

    def test_the_scale_follows_the_chord(self):
        rc = H.reflect_chord("G", "7", "C")
        s = H.reflect_scale("G", "Mixolydian", rc["root"], "C")
        self.assertEqual((s["scale"], s["root"]), ("Dorian", "F"))
        self.assertFalse(s["approximate"])


class AlternateScales(unittest.TestCase):
    def test_every_scale_offered_contains_the_chords_tones(self):
        for root in H.NAMES:
            for quality in CHORD:
                tones = H.tones(PITCH_CLASS[root], quality)
                found = H.alternates(root, quality, "C", limit=99)
                self.assertTrue(found, f"{root}{quality} has no scale")
                for a in found:
                    self.assertTrue(tones <= H._scale_notes(PITCH_CLASS[root], a["scale"]), f"{root}{quality}: {a['scale']}")

    def test_the_fourth_over_a_dominants_third_is_an_avoid_note(self):
        by = {a["scale"]: a for a in H.alternates("G", "7", "C", limit=99)}
        self.assertEqual(by["Mixolydian"]["avoid_notes"], 1)       # C against B
        self.assertEqual(by["Lydian b7"]["avoid_notes"], 0)

    def test_the_usual_choice_comes_first_when_a_prior_is_given(self):
        prior = Counter({"Mixolydian": 90, "Lydian b7": 10})
        self.assertEqual(H.alternates("G", "7", "C", prior)[0]["scale"], "Mixolydian")
        self.assertEqual(H.alternates("G", "7", "C")[0]["scale"], "Lydian b7")        # harmony alone

def beats_of(song):
    return [round(c["beat"] + c["beats"], 4) for c in song["chords"] if c.get("root")]


@unittest.skipUnless(TUNES.exists(), "needs the starter tunes")
class Substitutions(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.songs = json.loads(TUNES.read_text())

    def test_no_substitution_changes_the_length_or_leaves_a_gap(self):
        checked = 0
        for song in self.songs:
            opts = H.options(song)
            for strength in (1, 2, 3):
                new = H.apply(song, H.choose(opts, strength, song["bars"], 4, seed=1))
                chords = [c for c in new["chords"] if c.get("root")]
                self.assertAlmostEqual(chords[-1]["beat"] + chords[-1]["beats"],
                                       [c for c in song["chords"] if c.get("root")][-1]["beat"]
                                       + [c for c in song["chords"] if c.get("root")][-1]["beats"], places=3, msg=song["title"])
                for a, b in zip(chords, chords[1:]):
                    self.assertAlmostEqual(a["beat"] + a["beats"], b["beat"], places=3, msg=f"{song['title']}: gap")
                for c in chords:
                    self.assertIn(c["quality"], CHORD, f"{song['title']}: {c['symbol']}")
                    self.assertIn(c["root"], H.NAMES + list(PITCH_CLASS), c["symbol"])
                    self.assertGreater(c["beats"], 0)
                checked += 1
        self.assertGreater(checked, 30)

    def test_choosing_is_repeatable_and_never_overlaps(self):
        song = self.songs[0]
        opts = H.options(song)
        a = H.choose(opts, 3, song["bars"], 4, seed=5)
        b = H.choose(opts, 3, song["bars"], 4, seed=5)
        c = H.choose(opts, 3, song["bars"], 4, seed=6)
        self.assertEqual([o["id"] for o in a], [o["id"] for o in b])
        self.assertNotEqual([o["id"] for o in a], [o["id"] for o in c])
        spans = [set(range(o["first"], o["last"] + 1)) for o in a]
        for i, x in enumerate(spans):
            for y in spans[i + 1:]:
                self.assertFalse(x & y)

    def test_stronger_settings_change_more_and_never_use_a_stronger_rule_than_allowed(self):
        song = next(s for s in self.songs if s["title"] == "Rhythm Changes")
        opts = H.options(song)
        sizes = [len(H.choose(opts, k, song["bars"], 4, 1)) for k in (1, 2, 3)]
        self.assertLess(sizes[0], sizes[2])
        for k in (1, 2, 3):
            self.assertTrue(all(o["strength"] <= k for o in H.choose(opts, k, song["bars"], 4, 1)))
        self.assertEqual(H.choose(opts, 0, song["bars"], 4, 1), [])

    def test_the_hard_bop_set_is_what_is_offered(self):
        song = next(s for s in self.songs if s["title"] == "Rhythm Changes")
        rules = {o["rule"] for o in H.options(song)}
        self.assertFalse(rules & {"tritone", "dim_passing", "turnaround_iii", "turnaround_dameron",
                                  "related_ii", "dom_chain", "iv_minor"})
        self.assertTrue({"sus_ii_v", "pedal", "upper_structure", "borrowed", "constant_structure"} <= rules)

    def test_the_hard_bop_rules_spell_what_they_say(self):
        song = {"bars": 4, "meter": "4/4", "chords": [
            {"beat": 0, "beats": 4, "symbol": "D-7", "root": "D", "quality": "-7"},
            {"beat": 4, "beats": 4, "symbol": "G7", "root": "G", "quality": "7"},
            {"beat": 8, "beats": 8, "symbol": "Cmaj7", "root": "C", "quality": "maj7"}]}
        subs = {}
        for o in H.options(song):
            subs.setdefault(o["rule"], o)
        self.assertEqual(subs["sus_ii_v"]["now"], ["G7sus4"])
        self.assertEqual(subs["pedal"]["now"], ["D-7/G", "G7"])
        self.assertEqual(subs["borrowed"]["now"], ["Abmaj7", "Bb7"])
        self.assertEqual(subs["constant_structure"]["now"], ["Ebmaj7#11", "Dbmaj7#11"])
        self.assertEqual(subs["side_slip"]["now"], ["Eb-7", "D-7", "Ab7", "G7"])
        self.assertEqual(subs["deceptive"]["now"], ["Abmaj7", "Cmaj7"])
        self.assertIn("E/G", [n for o in H.options(song) if o["rule"] == "upper_structure" for n in o["now"]])

    def test_the_tritone_sub_is_the_textbook_one(self):
        from unittest import mock
        with mock.patch.object(H, "offered", lambda: set(H.RULES)):
            self._tritone()

    def _tritone(self):
        song = {"bars": 2, "meter": "4/4", "chords": [
            {"beat": 0, "beats": 4, "symbol": "D-7", "root": "D", "quality": "-7"},
            {"beat": 4, "beats": 4, "symbol": "G7", "root": "G", "quality": "7"},
            {"beat": 8, "beats": 4, "symbol": "Cmaj7", "root": "C", "quality": "maj7"}]}
        subs = {o["rule"]: o for o in H.options(song) if o["first"] == 1}
        self.assertEqual(subs["tritone"]["now"], ["Db7#11"])
        self.assertEqual(subs["backdoor"]["now"], ["Bb7"])
        self.assertEqual(subs["tritone_ii"]["now"], ["Ab-7", "Db7"])
        self.assertNotIn("related_ii", subs, "the ii is already there, so none is offered")
        bare = {"bars": 2, "meter": "4/4", "chords": [
            {"beat": 0, "beats": 4, "symbol": "G7", "root": "G", "quality": "7"},
            {"beat": 4, "beats": 4, "symbol": "Cmaj7", "root": "C", "quality": "maj7"}]}
        ii = [o for o in H.options(bare) if o["rule"] == "related_ii"]
        self.assertEqual([o["now"] for o in ii], [["D-7", "G7"]])

    def test_the_whole_tune_in_negative_harmony_keeps_its_shape(self):
        song = self.songs[0]
        neg = H.negative_song(song)
        self.assertEqual(beats_of(neg), beats_of(song))
        for c in neg["chords"]:
            if c.get("root"):
                self.assertIn(c["quality"], CHORD)
                self.assertTrue(c["scale"], c["symbol"])
