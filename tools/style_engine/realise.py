"""Play a chart in a Style: comping, bass and drums from a style file's rules.

A style file (data/styles/NAME.json) says how a band plays, in numbers rather
than patterns: how many times a bar the comping hits and where in the bar it
lands, how often it anticipates the next chord, how long it holds, which
voicings it uses and where it sits, how the bass walks, and what the drums play.
The engine turns those numbers into notes for a given chart, a fresh take for
every seed, varying chorus to chorus the way a real band does.

The interface matches what app/main.py asks of a style engine:

    style = load_style("modern_comp")
    result = Realiser(style, seed=1).realise(chart_from_jazzlab(song), choruses=2, ending=True)
    project = to_project(result, tempo=160, patches={"piano": "Grand Piano"})
"""
from __future__ import annotations

import json
import math
import random
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / "src"))
import build_project as B  # noqa: E402
from jazzlab.scales import pitches  # noqa: E402

STYLES = ROOT / "data" / "styles"
SLOTS = 12                       # eighth-note triplets in a bar of four
SLOT = 1 / 3                     # one triplet eighth, in beats

# The jazz kits' note map (see tools/build_kits.py).
KICK, SNARE, BRUSH_SNARE, HAT_PEDAL, HAT_CLOSED, RIDE, RIDE_BELL, BRUSH_RIDE = range(36, 44)


def load_style(name: str) -> dict:
    path = STYLES / f"{name}.json"
    if not path.exists():
        raise SystemExit(f"no style called {name!r}")
    return json.loads(path.read_text())


def chart_from_jazzlab(song: dict) -> dict:
    """The chart as the engine reads it: the playable chords, the form length, the meter."""
    chords = [c for c in song["chords"] if c.get("root")]
    last = song["chords"][-1]
    meter = song.get("meter") or "4/4"
    return {"chords": chords, "total": last["beat"] + last["beats"],
            "beats_per_bar": int(meter.split("/")[0]), "title": song.get("title", ""),
            "tempo": song.get("tempo"), "key": song.get("key") or chords[0]["root"]}


# ---- voicings ---------------------------------------------------------------------

# Rootless voicings as intervals above the root, by chord family: the two standard
# positions (third on the bottom, seventh on the bottom) and a shell for each.
ROOTLESS = {
    "maj": ([4, 7, 11, 14], [11, 14, 16, 19]),
    "dom": ([4, 9, 10, 14], [10, 14, 16, 21]),
    "min": ([3, 7, 10, 14], [10, 14, 15, 19]),
    "half": ([3, 6, 10, 14], [10, 14, 15, 18]),
    "dim": ([3, 6, 9, 14], [9, 15, 18, 21]),
    "six": ([4, 9, 14, 19], [9, 14, 16, 19]),
    "min6": ([3, 9, 14, 19], [9, 14, 15, 19]),
    "sus": ([5, 10, 14, 19], [10, 14, 17, 21]),
}
SHELLS = {"maj": [4, 11], "dom": [4, 10], "min": [3, 10], "half": [3, 10], "dim": [3, 9],
          "six": [4, 9], "min6": [3, 9], "sus": [5, 10]}
ALTERED_DOM = {"7b9": [4, 10, 13, 19], "7#9": [4, 10, 15, 20], "7alt": [4, 10, 15, 20],
               "7#11": [4, 10, 14, 18], "7#5": [4, 10, 14, 20], "7b5": [4, 10, 14, 18]}


def family(quality: str) -> str:
    q = quality
    if q in ("maj7", "maj7#11", "+maj7"):
        return "maj"
    if q == "6":
        return "six"
    if q == "-6":
        return "min6"
    if q.startswith("7sus") or q == "sus4":
        return "sus"
    if q.startswith("7"):
        return "dom"
    if q == "-7b5":
        return "half"
    if q.startswith("dim"):
        return "dim"
    if q.startswith("-"):
        return "min"
    return "maj"


# Root-position shells, the root under the third and seventh a tenth apart.
ROOTED = {"maj": [0, 11, 16], "dom": [0, 10, 16], "min": [0, 10, 15], "half": [0, 10, 15],
          "dim": [0, 9, 15], "six": [0, 9, 16], "min6": [0, 9, 15], "sus": [0, 10, 17]}


# Three close notes, the way an organist comps: thirds and fourths stacked, the
# root left to the bass. Two positions each.
CLOSE3 = {
    "maj": ([4, 7, 11], [11, 14, 16]), "dom": ([4, 9, 10], [10, 14, 16]),
    "min": ([3, 7, 10], [10, 14, 15]), "half": ([3, 6, 10], [10, 15, 18]),
    "dim": ([3, 6, 9], [9, 15, 18]), "six": ([4, 9, 14], [9, 14, 16]),
    "min6": ([3, 9, 14], [9, 14, 15]), "sus": ([5, 10, 14], [10, 14, 17]),
}
CLOSE3_ALT = {"7b9": ([4, 10, 13], [10, 13, 16]), "7#9": ([4, 10, 15], [10, 15, 16]),
              "7alt": ([4, 10, 15], [10, 15, 20]), "7#11": ([4, 10, 18], [10, 16, 18]),
              "7#5": ([4, 8, 10], [10, 16, 20]), "7b5": ([4, 6, 10], [10, 16, 18])}


def shapes(chord: dict, kind: str) -> list[list[int]]:
    fam = family(chord["quality"])
    if kind == "close3":
        return list(CLOSE3_ALT.get(chord["quality"], CLOSE3[fam]))
    if kind == "shell":
        return [SHELLS[fam]]
    if kind == "rooted":
        return [ROOTED[fam]]
    a, b = ROOTLESS[fam]
    if fam == "dom" and chord["quality"] in ALTERED_DOM:
        alt = ALTERED_DOM[chord["quality"]]
        return [alt, [alt[1], alt[2], alt[0] + 12, alt[3]]]
    if kind == "three":
        return [a[:3], b[:3]]
    return [a, b]


def place(chord: dict, kind: str, previous: list[int] | None, top_target: float,
          low: int, high: int) -> list[int]:
    """Choose the voicing that moves least from the last one and keeps its top note
    near where the style likes to sit."""
    root = B.PITCH[chord["root"]]
    best, best_cost = None, 1e9
    for steps in shapes(chord, kind):
        for octave in range(2, 7):
            notes = [12 * octave + root + s for s in steps]
            if notes[0] < low or notes[-1] > high:
                continue
            cost = abs(notes[-1] - top_target) * 0.6
            if previous:
                cost += B.movement(notes, previous) * 1.0
                if notes == previous:
                    cost += 6           # a player moves something
            if cost < best_cost:
                best, best_cost = notes, cost
    return best or sorted(B.near((root + s) % 12, int(top_target) - 5, low, high) for s in shapes(chord, kind)[0])


def fill_notes(chord: dict, count: int, last_top: int, rng: random.Random, low: int, high: int) -> list[int]:
    """A note or two from the chord-scale near the top of the last voicing: the answering
    figures between chords."""
    p = pitches(chord)
    pcs = p["scale_pcs"] or p["chord_pcs"]
    pool = [n for n in range(max(low, last_top - 7), min(high, last_top + 7) + 1) if n % 12 in pcs]
    if not pool:
        return [last_top]
    first = rng.choice(pool)
    if count == 1:
        return [first]
    below = [n for n in pool if 2 <= first - n <= 9]
    return sorted([first, rng.choice(below)]) if below else [first]


# ---- the band ----------------------------------------------------------------------

class Realiser:
    def __init__(self, style: dict, seed: int = 1, gm_kit: bool = False):
        self.s = style
        self.rng = random.Random(f"{style['name']}:{seed}")

    def realise(self, chart: dict, choruses: int = 1, ending: bool = False) -> dict:
        total, bpb = chart["total"], chart["beats_per_bar"]
        parts = {"piano": [], "bass": [], "drums": []}
        lo, hi = self.s["comp"]["density_by_chorus"]
        seq = []                                   # every chord of the performance, with how busy its chorus is
        for c in range(choruses):
            offset = c * total
            # The first chorus lays back; middle ones build; the last eases off.
            if choruses == 1:
                density = (lo + hi) / 2
            else:
                shape = [0.25, 0.75, 1.0, 0.6]
                density = lo + (hi - lo) * shape[min(c, 3) if c < choruses - 1 else 3]
            busy = density / ((lo + hi) / 2)
            seq += [(ch | {"beat": ch["beat"] + offset}, busy) for ch in chart["chords"]]
            if self.s.get("feel") == "even":
                parts["bass"] += self.bass_even(chart, offset)
                parts["drums"] += self.drums_even(total, offset, self.s["drums"]["patterns"])
                if "perc" in self.s:
                    parts.setdefault("perc", [])
                    parts["perc"] += self.drums_even(total, offset, self.s["perc"]["patterns"])
            else:
                parts["bass"] += self.bass(chart, offset, c, bpb)
                parts["drums"] += self.drums(total, offset, bpb)
        if self.s.get("feel") == "even":
            parts["piano"] = self.comp_even([c for c, _ in seq], choruses * total)
            self._hit_log = []
        else:
            parts["piano"] = self.comp(chart, seq, choruses * total, bpb)
        hit_log = self._hit_log
        end = choruses * total
        if ending:
            parts_end = self.ending(chart, end, bpb)
            for k in parts:
                parts[k] += parts_end.get(k, [])
            end += 3 * bpb                           # two bars of ending and a bar to ring out
        # Which chord each comping hit voices, as (time, the chord's start): for tests.
        return {"parts": parts, "total_beats": end, "style": self.s["name"], "hits": hit_log}

    # -- comping --

    def comp(self, chart: dict, seq: list, total: float, bpb: int) -> list[dict]:
        """Comp chord by chord.

        A chord shorter than a bar gets one hit at most: on it, pushed a triplet
        ahead, or laid back. Only a chord lasting a bar or more can take another,
        and never close to the first (`min_gap` beats). How often a chord is left
        empty, how often a long one is answered, how long each hit holds and how
        often the answer is a single note all move from the style's medium-tempo
        numbers to its fast ones as the tempo rises, so a burner stays uncluttered.
        """
        cs = self.s["comp"]
        p = self._at_tempo(chart.get("tempo") or self.s["tempo"])
        hits: list[tuple[float, dict, bool]] = []          # (time, chord, is_answer)
        for chord, busy in seq:
            start, length = chord["beat"], chord["beats"]
            if length < bpb and self.rng.random() < p["skip_short"] / busy:
                continue
            offsets = [o for o in p["first_hit"] if -0.34 <= float(o) < length - 0.25]
            first = start + float(self.rng.choices(offsets, [p["first_hit"][o] for o in offsets])[0])
            if hits and first - hits[-1][0] < p["min_any_gap"]:
                first = start if start - hits[-1][0] >= p["min_any_gap"] else None
            if first is None:
                continue
            hits.append((first, chord, False))
            if length >= bpb:
                last = first
                bars = int(length // bpb)
                for _ in range(bars):
                    if self.rng.random() >= min(0.95, p["answer_per_bar"] * busy):
                        continue
                    choices = [start + b for b in self._grid(length)
                               if start + b - last >= p["min_gap"] and start + b <= start + length - 0.75]
                    if not choices:
                        break
                    at = self.rng.choices(choices, [cs["slot_weights"][round(((c - start) % bpb) * 3) % SLOTS] + 0.01
                                                    for c in choices])[0]
                    hits.append((at, chord, True))
                    last = at
        hits.sort(key=lambda h: h[0])
        self._hit_log = [(round(t, 4), chord["beat"]) for t, chord, _ in hits]
        notes, previous, last_top = [], None, int(cs["top_note"])
        low, high = cs["range"]
        for i, (t, chord, answer) in enumerate(hits):
            room = (hits[i + 1][0] if i + 1 < len(hits) else total) - t
            kind = self.rng.choices(list(cs["kinds"]), list(cs["kinds"].values()))[0]
            if answer and self.rng.random() < p["answer_single"]:
                kind = "single" if self.rng.random() < 0.6 else "dyad"
            elif kind in ("single", "dyad"):
                kind = "four"
            length = self._length(p["length"], room)
            vel = max(0.2, min(1.0, self.rng.gauss(cs["velocity"][0], cs["velocity"][1])))
            if round((t % bpb) * 3) % 3 != 0:            # off the beat: lean on it
                vel = min(1.0, vel + cs.get("offbeat_accent", 0.03))
            if kind in ("single", "dyad"):
                keys = fill_notes(chord, 1 if kind == "single" else 2, last_top, self.rng, low, high)
            else:
                keys = place(chord, kind, previous, last_top * 0.3 + cs["top_note"] * 0.7, low, high)
                previous = keys
                last_top = keys[-1]
            at = t
            if at < 0:                                  # a push before the very top wraps to the end
                at += total
                if any(abs(at - h[0]) < cs["medium"]["min_any_gap"] for h in hits):
                    continue
            for k in keys:
                notes.append({"key": int(k), "start": round(at, 4), "length": round(length, 4),
                              "velocity": round(vel, 3)})
        return notes

    @staticmethod
    def _grid(length: float) -> list[float]:
        """Beats and swung off-beats inside a chord, as offsets from its start."""
        out, b = [], 0.0
        while b < length:
            out += [b, b + B.SWING]
            b += 1
        return [x for x in out if x < length]

    def _at_tempo(self, tempo: float) -> dict:
        """The style's comping numbers at this tempo: its medium-tempo set below
        `fast_from`'s lower end, its fast set above the upper end, a blend between."""
        cs = self.s["comp"]
        med, fast = cs["medium"], cs["fast"]
        lo, hi = cs["fast_from"]
        w = 0.0 if tempo <= lo else 1.0 if tempo >= hi else (tempo - lo) / (hi - lo)
        out = {}
        for k, a in med.items():
            b = fast.get(k, a)
            if isinstance(a, dict):
                keys = set(a) | set(b)
                out[k] = {x: a.get(x, 0) * (1 - w) + b.get(x, 0) * w for x in keys}
            else:
                out[k] = a * (1 - w) + b * w
        return out

    def _waltz(self, weights: list[float]) -> list[float]:
        # Three beats: beat 1, the "and"s and beat 3 carry the weight of a jazz waltz.
        return [weights[0], weights[1], weights[2], weights[3], weights[4], weights[5],
                weights[9], weights[10], weights[11]]

    def _length(self, dist: dict, room: float) -> float:
        kind = self.rng.choices(list(dist), list(dist.values()))[0]
        span = {"short": (0.25, 0.45), "medium": (0.6, 1.3), "long": (1.6, 3.5)}[kind]
        return max(0.2, min(self.rng.uniform(*span), max(0.25, room - 0.05)))

    @staticmethod
    def _chord_at(chords: list[dict], t: float) -> dict:
        for c in chords:
            if c["beat"] <= t < c["beat"] + c["beats"]:
                return c
        return chords[-1]

    @staticmethod
    def _next_change(chords: list[dict], t: float, total: float) -> float | None:
        later = [c["beat"] for c in chords if c["beat"] > t]
        return later[0] if later else total

    # -- bass --

    def bass(self, chart: dict, offset: float, chorus: int, bpb: int) -> list[dict]:
        bs = self.s["bass"]
        chords = chart["chords"]
        walk = self.jazz_walk(chords, bs) if bs.get("walk") == "chromatic" else B.walking_bass(chords, bpb)
        two_feel_until = chart["total"] * bs.get("two_feel_first_chorus_share", 0) if chorus == 0 else 0
        out = []
        for n in walk:
            if n["start"] < two_feel_until:
                if n["start"] % 2 != 0:
                    continue
                n = n | {"length": 1.8}
            vel = max(0.3, min(1.0, self.rng.gauss(bs["velocity"][0], bs["velocity"][1])))
            if n["start"] % bpb == 0:
                vel = min(1.0, vel + 0.05)
            out.append(n | {"start": n["start"] + offset, "velocity": round(vel, 3)})
        return out

    def jazz_walk(self, chords: list[dict], bs: dict) -> list[dict]:
        """A walking line the way a bass player builds one: a chord tone on the strong
        beats (the root on the change, then the third, fifth or seventh), a passing note
        between them (a scale step, or a chromatic one where the gap is a whole tone),
        and the last beat leading into the next chord by a semitone, a scale step or
        its fifth. Now and then a ghosted triplet pickup."""
        low, high = bs.get("range", [B.BASS_LOW, B.BASS_HIGH])
        a = bs.get("approach", {"below": 0.35, "above": 0.30, "step": 0.2, "fifth": 0.15})
        notes, prev, direction = [], None, 1
        for i, chord in enumerate(chords):
            nxt = chords[i + 1] if i + 1 < len(chords) else chords[0]
            root = B.PITCH[chord.get("bass") if chord.get("bass") in B.PITCH else chord["root"]]
            p = pitches(chord)
            scale = set(p["scale_pcs"] or p["chord_pcs"]) | {root}
            tones = [pc for pc in p["chord_pcs"] if pc != root]
            first_pc = root if self.rng.random() > bs.get("third_on_change", 0.1) or not tones else tones[0]
            start = B.near(first_pc, prev if prev is not None else (low + high) // 2, low, high)
            count = max(1, int(round(chord["beats"])))
            line = [None] * count
            line[0] = start
            # Strong beats: chord tones, moving in one direction and turning at the edges.
            here = start
            for k in range(2, count - 1, 2):
                cands = sorted({B.near(pc, here + direction * 4, low, high) for pc in [root, *tones]} - {here})
                ahead = [c for c in cands if (c - here) * direction > 0 and abs(c - here) <= 7]
                pick = min(ahead, key=lambda c: abs(c - here)) if ahead else None
                if pick is None:
                    direction = -direction
                    ahead = [c for c in cands if (c - here) * direction > 0 and abs(c - here) <= 7]
                    pick = min(ahead, key=lambda c: abs(c - here)) if ahead else here
                line[k] = pick
                here = pick
            # The last beat leads into the next chord.
            if count > 1:
                last_strong = next(x for x in reversed(line) if x is not None)
                target = B.near(B.PITCH[nxt["root"]], last_strong, low, high)
                r = self.rng.random()
                if r < a["below"]:
                    lead = target - 1
                elif r < a["below"] + a["above"]:
                    lead = target + 1
                elif r < a["below"] + a["above"] + a["step"]:
                    near_scale = [n for n in (target - 2, target + 2, target - 1, target + 1) if n % 12 in scale]
                    lead = near_scale[0] if near_scale else target - 1
                else:
                    lead = B.near((B.PITCH[nxt["root"]] + 7) % 12, last_strong, low, high)
                if line[count - 1] is None:
                    line[count - 1] = lead
            # Weak beats: passing notes between their neighbours.
            for k in range(1, count):
                if line[k] is not None:
                    continue
                before = line[k - 1]
                after = line[k + 1] if k + 1 < count and line[k + 1] is not None else before
                gap = after - before
                if abs(gap) == 2 and self.rng.random() < bs.get("chromatic_passing", 0.35):
                    line[k] = before + gap // 2
                else:
                    between = [n for n in range(min(before, after) + 1, max(before, after)) if n % 12 in scale]
                    if between:
                        line[k] = between[len(between) // 2]
                    else:                       # neighbours a semitone or less apart: step away and back
                        away = [n for n in (before + 2, before - 2, before + 1, before - 1) if n % 12 in scale and low <= n <= high]
                        line[k] = away[0] if away else before
            for k, key in enumerate(line):
                t = chord["beat"] + k
                notes.append({"key": int(key), "start": t, "length": 0.9, "velocity": 0.72})
                if k + 1 < len(line) and self.rng.random() < bs.get("pickup", 0.0):
                    notes[-1]["length"] = 0.6           # a ghosted triplet pickup, the note again
                    notes.append({"key": int(key), "start": t + B.SWING, "length": 0.25, "velocity": 0.5})
            prev = line[-1]
        return notes

    # -- straight-eighth styles (bossa nova) --
    # Patterns are probabilities per sixteenth over a two-bar cycle (32 slots), so
    # every cycle is a fresh take on the same groove.

    @staticmethod
    def _sounding(chords: list[dict], t: float) -> dict:
        for c in chords:
            if c["beat"] <= t < c["beat"] + c["beats"]:
                return c
        return chords[-1]

    def _tone(self, chord: dict, choice: list, near_to: int, low: int, high: int) -> int:
        names, weights = zip(*choice)
        pick = self.rng.choices(names, weights)[0]
        root = B.PITCH[chord.get("bass") if chord.get("bass") in B.PITCH else chord["root"]]
        fifth = 7 if "b5" not in chord["quality"] and "dim" not in chord["quality"] else 6
        pc = (root + {"R": 0, "5": fifth}.get(pick, 0)) % 12
        return B.near(pc, near_to, low, high)

    def comp_even(self, chords: list[dict], total: float) -> list[dict]:
        """A guitar's bossa: the thumb on the beats (root and fifth), chords on the
        syncopated off-beats, the next chord pushed in on the and-of-4."""
        gs = self.s["guitar"]
        low, high = gs["chord_range"]
        tlo, thi = gs["thumb_range"]
        notes, previous, thumb_last = [], None, (tlo + thi) // 2
        cycles = int(math.ceil(total / 8))
        figures = gs["figures"]
        names = list(figures)
        figure = names[0]
        for cyc in range(cycles):
            # A guitarist holds one figure through a phrase; a new phrase may switch.
            if cyc % max(1, gs["phrase_bars"] // 2) == 0:
                figure = self.rng.choices(names, [figures[n]["weight"] for n in names])[0]
            chords_on = set(figures[figure]["slots"])
            thumbs = figures[figure].get("thumb", gs["thumb"])
            for slot in range(32):
                t = cyc * 8 + slot / 4
                if t >= total:
                    break
                thumb = thumbs.get(str(slot))
                if thumb and self.rng.random() < gs["thumb_prob"]:
                    chord = self._sounding(chords, t)
                    if thumb.get("next") and self._sounding(chords, t + 0.5) is not chord:
                        chord = self._sounding(chords, t + 0.5)      # the bass pushes the next root in
                    key = self._tone(chord, thumb["tones"], thumb_last, tlo, thi)
                    thumb_last = key
                    notes.append({"key": key, "start": round(t, 4), "length": thumb["length"],
                                  "velocity": round(self.rng.uniform(*gs["thumb_velocity"]), 3)})
                if slot in chords_on:
                    chord = self._sounding(chords, t)
                    nxt = self._sounding(chords, t + 0.5)
                    if nxt is not chord and slot in gs["push_slots"]:
                        chord = nxt
                    keys = place(chord, gs.get("voicing", "close3"), previous, gs["top_note"], low, high)
                    previous = keys
                    if slot in figures[figure].get("accent", []):
                        # The accent is the higher part of the chord: a chord tone just above the top.
                        above = [k for k in range(keys[-1] + 2, keys[-1] + 7) if k % 12 in pitches(chord)["chord_pcs"]]
                        if above:
                            keys = keys + [above[0]]
                    gap = min([x for x in chords_on if x > slot] or [32 + min(chords_on)]) - slot
                    length = min(self.rng.uniform(*gs["chord_length"]), gap / 4 - 0.05)
                    vel = round(self.rng.uniform(*gs["chord_velocity"]), 3)
                    if slot in figures[figure].get("accent", []):
                        vel = min(1.0, vel + 0.12)
                    for k in keys:
                        notes.append({"key": int(k), "start": round(t, 4), "length": round(length, 3), "velocity": vel})
        return notes

    def bass_even(self, chart: dict, offset: float) -> list[dict]:
        bs = self.s["bass"]
        low, high = bs["range"]
        chords = chart["chords"]
        total = chart["total"]
        notes, last = [], (low + high) // 2
        for bar in range(int(total // 4)):
            for slot_str, spec in bs["pattern"].items():
                slot = int(slot_str)
                t = bar * 4 + slot / 4
                if t >= total or self.rng.random() >= spec["prob"]:
                    continue
                chord = self._sounding(chords, t)
                nxt = self._sounding(chords, t + 0.5)
                if nxt is not chord and self.rng.random() < spec.get("push_next", 0):
                    chord = nxt
                key = self._tone(chord, spec["tones"], last, low, high)
                last = key
                notes.append({"key": key, "start": round(offset + t, 4), "length": spec["length"],
                              "velocity": round(self.rng.uniform(*bs["velocity_range"]), 3)})
        return notes

    def drums_even(self, total: float, offset: float, patterns: list[dict]) -> list[dict]:
        notes = []
        for layer in patterns:
            for cyc in range(int(math.ceil(total / 8))):
                for slot, prob in enumerate(layer["slots"]):
                    t = cyc * 8 + slot / 4
                    if t >= total or self.rng.random() >= prob:
                        continue
                    lo, hi = layer.get("velocity", [0.5, 0.7])
                    if slot in layer.get("accent", []):
                        lo, hi = lo + 0.2, hi + 0.2
                    elif slot % 4 == 0:
                        lo, hi = lo + 0.05, hi + 0.05
                    notes.append({"key": layer["note"], "start": round(offset + t, 4), "length": 0.3,
                                  "velocity": round(min(1.0, self.rng.uniform(lo, hi)), 3)})
        return notes

    # -- drums --

    def drums(self, total: float, offset: float, bpb: int) -> list[dict]:
        ds = self.s["drums"]
        notes = []
        swing = B.SWING
        bars = int(total // bpb)
        for bar in range(bars):
            t0 = offset + bar * bpb
            if "time" in ds:
                notes += self._time(ds["time"], t0, bpb)
            for beat in range(bpb if "time" not in ds else 0):
                t = t0 + beat
                notes.append({"key": ds["ride_note"], "start": t, "length": 0.5,
                              "velocity": round(self.rng.uniform(0.62, 0.72) + (0.06 if beat % 2 else 0), 3)})
                skip_beats = (1, 3) if bpb == 4 else (1, 2)
                if beat in skip_beats and self.rng.random() < ds["ride_skip"]:
                    notes.append({"key": ds["ride_note"], "start": t + swing, "length": 0.4,
                                  "velocity": round(self.rng.uniform(0.48, 0.58), 3)})
                if beat in skip_beats and ds["hat_on_2_and_4"]:
                    notes.append({"key": HAT_PEDAL, "start": t, "length": 0.25, "velocity": 0.62})
            # Snare and kick comping: light, on the off-beats, a few a bar.
            for key, rate, vel, where in ((ds["snare_note"], ds["snare_per_bar"], ds["snare_velocity"], ds.get("snare_slots")),
                                          (KICK, ds["kick_per_bar"], ds["kick_velocity"], ds.get("kick_slots"))):
                for _ in range(self._poisson(rate)):
                    if where:                                  # placed by the style's own slot weights
                        slot = self.rng.choices(range(len(where)), where)[0]
                        at = (slot // 3) + (slot % 3) / 3
                        if at >= bpb:
                            continue
                    else:
                        beat = self.rng.randrange(bpb)
                        at = beat + (swing if self.rng.random() < 0.7 else 0)
                    notes.append({"key": key, "start": round(t0 + at, 4), "length": 0.25,
                                  "velocity": round(self.rng.uniform(vel - 0.08, vel + 0.08), 3)})
            # A short fill at the end of every eighth bar.
            if ds.get("fill_every") and (bar + 1) % ds["fill_every"] == 0 and bar + 1 < bars:
                for k, at in enumerate((bpb - 1, bpb - 1 + 1 / 3, bpb - 1 + swing)):
                    notes.append({"key": ds["snare_note"], "start": round(t0 + at, 4), "length": 0.2,
                                  "velocity": round(0.45 + 0.08 * k, 3)})
        return notes

    def _time(self, layers: list[dict], t0: float, bpb: int) -> list[dict]:
        """Time-keeping layers: each plays its beats with a probability, and the swung
        skip note after some of them ("ding, ding-a")."""
        out = []
        for layer in layers:
            for beat in layer["beats"]:
                if beat >= bpb or self.rng.random() >= layer.get("prob", 1.0):
                    continue
                lo, hi = layer.get("velocity", [0.6, 0.7])
                out.append({"key": layer["note"], "start": t0 + beat, "length": 0.4,
                            "velocity": round(self.rng.uniform(lo, hi), 3)})
                if self.rng.random() < layer.get("skip", 0.0):
                    out.append({"key": layer["note"], "start": t0 + beat + B.SWING, "length": 0.3,
                                "velocity": round(self.rng.uniform(lo - 0.12, hi - 0.12), 3)})
        return out

    def _poisson(self, rate: float) -> int:
        limit, k, p = math.exp(-rate), 0, 1.0
        while True:
            p *= self.rng.random()
            if p <= limit:
                return k
            k += 1

    # -- ending --

    def ending(self, chart: dict, at: float, bpb: int) -> dict:
        """Two bars on the tonic of the tune's key, led in by a drum fill: a 13 chord for a
        blues, a 6/9 for a major key, a minor 6/9 for a minor one. Cymbal and bass ring out."""
        key = chart.get("key") or chart["chords"][0]["root"]
        minor = key[0].islower()
        root = key[0].upper() + key[1:]
        blues = not minor and chart["chords"][0]["quality"].startswith("7") and chart["chords"][0]["root"] == root
        if blues:
            quality, shape = "7", [4, 9, 10, 14]          # 3, 13, b7, 9
        elif minor:
            quality, shape = "-6", [3, 9, 14, 19]         # b3, 6, 9, 5
        else:
            quality, shape = "6", [4, 9, 14, 19]          # 3, 6, 9, 5
        cs = self.s["comp"]
        low, high = cs["range"]
        rpc = B.PITCH[root]
        top = cs["top_note"]
        base = min(range(low - 12, high + 1), key=lambda n: abs(n + shape[-1] - top) if n % 12 == rpc else 999)
        keys = [base + s for s in shape]
        bass_key = B.near(rpc, 36, B.BASS_LOW, B.BASS_HIGH)
        ring = 2 * bpb + 2
        drums = [{"key": self.s["drums"]["ending_note"], "start": at, "length": ring, "velocity": 0.8},
                 {"key": KICK, "start": at, "length": 0.5, "velocity": 0.7}]
        # A short fill on the last beat before it.
        snare = self.s["drums"].get("snare_note", 37)
        for k, off in enumerate((-1.0, -2 / 3, -1 / 3)):
            drums.append({"key": snare, "start": at + off, "length": 0.2, "velocity": round(0.45 + 0.1 * k, 3)})
        out = {"piano": [{"key": k, "start": at, "length": ring, "velocity": 0.55} for k in keys],
               "bass": [{"key": bass_key, "start": at, "length": ring, "velocity": 0.72}],
               "drums": drums}
        return out


def to_project(result: dict, tempo: float | None = None, patches: dict | None = None) -> dict:
    """A Jazz Lab project of the result, on the style's own instruments unless
    `patches` names others ({"piano": "Grand Piano"})."""
    style = load_style(result["style"])
    total = result["total_beats"]
    rack, conns, tracks = [], [], []
    order = [p for p in ("piano", "bass", "drums", "perc") if p in result["parts"]]
    for i, part in enumerate(order):
        instrument = (patches or {}).get(part) or style["instruments"][part]
        folder = "drum_sampler" if part in ("drums", "perc") else "multi_sampler"
        dev = i + 1
        label = style.get("labels", {}).get(part, part.title())
        rack.append(B.device(dev, B.load_patch(f"{folder}/{instrument}.orpt"), f"{label} ({instrument})"))
        for port in (0, 1):
            conns.append({"from": {"device": dev, "port": port},
                          "to": {"device": B.HARDWARE_ID, "port": i * 2 + port}})
        notes = []
        for n in result["parts"][part]:
            note = dict(n)
            if note["start"] < 0:
                continue
            if note["start"] >= total:
                note["start"] -= total
            notes.append(note)
        tracks.append({"device": dev, "snap": 0.25, "via_cv": False,
                       "clips": [{"start": 0.0, "length": total, "notes": notes}]})
    return {
        "version": 1,
        "rack": {"devices": rack, "connections": conns, "next_id": len(order) + 1},
        "song": {"tracks": tracks},
        "tempo_bpm": float(tempo or style["tempo"]),
        "time_sig_num": style.get("beats_per_bar", 4), "time_sig_denom": 4,
        "loop_enabled": True, "loop_start_beats": 0.0, "loop_end_beats": total,
        "click_enabled": False,
        "mixer_levels": (style.get("mix", [0.8, 0.85, 0.75]) + [0.8] * B.MIXER_CHANNELS)[:B.MIXER_CHANNELS],
        "mixer_pans": [0.0] * B.MIXER_CHANNELS,
        "mixer_mutes": [False] * B.MIXER_CHANNELS,
        "mixer_solos": [False] * B.MIXER_CHANNELS,
        "mixer_master": 0.8,
    }
