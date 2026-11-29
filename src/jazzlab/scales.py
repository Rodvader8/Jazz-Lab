"""Chord-scales as pitch classes, for drawing on a neck or a keyboard.

The scale table (data/scales.json) gives a degrees formula for every scale, so
the shapes here are its spelling rather than something re-derived. Charts
abbreviate scale names heavily - "Lydb7", "Mixb9b13", "Loc.n13" - so most of
this module is turning an abbreviation back into the scale-table entry it
refers to. Each entry lists its own aliases, so alternative names resolve too.
"""
from __future__ import annotations

import json
import re
from functools import lru_cache
from pathlib import Path

from .notation import PITCH_CLASS

DATA = Path(__file__).resolve().parents[2] / "data" / "scales.json"

# Semitones above the root. Shared with the project generator so the two cannot
# drift apart.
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

# Abbreviations charts use for the scale table's mode names.
STEMS = {
    "ion": "Ionian", "dor": "Dorian", "phr": "Phrygian", "lyd": "Lydian",
    "mix": "Mixolydian", "mixo": "Mixolydian", "aeo": "Aeolian", "loc": "Locrian",
    "mel": "Melodic Minor", "melmin": "Melodic Minor",
    "har": "Harmonic Minor", "harm": "Harmonic Minor",
    "dim": "Diminished", "hw": "Half-Whole Diminished", "half": "Locrian #2", "halfdim": "Locrian #2",
    "alt": "Altered", "altbb7": "Altered bb7",
    "wt": "Whole Tone", "wholetone": "Whole Tone",
    "blu": "Blues", "blues": "Blues", "maj": "Major Blues", "majblues": "Major Blues",
    "pent": "Major Pentatonic", "minpent": "Minor Pentatonic", "bebop": "Bebop Dominant",
}

# The stem runs up to the first alteration, which starts at a b/#/n or a digit.
# Matching letters greedily would swallow the "b" of "Lydb7".
_SPLIT = re.compile(r"^([A-Za-z]+?)((?:bb|[b#n])?\d.*)?$")
_ALT = re.compile(r"(bb\d+|[b#n]\d+|\d+)")

# Standard tuning, low to high, and Rod's seven-string with the low B. He plays
# these two only - never drop or altered - so a pitch below E2 on six strings is
# a transcription error rather than a tuning to support.
TUNINGS = {
    "6-string": [40, 45, 50, 55, 59, 64],
    "7-string": [35, 40, 45, 50, 55, 59, 64],
}


@lru_cache(maxsize=1)
def scale_table() -> dict:
    return json.loads(DATA.read_text())


@lru_cache(maxsize=1)
def by_alias() -> dict[str, str]:
    """Every name a scale goes by, flattened, pointing at its entry."""
    out: dict[str, str] = {}
    for name, entry in scale_table().items():
        for alias in [name, *entry.get("aliases", [])]:
            key = alias.replace(" ", "").replace(".", "").lower()
            out.setdefault(key, name)
            # "Hexatonic IV:Vm" is written "Hex.IV:Vm" on the charts.
            if key.startswith("hexatonic"):
                out.setdefault("hex" + key[len("hexatonic"):], name)
    return out


@lru_cache(maxsize=4096)
def resolve(raw: str) -> str | None:
    """Turn a chart's abbreviation into a scale-table name."""
    if not raw:
        return None
    scales = scale_table()
    flat = raw.replace(".", "").replace(" ", "")
    if flat in scales:
        return flat
    hit = by_alias().get(flat.lower())
    if hit:
        return hit
    for name in scales:
        if flat.lower() == name.replace(" ", "").lower():
            return name

    m = _SPLIT.match(flat)
    if not m:
        return None
    stem, rest = m.group(1), m.group(2) or ""
    full = STEMS.get(stem.lower())
    if full is None:
        # Longest first, so "Mixolydian b9" is not shadowed by "Mixolydian".
        for name in sorted(scales, key=len, reverse=True):
            plain = name.replace(" ", "").lower()
            if flat.lower().startswith(plain):
                full, rest = name, flat[len(plain):]
                break
    if full is None:
        return None
    # A bare number means the natural degree: "Loc13" is Locrian n13.
    parts = [t if t[0] in "b#n" else "n" + t for t in _ALT.findall(rest)]
    for candidate in (f"{full} {' '.join(parts)}".strip(), full):
        if candidate in scales:
            return candidate
        hit = by_alias().get(candidate.replace(" ", "").lower())
        if hit:
            return hit
    return None


def pitches(chord: dict) -> dict:
    """Pitch classes for a chord: its scale, its chord tones, and its root."""
    root = PITCH_CLASS.get(chord.get("root") or "")
    name = resolve(chord.get("scale") or "")
    entry = scale_table().get(name) if name else None
    tones = CHORD.get(chord.get("quality", ""), CHORD["7"])
    return {
        "root": root,
        "scale": name,
        "degrees": entry["degrees"] if entry else [],
        # Absolute pitch classes, so the caller does no modular arithmetic.
        "scale_pcs": sorted({(root + s) % 12 for s in entry["semitones"]}) if entry and root is not None else [],
        "chord_pcs": sorted({(root + t) % 12 for t in tones}) if root is not None else [],
    }


# What each interval above the root is called, as the chart labels it.
DEGREE = {0: "R", 1: "b9", 2: "9", 3: "b3", 4: "3", 5: "11", 6: "#11", 7: "5",
          8: "b13", 9: "13", 10: "b7", 11: "7"}


def mark(p: dict, pc: int) -> dict | None:
    """What a pitch class is within a chord's scale, or None if it is outside it.

    The one place that decides this, used by the fretboard and the keyboard
    alike, so the two views cannot disagree about which notes belong.
    """
    if pc not in p["scale_pcs"] and pc not in p["chord_pcs"]:
        return None
    degree = None
    if p["root"] is not None:
        degree = DEGREE.get((pc - p["root"]) % 12)
    return {
        "pc": pc, "degree": degree,
        "chord_tone": pc in p["chord_pcs"],
        "root": p["root"] is not None and pc == p["root"],
    }


def neck(chord: dict, tuning: str = "6-string", frets: int = 15) -> dict:
    """Where the scale falls on the neck, marked for what each note is.

    Chord tones are what land on a strong beat and what an ear hears as inside;
    the rest of the scale is the colour between them. Drawing both, but not the
    same, is the whole point of putting it on a neck.
    """
    p = pitches(chord)
    strings = TUNINGS.get(tuning, TUNINGS["6-string"])
    dots = []
    for index, open_note in enumerate(strings):
        for fret in range(frets + 1):
            m = mark(p, (open_note + fret) % 12)
            if m:
                dots.append({"string": index, "fret": fret, **m})
    return {**p, "tuning": tuning, "strings": len(strings), "frets": frets, "dots": dots}


# Three octaves, C3 to C6: wide enough to show a scale across the range a
# comping hand and a soloing hand both use, narrow enough to stay legible.
KEYBOARD_LOW, KEYBOARD_HIGH = 48, 84


def keyboard(chord: dict, low: int = KEYBOARD_LOW, high: int = KEYBOARD_HIGH) -> dict:
    """The same chord-scale on a piano keyboard, one entry per key marked."""
    p = pitches(chord)
    keys = []
    for midi in range(low, high + 1):
        m = mark(p, midi % 12)
        if m:
            keys.append({"midi": midi, **m})
    return {**p, "low": low, "high": high, "keys": keys}
