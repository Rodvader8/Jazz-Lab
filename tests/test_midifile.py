"""MIDI export: every note of every part, at the time the player plays it."""
import struct
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from jazzlab import midifile  # noqa: E402


def read(path: Path) -> dict:
    """A small reader: format, PPQ, and per track its name, notes and meta."""
    data = path.read_bytes()
    assert data[:4] == b"MThd"
    fmt, ntracks, ppq = struct.unpack(">HHH", data[8:14])
    pos, tracks = 14, []
    for _ in range(ntracks):
        assert data[pos:pos + 4] == b"MTrk"
        end = pos + 8 + struct.unpack(">I", data[pos + 4:pos + 8])[0]
        pos += 8
        now, status, track = 0, 0, {"name": None, "notes": [], "on": {}, "program": None, "meta": {}}
        while pos < end:
            delta = 0
            while True:
                b = data[pos]; pos += 1
                delta = (delta << 7) | (b & 0x7F)
                if b < 0x80:
                    break
            now += delta
            if data[pos] == 0xFF:
                kind, length = data[pos + 1], data[pos + 2]
                track["meta"][kind] = data[pos + 3:pos + 3 + length]
                if kind == 0x03:
                    track["name"] = data[pos + 3:pos + 3 + length].decode()
                pos += 3 + length
                continue
            status = data[pos]; pos += 1
            kind, ch = status & 0xF0, status & 0x0F
            if kind == 0xC0:
                track["program"] = data[pos]; pos += 1
                continue
            key, vel = data[pos], data[pos + 1]; pos += 2
            if kind == 0x90 and vel:
                track["on"][(ch, key)] = (now, vel)
            else:
                start, v = track["on"].pop((ch, key))
                track["notes"].append((ch + 1, key, start, now - start, v))
        tracks.append(track)
    return {"format": fmt, "ppq": ppq, "tracks": tracks}


def project(drums: dict) -> dict:
    return {"tempo_bpm": 120.0, "time_sig_num": 3, "time_sig_denom": 4,
            "rack": {"devices": [
                {"id": 1, "kind": "MultiSampler", "patch_name": "Fender Rhodes - Stage", "custom_name": "Rhodes"},
                {"id": 2, "kind": "MultiSampler", "patch_name": "Electric Bass - Finger", "custom_name": "Bass"},
                {"id": 3, **drums}]},
            "song": {"tracks": [
                {"device": 1, "clips": [{"start": 0.0, "notes": [
                    {"key": 60, "start": 0.5, "length": 1.0, "velocity": 0.8},
                    {"key": 60, "start": 1.5, "length": 0.5, "velocity": 0.5}]}]},
                {"device": 2, "clips": [{"start": 4.0, "notes": [
                    {"key": 40, "start": 0.0, "length": 0.9, "velocity": 0.6}]}]},
                {"device": 3, "clips": [{"start": 0.0, "notes": [
                    {"key": 41, "start": 0.0, "length": 0.4, "velocity": 0.7},
                    {"key": 51, "start": 2 / 3, "length": 0.4, "velocity": 0.5}]}]}]}}


class Midi(unittest.TestCase):
    def write(self, proj: dict, tempo: float = 150.0) -> tuple[dict, list]:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "t.mid"
            parts = midifile.write(proj, out, tempo, "Tune")
            return read(out), parts

    def test_built_in_tune_round_trips(self):
        mid, parts = self.write(project({"kind": "DrumSampler", "patch_name": "Jazz Kit",
                                         "custom_name": "Drums"}))
        self.assertEqual((mid["format"], mid["ppq"], len(mid["tracks"])), (1, 480, 4))
        conductor, rhodes, bass, drums = mid["tracks"]
        self.assertEqual(int.from_bytes(conductor["meta"][0x51], "big"), 400_000)   # 150 bpm
        self.assertEqual(conductor["meta"][0x58][:2], bytes([3, 2]))                 # 3/4
        self.assertEqual([t["name"] for t in mid["tracks"]], ["Tune", "Rhodes", "Bass", "Drums"])
        # A repeated note is struck twice, at the project's own times.
        self.assertEqual(rhodes["notes"], [(1, 60, 240, 480, 102), (1, 60, 720, 240, 64)])
        self.assertEqual((rhodes["program"], bass["program"]), (4, 33))
        self.assertEqual(bass["notes"], [(2, 40, 1920, 432, 76)])      # the clip's start counts
        # The Jazz Kit's ride pad (41) is General MIDI's ride (51), on channel 10.
        self.assertEqual([n[:3] for n in drums["notes"]], [(10, 51, 0), (10, 51, 320)])
        self.assertEqual([p["notes"] for p in parts], [2, 1, 2])

    def test_a_note_struck_again_while_ringing_ends_there(self):
        proj = project({"kind": "DrumSampler", "patch_name": "Jazz Kit", "custom_name": "Drums"})
        proj["song"]["tracks"][0]["clips"][0]["notes"] = [
            {"key": 64, "start": 0.0, "length": 2.6, "velocity": 0.5},   # still ringing at beat 1
            {"key": 64, "start": 1.0, "length": 1.0, "velocity": 0.5},
            {"key": 64, "start": 1.0, "length": 0.5, "velocity": 0.5}]   # the same note twice
        mid, parts = self.write(proj)
        self.assertEqual([n[2:4] for n in mid["tracks"][1]["notes"]], [(0, 480), (480, 480)])
        self.assertEqual(parts[0]["notes"], 2)

    def test_notation_lines_swing_up_as_written_eighths(self):
        f = midifile.for_notation
        self.assertEqual(f(4 + 2 / 3), 4.5)            # the swung "and" is the written "and"
        self.assertEqual(f(4 + 0.06), 4.0)             # a few ticks late is still the beat
        self.assertEqual(f(4 + 0.72), 4.5)             # a lazy "and"
        self.assertEqual(f(4 - 0.05), 4.0)             # a hair early is the beat it leans on
        self.assertEqual(f(4 + 0.5), 4.5)              # straight eighths stay where they are
        proj = project({"kind": "DrumSampler", "patch_name": "Jazz Kit", "custom_name": "Drums"})
        proj["song"]["tracks"][0]["clips"][0]["notes"] = [
            {"key": 60, "start": 1 + 0.69, "length": 0.2, "velocity": 0.5}]   # a short, lazy upbeat
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "t.mid"
            midifile.write(proj, out, 120.0, "Tune", notation=True)
            self.assertEqual(read(out)["tracks"][1]["notes"][0][2:4], (720, 240))   # beat 2's "and", an eighth

    def test_notation_gives_each_chord_one_length(self):
        # 26-2's first Ab7: one note half a beat, five a beat, under the next
        # chord - which TuxGuitar showed as a bar of 64th rests.
        proj = project({"kind": "DrumSampler", "patch_name": "Jazz Kit", "custom_name": "Drums"})
        proj["song"]["tracks"][0]["clips"][0]["notes"] = [
            {"key": 56, "start": 3.5, "length": 0.5, "velocity": 0.5},
            {"key": 60, "start": 3.5, "length": 1.0, "velocity": 0.5},
            {"key": 63, "start": 3.5, "length": 1.0, "velocity": 0.5},
            {"key": 65, "start": 4.0, "length": 2.0, "velocity": 0.5},
            {"key": 69, "start": 4.0, "length": 1.5, "velocity": 0.5}]
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "t.mid"
            midifile.write(proj, out, 120.0, "Tune", notation=True)
            notes = sorted(read(out)["tracks"][1]["notes"], key=lambda n: (n[2], n[1]))
        self.assertEqual([(n[1], n[2], n[3]) for n in notes],
                         [(56, 1680, 240), (60, 1680, 240), (63, 1680, 240),   # cut at the next chord
                          (65, 1920, 960), (69, 1920, 960)])                    # the longest note

    def test_style_drums_are_already_general_midi(self):
        mid, _ = self.write(project({"kind": "MultiSampler", "patch_name": "Brushes Kit",
                                     "custom_name": "Drums (Brushes Kit)"}))
        drums = mid["tracks"][3]
        self.assertEqual(drums["name"], "Drums")
        self.assertEqual([n[:2] for n in drums["notes"]], [(10, 41), (10, 51)])
        self.assertIsNone(drums["program"])


if __name__ == "__main__":
    unittest.main()
