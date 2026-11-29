"""A project's parts as a Guitar Pro 5 file: the comping as guitar tab, the bass
as bass tab, the drums as a drum track.

Why not MIDI: TuxGuitar's MIDI import rounds every length down to a plain note
value (no dots, no triplets) and cannot be told to swing, so a MIDI file lost
the comping's rhythm there. A .gp5 says it directly: each chord's start and
length on the eighth, dotted and tied as needed, and swing as Guitar Pro's
"triplet feel", so it reads like a chart and plays back swung.

The strings and frets are chosen here. A piano voicing can hold more than a
guitar can play; such a chord is thinned until it fits (see fit_guitar), and
every thinned chord is counted so the export can say so.

Given the chart, each comping chord is named with the chart chord it voices,
with a diagram of its shape: a rootless voicing reads as some other chord
without it. A chord played on the "and" just before a change that only fits
the next chord is named for that one and marked "early" (see chord_names).
"""
from __future__ import annotations

from itertools import combinations
from pathlib import Path

from jazzlab.midifile import JAZZ_KIT_TO_GM, for_notation, program
from jazzlab.notation import PITCH_CLASS
from jazzlab.scales import CHORD

GUITAR = (64, 59, 55, 50, 45, 40)     # string 1 (high E) to string 6, standard tuning
BASS = (43, 38, 33, 28)               # G D A E
TOP_FRET = 17                         # highest fret a chord shape may use
STRETCH = 4                           # frets a hand covers, open strings aside

# Lengths in eighths, as Guitar Pro note values: (eighths, value, dotted).
VALUES = [(8, 1, False), (6, 2, True), (4, 2, False), (3, 4, True), (2, 4, False), (1, 8, False)]


MAJOR = {"C": 0, "G": 1, "D": 2, "A": 3, "E": 4, "B": 5, "F#": 6, "C#": 7,
         "F": -1, "Bb": -2, "Eb": -3, "Ab": -4, "Db": -5, "Gb": -6, "Cb": -7}
MINOR = {"A": 0, "E": 1, "B": 2, "F#": 3, "C#": 4, "G#": 5, "D#": 6, "A#": 7,
         "D": -1, "G": -2, "C": -3, "F": -4, "Bb": -5, "Eb": -6, "Ab": -7}


def key_signature(key: str) -> tuple[int, int]:
    """(sharps or -flats, minor) for a key as Jazz Lab writes it: "F", "Bb", and
    minor in lower case ("e") or with a minus ("F-"). An unknown key is C."""
    key = (key or "").strip()
    minor = key[:1].islower() or key.endswith(("-", "m"))
    name = key.rstrip("-m")
    name = name[:1].upper() + name[1:]
    table = MINOR if minor else MAJOR
    return (table[name], int(minor)) if name in table else (0, 0)


# Notes a comper adds over a chord besides its own tones, in semitones above the root.
TENSIONS = {"dominant": {1, 2, 3, 6, 8, 9},       # b9 9 #9 #11 b13 13
            "major": {2, 6, 9, 11},              # 9 #11 6 7
            "minor": {2, 5, 8, 9, 10},           # 9 11 b13 6 b7
            "diminished": {2, 5, 8, 11},
            "sus": {2, 4, 9, 10}}


def family(quality: str) -> str:
    tones = set(CHORD.get(quality, CHORD["7"]))
    if 5 in tones and not tones & {3, 4}:
        return "sus"
    if {3, 6} <= tones:
        return "diminished"
    if 3 in tones and 4 not in tones:
        return "minor"
    return "dominant" if 10 in tones else "major"


def fits(pcs: set[int], chord: dict) -> bool:
    """Every note is one of the chord's tones, a usual tension over it, or its slash bass."""
    root = PITCH_CLASS[chord["root"]]
    allowed = {(root + t) % 12 for t in set(CHORD.get(chord["quality"], CHORD["7"])) | TENSIONS[family(chord["quality"])]}
    if chord.get("bass") in PITCH_CLASS:
        allowed.add(PITCH_CLASS[chord["bass"]])
    return pcs <= allowed


def chord_names(timeline: list[tuple[int, int, list]], chart: list[dict]) -> dict[int, tuple[str, bool]]:
    """{start in eighths: (chart symbol, early)} for the comping chords that start a new name.

    `chart` holds the chords in project beats ({beat, beats, symbol, root, quality,
    bass}). A chord voices the chart chord under it, unless it falls on the "and"
    just before a change and fits the next chord, and either doesn't fit the one
    under it or is held over the change: then it's that next chord, early. A
    chord past the chart (a style's ending) has no name."""
    chart = [c for c in chart if c.get("root") in PITCH_CLASS]
    names, last = {}, None
    for on, length, keys in timeline:
        at = on / 2
        here = next((c for c in chart if c["beat"] <= at < c["beat"] + c["beats"]), None)
        if here is None:
            continue
        pcs = {k % 12 for k, _ in keys}
        nxt = next((c for c in chart if at < c["beat"] <= at + 0.5), None)
        early = (nxt is not None and fits(pcs, nxt)
                 and (not fits(pcs, here) or (on + length) / 2 > nxt["beat"]))
        symbol = (nxt if early else here)["symbol"]
        if symbol != last:
            names[on] = (symbol, early)
        last = symbol
    return names


def is_swing(starts: list[float]) -> bool:
    """Upbeats nearer two thirds into the beat than half way: a swing feel."""
    swung = sum(1 for s in starts if abs(s % 1 - 2 / 3) < 0.1)
    straight = sum(1 for s in starts if abs(s % 1 - 0.5) < 0.1)
    return swung > straight


def shape(keys: list[int], strings: tuple[int, ...], near: float | None) -> list[tuple[int, int]] | None:
    """The best (string, fret) for each key, high note on the high string, or
    None if no hand can hold them: within STRETCH frets, open strings aside."""
    keys = sorted(keys, reverse=True)
    best, best_cost = None, None
    for chosen in combinations(range(len(strings)), len(keys)):
        frets = [k - strings[s] for k, s in zip(keys, chosen)]
        if min(frets) < 0 or max(frets) > TOP_FRET:
            continue
        fretted = [f for f in frets if f > 0]
        span = max(fretted) - min(fretted) if fretted else 0
        if span > STRETCH:
            continue
        where = sum(fretted) / len(fretted) if fretted else 0
        skipped = chosen[-1] - chosen[0] + 1 - len(chosen)          # muted strings inside the shape
        cost = span + skipped + (abs(where - near) * 0.3 if near is not None else where * 0.1)
        if best_cost is None or cost < best_cost:
            best, best_cost = [(s + 1, f) for s, f in zip(chosen, frets)], cost
    return best


def fit_guitar(keys: list[int], near: float | None) -> tuple[list[tuple[int, int]], int]:
    """A voicing a guitarist can play, and how many notes it lost.

    The top note always stays: it is the line the comping sings. Notes below
    the low E go up an octave. Then, until a hand can hold it, the voicing
    loses first a lower copy of a note already in it (a piano's two hands
    double), then its lowest note - the bass is playing that ground anyway.
    Notes above the neck (fret TOP_FRET on the high E) come down an octave.
    """
    low, high = min(GUITAR), GUITAR[0] + TOP_FRET
    ks = set()
    for k in keys:
        while k < low:
            k += 12
        while k > high:
            k -= 12
        ks.add(k)
    ks = sorted(ks, reverse=True)
    lost = len(keys) - len(ks)
    while True:
        got = shape(ks, GUITAR, near) if len(ks) <= len(GUITAR) else None
        if got or len(ks) == 1:
            return (got or shape(ks, GUITAR, None) or [(1, max(0, ks[0] - GUITAR[0]))]), lost
        seen, double = set(), None
        for k in ks:                                   # highest first
            if k % 12 in seen:
                double = k
            seen.add(k % 12)
        ks.remove(double if double is not None else ks[-1])
        lost += 1


def fit_bass(key: int, near: float | None) -> tuple[int, int]:
    while key < min(BASS):
        key += 12
    options = [(s + 1, key - v) for s, v in enumerate(BASS) if 0 <= key - v <= 20]
    if not options:
        return (1, key - BASS[0])
    return min(options, key=lambda o: (abs(o[1] - near) if near is not None else o[1], o[0]))


def pieces(at: int, length: int, bar: int, rest: bool = False) -> list[tuple[int, int, bool]]:
    """Split `length` eighths from `at` into note values: (eighths, value, dotted).
    A rest starting on an "and" takes an eighth up to the beat first, the way a
    chart writes it; a held chord may start there as a longer value."""
    out = []
    if rest and at % 2 and length > 1:
        out.append((1, 8, False))
        at += 1
        length -= 1
    while length > 0:
        for size, value, dotted in VALUES:
            # Whole and dotted half notes start a bar; a half note starts a beat.
            if size <= length and at + size <= bar and (size < 4 or at % 2 == 0) and (size < 6 or at == 0):
                out.append((size, value, dotted))
                at += size
                length -= size
                break
    return out


def events(notes: list[dict], clip_start: float) -> list[tuple[int, int, list[tuple[int, float]]]]:
    """(start, length, [(key, velocity)]) per chord, in eighths on the written grid.
    One length per chord, ending at its longest note or the next chord."""
    by_start: dict[int, list] = {}
    for n in notes:
        start = clip_start + n["start"]
        on = round(for_notation(start) * 2)
        off = max(on + 1, round(for_notation(start + n["length"]) * 2))
        by_start.setdefault(on, []).append((off, n["key"], n["velocity"]))
    starts = sorted(by_start)
    out = []
    for i, on in enumerate(starts):
        end = max(off for off, _, _ in by_start[on])
        if i + 1 < len(starts):
            end = min(end, starts[i + 1])
        keys = {}
        for _, key, vel in by_start[on]:
            keys[key] = max(keys.get(key, 0), vel)
        out.append((on, end - on, sorted(keys.items())))
    return out


def write(project: dict, path: Path, tempo: float, title: str = "", key: str = "",
          chart: list[dict] | None = None) -> dict:
    """Write `project` as a .gp5. Returns {parts: [...], thinned: chords that lost notes,
    named / early: comping chords given a chart chord's name, and how many of those
    came early}. Without `chart` nothing is named.

    Every note is written at one loudness: the player's accents became a
    dynamic marking on nearly every chord, which buried the voicings."""
    import guitarpro
    from guitarpro import models as gm

    num, den = project.get("time_sig_num", 4), project.get("time_sig_denom", 4)
    bar = num * 8 // den                                       # eighths in a bar
    devices = {d["id"]: d for d in project["rack"]["devices"]}
    tracks = []
    for track in project["song"]["tracks"]:
        device = devices.get(track["device"], {})
        name = (device.get("custom_name") or device.get("patch_name") or "Part").split(" (")[0]
        patch = device.get("patch_name") or ""
        drums = device.get("kind") == "DrumSampler" or name.lower().startswith("drum")
        remap = JAZZ_KIT_TO_GM if device.get("kind") == "DrumSampler" and patch == "Jazz Kit" else {}
        notes = [n | {"key": remap.get(n["key"], n["key"])} | {"start": c.get("start", 0) + n["start"]}
                 for c in track["clips"] for n in c["notes"]]
        role = "drums" if drums else "bass" if "bass" in name.lower() else "guitar"
        tracks.append((name, patch, role, notes))

    starts = [n["start"] for _, _, role, notes in tracks if role != "drums" for n in notes]
    swing = is_swing(starts)
    last = max((n["start"] + n["length"] for *_, notes in tracks for n in notes), default=0)
    bars = max(1, -(-round(for_notation(max(last, project.get("loop_end_beats", 0))) * 2) // bar))

    song = gm.Song()
    song.title = title
    song.tempo = int(round(tempo))
    song.tracks, song.measureHeaders = [], []
    for b in range(bars):
        song.measureHeaders.append(gm.MeasureHeader(
            number=b + 1, start=gm.Duration.quarterTime * (1 + b * bar // 2),
            timeSignature=gm.TimeSignature(numerator=num, denominator=gm.Duration(value=den)),
            keySignature=gm.KeySignature(key_signature(key)),
            tripletFeel=gm.TripletFeel.eighth if swing else gm.TripletFeel.none))

    report, thinned, channel, named, early = [], 0, 0, 0, 0
    for number, (name, patch, role, notes) in enumerate(tracks, 1):
        if role == "drums":
            strings, ch, instrument = [0] * 6, 9, 0
        else:
            strings = list(BASS if role == "bass" else GUITAR)
            ch = channel
            channel += 1 + (channel + 1 == 9)
            instrument = program(name, patch) if role == "bass" else 26     # jazz guitar
        track = gm.Track(song, number=number, name=name, isPercussionTrack=role == "drums",
                         strings=[gm.GuitarString(i + 1, v) for i, v in enumerate(strings)],
                         channel=gm.MidiChannel(channel=ch, effectChannel=ch, instrument=instrument))
        song.tracks.append(track)
        track.measures = []                    # a new Track comes with one empty bar
        for header in song.measureHeaders:
            track.measures.append(gm.Measure(track, header))

        near, placed = None, 0
        timeline = events(notes, 0.0)
        names = chord_names(timeline, chart) if role == "guitar" and chart else {}
        for i, (on, length, keys) in enumerate(timeline):
            if role == "drums":
                fingering = [(s + 1, k) for s, (k, _) in enumerate(keys[:6])]
            elif role == "bass":
                fingering = [fit_bass(keys[-1][0], near)]
                near = fingering[0][1]
            else:
                fingering, lost = fit_guitar([k for k, _ in keys], near)
                thinned += lost > 0
                fretted = [f for _, f in fingering if f > 0]
                near = sum(fretted) / len(fretted) if fretted else near
            timeline[i] = (on, length, fingering)
            placed += 1

        # Lay each bar out: rests in the gaps, each chord split at bar lines and
        # into note values, the pieces after the first tied to it.
        cursor = 0
        queue = list(timeline) + [(bars * bar, 0, [])]
        for on, length, fingering in queue:
            while cursor < on:                                   # rest up to the chord
                b, at = divmod(cursor, bar)
                if b >= bars:
                    break
                gap = min(on, (b + 1) * bar) - cursor
                for size, value, dotted in pieces(at, gap, bar, rest=True):
                    voice = track.measures[b].voices[0]
                    voice.beats.append(gm.Beat(voice, duration=gm.Duration(value=value, isDotted=dotted),
                                               status=gm.BeatStatus.rest))
                cursor += gap
            first = True
            label = names.get(on)
            remaining = length
            while remaining > 0:
                b, at = divmod(cursor, bar)
                if b >= bars:
                    break
                here = min(remaining, bar - at)
                for size, value, dotted in pieces(at, here, bar):
                    voice = track.measures[b].voices[0]
                    beat = gm.Beat(voice, duration=gm.Duration(value=value, isDotted=dotted),
                                   status=gm.BeatStatus.normal)
                    for string, fret in fingering:
                        beat.notes.append(gm.Note(
                            beat, value=fret, string=string, velocity=gm.Velocities.default,
                            type=gm.NoteType.normal if first else gm.NoteType.tie))
                    if first and label:
                        symbol, ahead = label
                        frets = dict(fingering)
                        fretted = [f for f in frets.values() if f > 0]
                        beat.effect.chord = gm.Chord(
                            length=len(GUITAR), name=symbol, sharp=False, add=False, show=True, newFormat=True,
                            firstFret=min(fretted, default=1),
                            strings=[frets.get(string, -1) for string in range(1, len(GUITAR) + 1)])
                        if ahead:
                            beat.text = "early"
                        named += 1
                        early += ahead
                    voice.beats.append(beat)
                    first = False
                cursor += here
                remaining -= here
        report.append({"name": name, "role": role, "chords": placed})

    with open(path, "wb") as out:
        guitarpro.write(song, out, version=(5, 1, 0))
    return {"parts": report, "thinned": thinned, "swing": swing, "bars": bars, "named": named, "early": early}
