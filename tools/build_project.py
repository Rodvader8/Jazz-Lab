#!/usr/bin/env python3
"""Turn a decoded standard into a Pengo project you can play along to.

Writes an .orsn holding an electric piano comping the changes, a walking bass, and a
swung ride. Pengo then plays it with a live tempo control and an editable loop
region, which is what practice actually needs - a rendered WAV is fixed the
moment it is written.

The project shape here mirrors one Pengo saved itself (captured via
tools/pengo/dump_reference_project.rs) rather than being inferred from the
structs, so the serialisation is known rather than assumed.

    python3 tools/build_project.py "Blues in F" [--tempo 120] [--key Bb] [--collection starter]
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).parent.parent
sys.path.insert(0, str(ROOT / "src"))
from jazzlab.transpose import transpose  # noqa: E402
from jazzlab.scales import pitches  # noqa: E402
# Sample paths inside patches are relative to instruments/, the player's
# working directory, so the projects built from them are portable too.
INSTRUMENTS = ROOT / "instruments"
OUT_DIR = ROOT / "projects"

MIXER_CHANNELS = 8
HARDWARE_ID = 0

# Semitones above the root. Covers all 21 qualities Jazz Lab voices.
CHORD = {
    "": [0, 4, 7],          "6": [0, 4, 7, 9],       "maj7": [0, 4, 7, 11],
    "maj7#11": [0, 4, 6, 7, 11],
    "7": [0, 4, 7, 10],     "7b9": [0, 1, 4, 7, 10], "7#9": [0, 3, 4, 7, 10],
    "7#11": [0, 4, 6, 7, 10], "7#5": [0, 4, 8, 10],  "7b5": [0, 4, 6, 10],
    "7sus4": [0, 5, 7, 10], "sus4": [0, 5, 7],
    "-": [0, 3, 7],         "-7": [0, 3, 7, 10],     "-6": [0, 3, 7, 9],
    "-7b5": [0, 3, 6, 10],  "-maj7": [0, 3, 7, 11],
    "dim": [0, 3, 6],       "dim7": [0, 3, 6, 9],
    "+": [0, 4, 8],         "+maj7": [0, 4, 8, 11],
}

PITCH = {"C": 0, "C#": 1, "Db": 1, "D": 2, "D#": 3, "Eb": 3, "E": 4, "Fb": 4,
         "F": 5, "E#": 5, "F#": 6, "Gb": 6, "G": 7, "G#": 8, "Ab": 8, "A": 9,
         "A#": 10, "Bb": 10, "B": 11, "Cb": 11}

# The jazz kits' channel order is the note map: TRIGGER_NOTE_BASE is 36.
KICK, SNARE, BRUSH_SNARE, HAT_PEDAL, HAT_CLOSED, RIDE, RIDE_BELL, BRUSH_RIDE = range(36, 44)

SWING = 2 / 3      # where the upbeat falls inside a swung beat

# Rhodes voicings live here, in the coordinates they were tuned in. Until
# 2026-10-06 the Rhodes patch sounded an octave above the note it was given, so
# what Rod approved by ear was these numbers plus 12. Now that the patch is
# right, the notes are written 12 higher (TUNED_OCTAVE, applied where they are
# emitted) so they sound exactly where they always did. The register is not
# raised in the constants themselves: several voicings tie exactly on score, and
# which one wins is decided by float rounding, so moving every number changed
# the winner in about 1% of tunes.
COMP_LOW, COMP_HIGH = 50, 74
TUNED_OCTAVE = 12

# Where the hands sit when nothing pulls them elsewhere, and how hard they are
# pulled back to it.
#
# Voice leading on its own drifts: each chord moves as little as possible from
# the last, and nothing returns it, so the register climbs. All The Things ran
# to a median top of D#5 and reached C6 that way. A weak anchor lets a voicing
# wander where the leading is worth it and brings it home afterwards, which
# makes the high register a variation rather than the resting place.
ANCHOR = 61
DRIFT = 0.45
BASS_LOW, BASS_HIGH = 28, 50      # E1 to D3


def load_patch(relative: str) -> dict:
    return json.loads((INSTRUMENTS / relative).read_text())


def near(pitch_class: int, target: int, lo: int, hi: int) -> int:
    """The note of this pitch class sitting closest to `target`, within range."""
    best = None
    for octave in range(0, 11):
        note = octave * 12 + pitch_class
        if lo <= note <= hi and (best is None or abs(note - target) < abs(best - target)):
            best = note
    return best if best is not None else max(lo, min(hi, target))


def quartal_shapes(chord: dict) -> list[tuple[list[int], int]]:
    """Every workable stack of fourths over this chord, with how good it is.

    Taking the notes from the chord-scale rather than stacking literal perfect
    fourths means every one is a note the chord-scale says belongs over this chord, so
    an altered dominant comes out altered. Each starting degree is scored,
    because a stack taken blindly from a scale throws up tritones and doubled
    voices: fourths score, the third scores more because it names the chord,
    and an altered dominant is rewarded for sounding its own tensions.

    A voicing with no third or seventh anywhere is refused. Fine on a record,
    where the bass and the ear fill it in; not on a practice track.
    """
    p = pitches(chord)
    if p["root"] is None or len(p["scale_pcs"]) < 6:
        return []
    degrees = sorted((pc - p["root"]) % 12 for pc in p["scale_pcs"])
    size = len(degrees)
    quality = chord.get("quality", "")

    # Build by interval rather than by scale index. Taking every third degree
    # works on a seven-note scale and wraps on a hexatonic, which is why sus
    # chords - the ones most worth voicing in fourths - never got one.
    ladder = sorted(d + 12 * octave for octave in range(3) for d in degrees)

    shapes = []
    for base in range(size):
        steps = [degrees[base]]
        for _ in range(3):
            want = steps[-1] + 5
            above = [d for d in ladder if d > steps[-1]]
            if not above:
                break
            steps.append(min(above, key=lambda d: (abs(d - want), d)))
        if len(steps) < 4:
            continue
        pcs = {step % 12 for step in steps}
        if not pcs & {3, 4, 10, 11}:
            continue
        if len(pcs) < len(steps) or steps[-1] - steps[0] > 24:
            continue
        # Base lifted so the two families score on the same scale; otherwise
        # the family preference below never gets to decide anything.
        score = 4 + 2 * sum(1 for a, b in zip(steps, steps[1:]) if b - a == 5)
        score += 3 if pcs & ({3} if "-" in quality else {4}) else 0
        for token, pc in (("b9", 1), ("#9", 3), ("#11", 6), ("#5", 8), ("b13", 8)):
            if token in quality and pc in pcs:
                score += 2
        shapes.append(([p["root"] + step for step in steps], score))
    return shapes


def rootless_shapes(chord: dict) -> list[tuple[list[int], int]]:
    """Guide-tone voicings: third and seventh, plus a ninth and a fifth.

    A stack of fourths is ambiguous on purpose, which is its whole appeal over
    a modal minor chord and its whole problem over a dominant or a tonic. These
    say plainly what the chord is: the third and seventh name it, the ninth
    colours it, and an altered dominant keeps whatever the symbol claims.
    """
    p = pitches(chord)
    if p["root"] is None:
        return []
    quality = chord.get("quality", "")
    tones = [t for t in CHORD.get(quality, CHORD["7"]) if t != 0]
    if not tones:
        return []
    degrees = {(pc - p["root"]) % 12 for pc in p["scale_pcs"]} or set(tones)
    # The ninth as the scale spells it, so b9 stays b9.
    ninth = next((d for d in (2, 1, 3) if d in degrees), None)
    notes = sorted({*tones, *([ninth] if ninth is not None else [])})
    if len(notes) < 3:
        return []
    third = 3 if "-" in quality else 4
    seventh = 11 if "maj7" in quality else (9 if "dim7" in quality else 10)

    shapes = []
    # Every rotation: the A and B forms and what lies between them.
    for turn in range(len(notes)):
        steps = [notes[(turn + n) % len(notes)] + 12 * ((turn + n) // len(notes))
                 for n in range(min(4, len(notes)))]
        if steps[-1] - steps[0] > 24:
            continue
        pcs = {step % 12 for step in steps}
        score = 6                                    # a plain, functional voicing
        score += 3 if third in pcs else -4           # it has to name the chord
        score += 2 if seventh in pcs else 0
        for token, pc in (("b9", 1), ("#9", 3), ("#11", 6), ("#5", 8), ("b13", 8), ("b5", 6)):
            if token in quality and pc in pcs:
                score += 2
        shapes.append(([p["root"] + step for step in steps], score))
    return shapes


def family_bonus(chord: dict) -> tuple[int, int]:
    """How much to favour quartal against guide-tone, for this chord.

    Fourths belong on the chords that can carry ambiguity - minor sevenths and
    sus chords, where the So What sound lives. A dominant needs its tritone
    heard and a tonic needs to sound like home, so those take the guide tones.
    """
    quality = chord.get("quality", "")
    if "b5" in quality:                    # half-diminished: the b5 must speak
        return 0, 9
    if "sus" in quality:
        return 9, 0
    if "-" in quality:                     # minor seventh, minor sixth
        return 9, 0
    return 0, 9                            # dominants, tonics, everything else


def movement(new: list[int], previous: list[int]) -> float:
    """How far the hands travel between two voicings.

    Each voice is charged the distance to the nearest note of the chord before
    it, and the top voice again on top of that: it is the one an ear follows,
    so a leap there is worth more than the same leap inside the chord.
    """
    inner = sum(min(abs(k - q) for q in previous) for k in new) / len(new)
    return inner + abs(max(new) - max(previous)) * 0.5


# How hard voice leading pulls against picking the best-sounding shape. High
# enough to decide between two good shapes, not so high that it will take a
# poor one to save a couple of semitones.
LEADING = 1.2


def voicing(chord: dict, previous: list[int] | None, centre: float) -> list[int]:
    """The stack that sounds right and moves least from the chord before it.

    Each shape is placed at whichever octave sits closest to the last voicing,
    then judged on both counts together. Choosing purely on sound lets
    consecutive chords leap further than a player's hands would.
    """
    quartal_weight, rootless_weight = family_bonus(chord)
    shapes = ([(st, sc + quartal_weight) for st, sc in quartal_shapes(chord)]
              + [(st, sc + rootless_weight) for st, sc in rootless_shapes(chord)])
    target = previous or [int(centre)]
    best, best_total = None, -1e9
    for steps, score in shapes:
        span = steps[-1] - steps[0]
        placed = None
        for low in range(COMP_LOW - 12, COMP_HIGH + 1):
            if (low - steps[0]) % 12 or low + span > COMP_HIGH + 4:
                continue
            option = [low + (step - steps[0]) for step in steps]
            if placed is None or movement(option, target) < movement(placed, target):
                placed = option
        if placed is None:
            continue
        centre_of = sum(placed) / len(placed)
        total = (score - LEADING * movement(placed, target)
                 - DRIFT * abs(centre_of - ANCHOR))
        # Quartal voicings are ambiguous enough that the same four notes can
        # be valid over two chords running - F Bb Eb Ab serves F-7 and Bb-7
        # alike. Voice leading will happily take that, and then the change is
        # inaudible. Something has to move.
        if previous and set(placed) == set(previous):
            total -= 100
        if total > best_total:
            best, best_total = placed, total
    if best is not None:
        return best

    # No workable stack: triads, diminished, anything whose scale the table does
    # not list. Fall back to a rootless voicing near where the hands are.
    root_pc = PITCH[chord["root"]]
    intervals = CHORD.get(chord["quality"], CHORD["7"])
    pcs = sorted({(root_pc + i) % 12 for i in intervals[1:]})
    return sorted(near(pc, int(centre), COMP_LOW, COMP_HIGH) for pc in pcs)


def step_to(tones: set[int], frm: int, direction: int, lo: int, hi: int) -> int | None:
    """The nearest chord tone above or below `frm`, or None at the edge."""
    for distance in range(1, 13):
        candidate = frm + direction * distance
        if lo <= candidate <= hi and candidate % 12 in tones:
            return candidate
    return None


def walking_bass(chords: list[dict], beats_per_bar: int) -> list[dict]:
    """Roots on the changes, chord tones between, chromatic into the next one.

    The line keeps a direction and turns around at the edge of its range rather
    than resetting, which is what stops it leaping an octave mid-bar. It is
    deliberately plain: the job is to hear the harmony move under a solo, not
    to imitate a bass player.
    """
    notes, previous, direction = [], BASS_LOW + 12, 1
    for i, chord in enumerate(chords):
        root_pc = PITCH[chord["root"]]
        intervals = CHORD.get(chord["quality"], CHORD["7"])
        tones = {(root_pc + s) % 12 for s in intervals}
        if chord.get("bass") in PITCH:                 # a slash chord: the bass note on the change
            root_pc = PITCH[chord["bass"]]
            tones.add(root_pc)

        count = max(1, int(round(chord["beats"])))
        root = near(root_pc, previous, BASS_LOW, BASS_HIGH)
        line = [root]
        # Stay within a tenth of the root so the line reads as one voice.
        lo, hi = max(BASS_LOW, root - 9), min(BASS_HIGH, root + 9)

        nxt = chords[i + 1] if i + 1 < len(chords) else None
        for step in range(1, count):
            if step == count - 1 and count > 1 and nxt:
                # Approach the next root chromatically, from whichever side the
                # line is already on.
                target = near(PITCH[nxt["root"]], line[-1], BASS_LOW, BASS_HIGH)
                offset = -1 if line[-1] <= target else 1
                line.append(max(BASS_LOW, min(BASS_HIGH, target + offset)))
                continue
            nextnote = step_to(tones, line[-1], direction, lo, hi)
            if nextnote is None:
                direction = -direction
                nextnote = step_to(tones, line[-1], direction, lo, hi)
            line.append(nextnote if nextnote is not None else line[-1])

        for step, key in enumerate(line):
            notes.append({"key": key, "start": chord["beat"] + step,
                          "length": 0.9, "velocity": 0.72})
        previous = line[-1]
    return notes


def drum_pattern(total_beats: float, beats_per_bar: int) -> list[dict]:
    """Swung ride, hi-hat pedal on the backbeats.

    The ride alternates bow and bell rather than repeating one sample, which is
    what a drummer does anyway and also stops the same file machine-gunning.
    """
    notes = []
    bar = 0.0
    while bar < total_beats:
        for beat in range(beats_per_bar):
            at = bar + beat
            if at >= total_beats:
                break
            # The "ding-da-ding" upbeat sits after beats 2 and 4 in four, and
            # after 2 and 3 in a jazz waltz.
            upbeat = (beat % 2 == 1) if beats_per_bar == 4 else (beat > 0)
            key = RIDE_BELL if beat == 0 else RIDE
            notes.append({"key": key, "start": at, "length": 0.5,
                          "velocity": 0.85 if beat == 0 else 0.7})
            if upbeat and at + SWING < total_beats:
                notes.append({"key": RIDE, "start": at + SWING, "length": 0.4,
                              "velocity": 0.6})
            if (beats_per_bar == 4 and beat in (1, 3)) or \
               (beats_per_bar == 3 and beat in (1, 2)):
                notes.append({"key": HAT_PEDAL, "start": at, "length": 0.25,
                              "velocity": 0.65})
        bar += beats_per_bar
    return notes


# Comping, built around what separates modern playing from swing-era vocabulary.
#
# The first attempt here used Charleston-family cells on a rotating cycle: about
# 2.4 hits a bar, mostly on the grid, nearly always sounding beat 1. Hard-bop
# and contemporary players do close to the opposite - far more space, the
# downbeat often left to the bass, and figures that cut across the barline
# rather than sitting inside it.
#
# Four devices do most of that work:
#
#   Space          roughly one placement per change, not per bar. A soloist
#                  needs the room, and a backing track needs it more than a
#                  live player does because it cannot listen.
#   Displacement   the chord lands anywhere in its own span - pushed early onto
#                  the previous and-of-4, on the beat, or dragged onto the "and"
#                  after it. Same harmony, different weight every time.
#   Duration       stabs against chords left to ring, rather than one length.
#
# An earlier version added cross-rhythm hits a dotted quarter apart. It made a
# good pattern on paper and sounded mechanical, because repeating the identical
# voicing two or three times running is something no player does - the interest
# has to come from where the chord lands, not from hitting it again.
#
# A chord with a bar or more to itself does get answered, but an octave down
# rather than struck again. Dropping the same shape into the lower register is
# a real pianistic move and reads as a reply instead of a repeat, which is what
# made the cross-rhythm version sound like a machine.
#
# Deterministic: choices key off the chord index, so a tune is the same every
# time it is built.

# Where a chord may land, relative to its own start, with how often each is
# taken. Beat 1 is the least interesting option, so it is not the most common.
# Where a chord lands is decided by what it is doing, not by counting chords.
#
# An earlier version rotated through a list of offsets indexed by chord number.
# It was arbitrary with respect to the music, and it showed: on All The Things
# 39% of attacks fell within three quarters of a beat of the NEXT change - the
# chord struck just as the harmony moved - and half of them arrived more than
# two and a half beats after their own change, long after the bass had stated
# it. Some landed and some did not, and nothing decided which.
#
# Three things actually place a comp hit:
#
#   Resolution   a dominant going down a fifth is pushed into its target. This
#                is the most dependable gesture in the idiom.
#   Phrase       the chord opening a four-bar group or a section is stated at
#                or near its downbeat, because that is what marks the form.
#   Otherwise    a light displacement onto a swung upbeat, and out of the way.
#
# Whatever is chosen has to be heard as this chord, so it lands in the first
# half of the chord's own span and never inside a beat of the next change.

# How close two attacks may fall before the second is simply not played.
MIN_GAP = 1.0

# Where the answering chord may fall after the first attack, and how low the
# left hand may go before it turns to mud against the walking bass.
#
# Kept early and inside the bar. An answer sitting on the last eighth reads as
# an anticipation, and an anticipation of nothing is the one thing here that
# never lands: it promises a change that does not come. Late is the wrong
# direction - a player brings the second hit forward, not back.
ANSWER_AFTER = [1 + SWING, 2.0, 2 + SWING, 1.0]
ANSWER_FLOOR = 43

# How often a chord that could be answered actually is. Answering everything
# turns a gesture into a pattern - it reached 86% of the chords in All The
# Things, which is a habit rather than a choice. Every second opportunity, and
# only when the chord holds a full bar: there is nothing to answer in two beats.
ANSWER_EVERY = 3

PUSH = -(1 - SWING)          # the swung and-of-4 before a change
DRAG = SWING                 # the and of 1
LATE = 1 + SWING             # the and of 2


def on_swing_grid(beat: float) -> bool:
    """On a beat or its swung upbeat."""
    within = beat % 1
    return min(within, abs(within - SWING), 1 - within) < 0.01


def root_step(a: dict, b: dict) -> int | None:
    """Semitones from one chord's root up to the next."""
    if not a["root"] or not b["root"]:
        return None
    return (PITCH[b["root"]] - PITCH[a["root"]]) % 12


# When function has not already decided, any of these is idiomatic, so the
# choice rotates. Always taking the first that fits put 78% of All The Things
# on the and-of-1: one figure, every bar, which is the thing that stops being
# music and starts being a loop.
SPREAD = [SWING, 1 + SWING, 0.0, SWING, 1.0, 0.0, 1 + SWING, SWING]


def placement(chord: dict, nxt: dict | None, room: float,
              phrase_start: bool, index: int) -> float | None:
    """Where this chord's one attack goes, or None to lay out."""
    # It has to be recognisable as this chord: in its own first half, and clear
    # of the next change by a beat.
    latest = min(room / 2, room - 1.0)
    if latest < 0:
        return 0.0 if room > 0.25 else None

    if nxt is not None and "V7" in chord["function"] and root_step(chord, nxt) == 5:
        # Resolving dominant: push it, or state it squarely if there is no room
        # before the tune starts.
        return PUSH
    if phrase_start:
        # A phrase opens on its downbeat. This had the test the wrong way round
        # and was dragging every phrase start onto the upbeat instead.
        return 0.0
    for n in range(len(SPREAD)):
        offset = SPREAD[(index + n) % len(SPREAD)]
        if offset <= latest:
            return offset
    return 0.0


def comping(chords: list[dict], beats_per_bar: int) -> list[dict]:
    """One placement per change, plus cross-rhythm hits where there is room."""
    notes, centre, last_hit, previous, chances = [], float(ANCHOR), -99.0, None, 0
    for index, chord in enumerate(chords):
        if chord["root"] is None:
            continue
        keys = voicing(chord, previous, centre)
        if not keys:
            continue
        previous, centre = keys, sum(keys) / len(keys)
        span = chord["beats"]
        start = chord["beat"]

        nxt = chords[index + 1] if index + 1 < len(chords) else None
        room = (nxt["beat"] - start) if nxt else span
        bar = int(start // beats_per_bar)
        phrase_start = bar % 4 == 0 and abs(start - bar * beats_per_bar) < 0.01
        offset = placement(chord, nxt, room, phrase_start, index)
        if offset is None:
            continue
        if start + offset < 0:
            offset = 0.0
        # Lay out rather than crowd the change before it.
        if start + offset - last_hit < MIN_GAP:
            continue
        # One attack per change, then an answer an octave below if the chord
        # holds long enough to want one.
        hits = [(offset, 0)]
        # Not in the first bar: the form should be stated plainly before any
        # device is laid over it.
        eligible = span >= beats_per_bar and start >= beats_per_bar
        if eligible:
            chances += 1
        for after in (ANSWER_AFTER if eligible and chances % ANSWER_EVERY == 0 else []):
            second = offset + after
            if second >= room - 1.0 or min(keys) - 12 < ANSWER_FLOOR:
                continue
            # The gaps above are measured from a downbeat. Added to a first hit
            # on an upbeat, a swung gap lands a third into the beat - the middle
            # note of a triplet, which no swing feel has - so try the next one.
            if not on_swing_grid(start + second):
                continue
            # Refuse the last eighth of a bar unless a change lands on the bar
            # line it is leaning into. Otherwise it anticipates nothing.
            into_bar = (start + second) % beats_per_bar
            leaning = into_bar > beats_per_bar - 0.8
            arrives = nxt is not None and abs((start + room) - (start + second + (1 - SWING))) < 0.2
            if leaning and not arrives:
                continue
            hits.append((second, -12))
            break

        for i, (hit, shift) in enumerate(hits):
            following = hits[i + 1][0] if i + 1 < len(hits) else span
            room = following - hit
            # A chord that is the last thing in its span rings on; the rest are
            # short enough to leave air behind them.
            length = min(2.6, room - 0.1) if i == len(hits) - 1 else min(0.9, room - 0.1)
            if length < 0.2:
                continue
            last_hit = start + hit
            # Mostly soft, with the occasional accent - a narrow dynamic range
            # is the other thing that makes generated comping sound generated.
            velocity = 0.46 if hit % 1 == 0 else 0.56
            if index % 5 == 0 and i == 0:
                velocity = 0.74
            if shift:
                velocity *= 0.85          # the answer sits under the statement
            for key in keys:
                notes.append({
                    "key": key + shift + TUNED_OCTAVE, "start": round(start + hit, 4),
                    "length": round(length, 4), "velocity": round(velocity, 3),
                })
    return notes


def device(device_id: int, patch: dict, name: str) -> dict:
    return {
        "id": device_id, "kind": patch["kind"],
        "params": patch["params"], "samples": patch["samples"],
        "patch_name": patch.get("name"), "patch_dirty": False,
        "collapsed": False, "plugin_state": None, "custom_name": name,
    }


def build(song: dict, tempo: float) -> dict:
    chords = [c for c in song["chords"] if c["root"]]
    last = song["chords"][-1]
    total_beats = last["beat"] + last["beats"]
    # The chart prints its time signature; inferring it from beats per bar
    # guesses wrong on a tune whose last bar is short.
    meter = song.get("meter")
    beats_per_bar = int(meter.split("/")[0]) if meter else (
        3 if song["bars"] and round(total_beats / song["bars"]) == 3 else 4)

    rack_devices, connections, tracks = [], [], []
    parts = [
        ("Piano", "multi_sampler/Electric Piano.orpt",
         comping(chords, beats_per_bar)),
        ("Bass", "multi_sampler/Upright Bass.orpt",
         walking_bass(chords, beats_per_bar)),
        ("Drums", "drum_sampler/Brushes Kit.orpt",
         drum_pattern(total_beats, beats_per_bar)),
    ]
    for index, (name, patch_file, notes) in enumerate(parts):
        device_id = index + 1
        rack_devices.append(device(device_id, load_patch(patch_file), name))
        # Mirrors Rack::add_device, which routes each device to the next free
        # mixer channel pair.
        for port in (0, 1):
            connections.append({
                "from": {"device": device_id, "port": port},
                "to": {"device": HARDWARE_ID, "port": index * 2 + port},
            })
        tracks.append({
            "device": device_id, "snap": 0.25, "via_cv": False,
            "clips": [{"start": 0.0, "length": total_beats, "notes": notes}],
        })

    return {
        "version": 1,
        "rack": {"devices": rack_devices, "connections": connections,
                 "next_id": len(parts) + 1},
        "song": {"tracks": tracks},
        "tempo_bpm": float(tempo),
        "time_sig_num": beats_per_bar, "time_sig_denom": 4,
        # Loop the whole form: one chorus of notes repeats for as long as Rod
        # keeps playing, and the region is draggable for drilling eight bars.
        "loop_enabled": True,
        "loop_start_beats": 0.0, "loop_end_beats": total_beats,
        "click_enabled": False,
        "mixer_levels": [0.8, 0.85, 0.7] + [0.8] * 5,
        "mixer_pans": [0.0] * MIXER_CHANNELS,
        "mixer_mutes": [False] * MIXER_CHANNELS,
        "mixer_solos": [False] * MIXER_CHANNELS,
        "mixer_master": 0.8,
    }


def find(songs: list[dict], wanted: str) -> dict | None:
    key = re.sub(r"[^a-z0-9]", "", wanted.lower())
    exact = [s for s in songs if re.sub(r"[^a-z0-9]", "", s["title"].lower()) == key]
    if exact:
        return exact[0]
    near_enough = [s for s in songs
                   if key in re.sub(r"[^a-z0-9]", "", s["title"].lower())]
    if len(near_enough) == 1:
        return near_enough[0]
    if near_enough:
        print("Several tunes match:")
        for s in near_enough[:12]:
            print(f"   {s['title']}")
    return None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("title")
    ap.add_argument("--tempo", type=float, help="override the chart's tempo")
    ap.add_argument("--key", help="play it in another key, e.g. F or Eb")
    ap.add_argument("--collection", default="starter",
                    help="the Library collection to find the tune in (data/collections/NAME.json)")
    ap.add_argument("--out", type=Path, help="where to write the .orsn")
    ap.add_argument("--file", type=Path,
                    help="build from this song JSON (an imported chart) instead of a collection")
    args = ap.parse_args()

    if args.file:
        song = json.loads(args.file.read_text())
    else:
        songs = json.loads((ROOT / "data" / "collections" / f"{args.collection}.json").read_text())
        song = find(songs, args.title)
    if song is None:
        print(f"no single match for {args.title!r}")
        return 1

    written_in = song["key"]
    if args.key:
        # Transpose the harmony, not the audio: the parts are generated from
        # the chords afterwards, so they come out in the new key by themselves
        # and the drums are untouched.
        functions = json.loads((ROOT / "data" / "functions.json").read_text())
        try:
            song = transpose(song, args.key, functions)
        except ValueError as err:
            print(err)
            return 1

    tempo = args.tempo or (song["tempo"] if 40 <= song["tempo"] <= 320 else 120)
    project = build(song, tempo)

    # Underscores, not spaces. The GTK/portal file chooser on this machine has
    # handed Pengo the wrong path before, and a filename with spaces is one
    # fewer thing to have to rule out when it does.
    safe = re.sub(r"[^A-Za-z0-9]+", "_", song["title"]).strip("_")
    if args.collection != "starter":
        safe += "_" + re.sub(r"[^A-Za-z0-9]+", "", args.collection)
    if args.key and song["key"] != written_in:
        safe += "_in_" + re.sub(r"[^A-Za-z0-9]+", "", song["key"])
    out = args.out or (OUT_DIR / f"{safe}.orsn")
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(project, indent=1))

    bars = song["bars"]
    beats = project["loop_end_beats"]
    counts = {t["custom_name"]: len(s["clips"][0]["notes"])
              for t, s in zip(project["rack"]["devices"], project["song"]["tracks"])}
    print(f"{song['title']}  -  {song['composer']}")
    moved = f" (written in {written_in})" if song["key"] != written_in else ""
    kind = f"{args.collection} collection"
    print(f"  key {song['key']}{moved}, {kind}, {bars} bars, {project['time_sig_num']}/4, "
          f"{tempo:g} bpm, confidence {song.get('confidence', 'unchecked')}")
    print(f"  {len(song['chords'])} chords over {beats:g} beats, looping the whole form")
    print(f"  notes: " + ", ".join(f"{k} {v}" for k, v in counts.items()))
    print(f"  wrote {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
