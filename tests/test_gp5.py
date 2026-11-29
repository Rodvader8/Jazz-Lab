"""Guitar Pro export: the comping's rhythm written out, its voicings on real strings."""
import sys
import tempfile
import unittest
from fractions import Fraction
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from jazzlab import gp5  # noqa: E402

try:
    import guitarpro
except ImportError:  # noqa: BLE001 - the app's environment has it
    guitarpro = None


def project(notes: list[dict], meter: int = 4) -> dict:
    return {"tempo_bpm": 120.0, "time_sig_num": meter, "time_sig_denom": 4, "loop_end_beats": 8.0,
            "rack": {"devices": [
                {"id": 1, "kind": "MultiSampler", "patch_name": "Grand Piano", "custom_name": "Piano"},
                {"id": 2, "kind": "MultiSampler", "patch_name": "Upright Bass", "custom_name": "Bass"}]},
            "song": {"tracks": [
                {"device": 1, "clips": [{"start": 0.0, "notes": notes}]},
                {"device": 2, "clips": [{"start": 0.0, "notes": [
                    {"key": 26, "start": 0.0, "length": 0.9, "velocity": 0.6}]}]}]}}


def beats(beat) -> Fraction:
    return Fraction(4, beat.duration.value) * (Fraction(3, 2) if beat.duration.isDotted else 1)


class Voicings(unittest.TestCase):
    def test_a_playable_six_note_voicing_is_kept_whole(self):
        # 26-2's opening C E G C G C: an eighth-position C shape.
        shape, lost = gp5.fit_guitar([48, 52, 55, 60, 67, 72], None)
        self.assertEqual((sorted(shape), lost), ([(1, 8), (2, 8), (3, 5), (4, 5), (5, 7), (6, 8)], 0))

    def test_an_unplayable_cluster_is_thinned_keeping_the_top(self):
        shape, lost = gp5.fit_guitar([60, 61, 62, 63, 64, 65], None)
        tuning = dict(enumerate(gp5.GUITAR, 1))
        keys = sorted(tuning[s] + f for s, f in shape)
        self.assertEqual(keys[-1], 65)                    # the top note stays
        self.assertGreater(lost, 0)
        self.assertTrue(set(keys) <= {60, 61, 62, 63, 64, 65})
        fretted = [f for _, f in shape if f]
        self.assertLessEqual(max(fretted) - min(fretted), gp5.STRETCH)

    def test_a_doubled_note_goes_before_a_lower_one(self):
        # Ab in both hands: the lower Ab goes, the Eb under it stays.
        shape, lost = gp5.fit_guitar([44, 51, 56, 60, 63, 68, 72, 75], None)
        keys = {dict(enumerate(gp5.GUITAR, 1))[s] + f for s, f in shape}
        self.assertIn(75, keys)
        self.assertNotIn(44, keys)

    def test_notes_off_the_neck_move_an_octave(self):
        shape, _ = gp5.fit_guitar([91], None)
        s, f = shape[0]
        self.assertEqual(dict(enumerate(gp5.GUITAR, 1))[s] + f, 79)
        self.assertLessEqual(f, gp5.TOP_FRET)


# Two bars of Autumn Leaves in E minor, in project beats.
CHART = [{"beat": 0, "beats": 4, "symbol": "A-7", "root": "A", "quality": "-7", "bass": None},
         {"beat": 4, "beats": 4, "symbol": "D7", "root": "D", "quality": "7", "bass": None}]


class ChordNames(unittest.TestCase):
    def names(self, timeline):
        return gp5.chord_names([(on, length, [(k, 0.5) for k in keys]) for on, length, keys in timeline], CHART)

    def test_a_rootless_voicing_is_named_for_the_chart_chord(self):
        # C E G B over A-7 is b3 5 b7 9: a C major 7 shape, but it's the A-7.
        self.assertEqual(self.names([(0, 2, [60, 64, 67, 71])]), {0: ("A-7", False)})

    def test_a_push_that_only_fits_the_next_chord_is_early(self):
        # A short stab on the "and" of 4 (eighth 7): Eb F# C is b9 3 b7 of D7, and the
        # Eb is a b5 over A-7, so it can only be the D7.
        self.assertEqual(self.names([(0, 2, [60, 64, 67]), (7, 1, [63, 66, 72])]),
                         {0: ("A-7", False), 7: ("D7", True)})

    def test_a_chord_held_over_the_change_that_fits_both_is_early(self):
        # A C E F# fits A-7 (as A-6) and D7 (5 b7 9 3); tied into bar 2, it's the D7.
        self.assertEqual(self.names([(7, 3, [57, 60, 64, 66])]), {7: ("D7", True)})
        # The same notes as a short stab on that "and" stay A-7's.
        self.assertEqual(self.names([(7, 1, [57, 60, 64, 66])]), {7: ("A-7", False)})

    def test_a_name_is_written_only_when_it_changes_and_never_past_the_chart(self):
        self.assertEqual(self.names([(0, 1, [60, 64, 67]), (3, 1, [60, 64, 67]),
                                     (8, 2, [60, 66, 72]), (16, 2, [62, 66, 69])]),
                         {0: ("A-7", False), 8: ("D7", False)})


@unittest.skipIf(guitarpro is None, "needs pyguitarpro (the app's environment)")
class Rhythm(unittest.TestCase):
    def write(self, notes: list[dict]):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "t.gp5"
            made = gp5.write(project(notes), out, 120.0, "Tune")
            return guitarpro.parse(str(out)), made

    def test_dotted_and_tied_lengths_survive(self):
        swung = 2 / 3
        song, made = self.write([
            {"key": 60, "start": 0.0, "length": 0.5, "velocity": 0.6},          # an eighth
            {"key": 64, "start": 2.0, "length": 1.5, "velocity": 0.6},          # a dotted quarter
            {"key": 67, "start": 3 + swung, "length": 1.0, "velocity": 0.6}])   # the swung "and" of 4, tied over
        self.assertTrue(made["swing"])
        self.assertTrue(all(h.tripletFeel == guitarpro.TripletFeel.eighth for h in song.measureHeaders))
        bar1 = song.tracks[0].measures[0].voices[0].beats
        written = [(beats(b), b.status.name, [n.type.name for n in b.notes]) for b in bar1]
        self.assertEqual(written, [
            (Fraction(1, 2), "normal", ["normal"]),
            (Fraction(1, 2), "rest", []),                   # a rest on the "and" takes an eighth first
            (Fraction(1), "rest", []),
            (Fraction(3, 2), "normal", ["normal"]),         # dotted quarter, not a quarter and a rest
            (Fraction(1, 2), "normal", ["normal"])])        # the "and" of 4...
        first = song.tracks[0].measures[1].voices[0].beats[0]
        self.assertEqual(first.notes[0].type, guitarpro.NoteType.tie)   # ...held into bar 2

    def test_the_chart_names_go_above_their_shapes(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "t.gp5"
            made = gp5.write(project([
                {"key": k, "start": 0.0, "length": 1.0, "velocity": 0.6} for k in (60, 64, 67, 71)] + [
                {"key": k, "start": 3 + 2 / 3, "length": 1.0, "velocity": 0.6} for k in (63, 66, 72)]),
                out, 120.0, "Tune", "e", chart=CHART)
            song = guitarpro.parse(str(out))
        beats = [b for m in song.tracks[0].measures for b in m.voices[0].beats if b.effect.chord]
        self.assertEqual([(b.effect.chord.name, b.text) for b in beats], [("A-7", None), ("D7", "early")])
        self.assertEqual((made["named"], made["early"]), (2, 1))
        self.assertEqual([p["name"] for p in made["parts"]], ["Piano", "Bass"])
        tuning = {s.number: s.value for s in song.tracks[0].strings}
        for b in beats:                                     # the diagram is the shape in the tab
            self.assertEqual({(i + 1, f) for i, f in enumerate(b.effect.chord.strings) if f >= 0},
                             {(n.string, n.value) for n in b.notes})
        self.assertFalse(any(b.effect.chord for m in song.tracks[1].measures for b in m.voices[0].beats))

    def test_every_bar_adds_up_and_every_fret_sounds_the_note(self):
        notes = [{"key": k, "start": 0.4, "length": 5.0, "velocity": 0.5} for k in (52, 59, 64, 67, 71)]
        song, _ = self.write(notes)
        for track in song.tracks:
            for m in track.measures:
                self.assertEqual(sum(beats(b) for b in m.voices[0].beats), 4)
        tuning = {s.number: s.value for s in song.tracks[0].strings}
        sounded = {tuning[n.string] + n.value for b in song.tracks[0].measures[0].voices[0].beats for n in b.notes}
        self.assertEqual(sounded, {52, 59, 64, 67, 71})
        bass = song.tracks[1].measures[0].voices[0].beats[0].notes[0]
        self.assertEqual({s.number: s.value for s in song.tracks[1].strings}[bass.string] + bass.value, 38)  # D1, below the low E, up an octave


if __name__ == "__main__":
    unittest.main()
