#!/usr/bin/env python3
"""Write data/collections/starter.json: the Shared version's starter tunes.

Each is a common jazz form written from scratch: blues, rhythm changes, a
ballad form, ii-V-I drills, a turnaround, a modal vamp and a bossa form. Each
chord gets its function and chord-scale from standard theory.

    python3 tools/make_starter_tunes.py
"""
from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "data" / "collections" / "starter.json"

PC = {"C": 0, "C#": 1, "Db": 1, "D": 2, "D#": 3, "Eb": 3, "E": 4, "F": 5, "F#": 6, "Gb": 6,
      "G": 7, "G#": 8, "Ab": 8, "A": 9, "A#": 10, "Bb": 10, "B": 11, "Cb": 11}
MAJOR_NUMERALS = {0: "I", 1: "bII", 2: "II", 3: "bIII", 4: "III", 5: "IV", 6: "#IV", 7: "V",
                  8: "bVI", 9: "VI", 10: "bVII", 11: "VII"}
MINOR_QUALITIES = ("-", "dim", "-7b5")

# Each tune: title, key, meter, tempo, sections [(label, bar)], bars written "|"-separated,
# with two chords in a bar split by a space. "%" repeats the bar before.
TUNES = [
    ("Blues in F", "F", 120, [("A", 1)],
     "F7 | Bb7 | F7 | F7 | Bb7 | Bb7 | F7 | F7 | C7 | Bb7 | F7 | C7"),
    ("Blues in Bb", "Bb", 120, [("A", 1)],
     "Bb7 | Eb7 | Bb7 | Bb7 | Eb7 | Eb7 | Bb7 | Bb7 | F7 | Eb7 | Bb7 | F7"),
    ("Jazz Blues", "F", 140, [("A", 1)],
     "F7 | Bb7 | F7 | C-7 F7 | Bb7 | Bdim7 | F7 | A-7b5 D7b9 | G-7 | C7 | F7 D7b9 | G-7 C7"),
    ("Minor Blues", "c", 130, [("A", 1)],
     "C-7 | C-7 | C-7 | C-7 | F-7 | F-7 | C-7 | C-7 | Ab7 | G7#9 | C-7 | D-7b5 G7b9"),
    ("Rhythm Changes", "Bb", 180, [("A", 1), ("A", 9), ("B", 17), ("A", 25)],
     "Bbmaj7 G-7 | C-7 F7 | D-7 G-7 | C-7 F7 | F-7 Bb7 | Ebmaj7 Edim7 | D-7 G7 | C-7 F7 | "
     "Bbmaj7 G-7 | C-7 F7 | D-7 G-7 | C-7 F7 | F-7 Bb7 | Ebmaj7 Edim7 | C-7 F7 | Bb6 | "
     "D7 | D7 | G7 | G7 | C7 | C7 | F7 | F7 | "
     "Bbmaj7 G-7 | C-7 F7 | D-7 G-7 | C-7 F7 | F-7 Bb7 | Ebmaj7 Edim7 | C-7 F7 | Bb6"),
    ("AABA Ballad", "Eb", 70, [("A", 1), ("A", 9), ("B", 17), ("A", 25)],
     "Ebmaj7 | C-7 | F-7 | Bb7 | G-7 | C7 | F-7 | Bb7 | "
     "Ebmaj7 | C-7 | F-7 | Bb7 | G-7 C7 | F-7 Bb7 | Ebmaj7 | Bb-7 Eb7 | "
     "Abmaj7 | Ab-6 | G-7 | C7 | F7 | F-7 | Bb7sus4 | Bb7 | "
     "Ebmaj7 | C-7 | F-7 | Bb7 | G-7 C7 | F-7 Bb7 | Ebmaj7 | Ebmaj7"),
    ("Major ii-V-I", "C", 120, [("C", 1), ("Bb", 3), ("Ab", 5), ("F#", 7), ("E", 9), ("D", 11),
                                ("Db", 13), ("B", 15), ("A", 17), ("G", 19), ("F", 21), ("Eb", 23)],
     "D-7 G7 | Cmaj7 | C-7 F7 | Bbmaj7 | Bb-7 Eb7 | Abmaj7 | G#-7 C#7 | F#maj7 | "
     "F#-7 B7 | Emaj7 | E-7 A7 | Dmaj7 | Eb-7 Ab7 | Dbmaj7 | C#-7 F#7 | Bmaj7 | "
     "B-7 E7 | Amaj7 | A-7 D7 | Gmaj7 | G-7 C7 | Fmaj7 | F-7 Bb7 | Ebmaj7"),
    ("Minor ii-V-I", "c", 120, [("c", 1), ("bb", 3), ("ab", 5), ("f#", 7), ("e", 9), ("d", 11),
                                ("c#", 13), ("b", 15), ("a", 17), ("g", 19), ("f", 21), ("eb", 23)],
     "D-7b5 G7b9 | C-6 | C-7b5 F7b9 | Bb-6 | Bb-7b5 Eb7b9 | Ab-6 | G#-7b5 C#7b9 | F#-6 | "
     "F#-7b5 B7b9 | E-6 | E-7b5 A7b9 | D-6 | Eb-7b5 Ab7b9 | C#-6 | C#-7b5 F#7b9 | B-6 | "
     "B-7b5 E7b9 | A-6 | A-7b5 D7b9 | G-6 | G-7b5 C7b9 | F-6 | F-7b5 Bb7b9 | Eb-6"),
    ("Turnaround", "C", 130, [("A", 1)],
     "Cmaj7 A7b9 | D-7 G7 | E-7 A7 | D-7 G7 | Cmaj7 Eb7 | D-7 Db7 | Cmaj7 A7 | D-7 G7"),
    ("Modal Vamp", "d", 150, [("A", 1)],
     "D-7 | % | % | % | % | % | % | % | % | % | % | % | % | % | % | %"),
    ("Bossa Form", "F", 140, [("A", 1), ("B", 9)],
     "Fmaj7 | Fmaj7 | G-7 | C7 | A-7 | D7b9 | G-7 | C7 | "
     "Fmaj7 | F7 | Bbmaj7 | Bb-6 | A-7 | D7b9 | G-7 C7 | Fmaj7"),
]

_SYMBOL = re.compile(r"^([A-G][b#]?)(.*)$")


def split(symbol: str) -> tuple[str, str]:
    m = _SYMBOL.match(symbol)
    return m.group(1), m.group(2)


def numeral(root_pc: int, key: str, quality: str) -> str:
    tonic = PC[key[0].upper() + key[1:]]
    n = MAJOR_NUMERALS[(root_pc - tonic) % 12]
    return n.lower() if quality.startswith(MINOR_QUALITIES) else n


def function(chord: dict, nxt: dict | None, key: str, prev: dict | None = None,
             after: dict | None = None) -> str:
    """Roman-numeral function, with secondary dominants named by where they resolve."""
    q, r = chord["quality"], PC[chord["root"]]
    tonic = PC[key[0].upper() + key[1:]]
    if q.startswith("7") and (r - tonic) % 12 == 0:
        # A tonic dominant, as in a blues - unless its own ii comes first, which makes it V of IV.
        if prev and prev["quality"] in ("-7", "-7b5") and (PC[prev["root"]] - r) % 12 == 7:
            return f"V{q}/IV"
        return f"I{q}"
    # A ii (or half-diminished ii) before a dominant that resolves elsewhere: ii of that key.
    if q in ("-7", "-7b5") and nxt and nxt["quality"].startswith("7") and (PC[nxt["root"]] - r) % 12 == 5:
        target = (PC[nxt["root"]] + 5) % 12
        if target != tonic:
            t_numeral = MAJOR_NUMERALS[(target - tonic) % 12]
            minor_target = q == "-7b5" or (after is not None and after["quality"].startswith("-")
                                            and PC[after["root"]] == target)
            t_numeral = t_numeral.lower() if minor_target else t_numeral
            return f"ii{'ø7' if q == '-7b5' else '7'}/{t_numeral}"
    tail = {"-7": "7", "-6": "6", "-7b5": "ø7", "dim7": "o7", "maj7": "maj7", "6": "6",
            "7sus4": "7sus4"}.get(q, q)
    base = numeral(r, key, q)
    if q.startswith("7") and nxt and (r - PC[nxt["root"]]) % 12 == 7:
        target = numeral(PC[nxt["root"]], key, nxt["quality"])
        if target.upper() != "I":
            return f"V{q}/{target}"
        return f"V{q}"
    return f"{base}{tail}"


def scale(chord: dict, nxt: dict | None, key: str) -> str:
    q, r = chord["quality"], PC[chord["root"]]
    degree = (r - PC[key[0].upper() + key[1:]]) % 12
    minor_key = key[0].islower()
    if q in ("maj7", "6"):
        return "Lydian" if degree == 5 and not minor_key else "Ionian"
    if q == "-6":
        return "Melodic Minor"
    if q == "-7":
        if minor_key and degree == 0:
            return "Dorian"
        if nxt and nxt["quality"].startswith("7") and (PC[nxt["root"]] - r) % 12 == 5:
            return "Dorian"
        return {4: "Phrygian", 9: "Aeolian"}.get(degree, "Dorian")
    if q == "-7b5":
        return "Locrian #2" if nxt and nxt["quality"] in ("7b9", "7#9", "7alt") else "Locrian"
    if q == "dim7":
        return "Diminished"
    if q == "7b9":
        return "Phrygian Dominant" if nxt and nxt["quality"].startswith("-") else "Half-Whole Diminished"
    if q in ("7#9", "7alt"):
        return "Altered"
    if q == "7sus4":
        return "Mixolydian sus"
    if q == "7":
        if degree in (0, 5, 7) or (nxt and (r - PC[nxt["root"]]) % 12 == 7):
            return "Mixolydian"                   # tonic and IV dominants, and any V7 that resolves
        return "Lydian b7"                        # bVII7, bVI7, II7 and other dominants that don't
    return "Mixolydian"


def tune(title: str, key: str, tempo: int, sections: list, written: str) -> dict:
    bars = [b.strip() for b in written.split("|")]
    flat: list[tuple[int, str, int]] = []           # (bar index, symbol, beats)
    previous = ""
    for i, bar in enumerate(bars):
        bar = previous if bar == "%" else bar
        previous = bar
        symbols = bar.split()
        for s in symbols:
            flat.append((i, s, 4 // len(symbols)))
    # Drills move key every two bars: the section labels name the key.
    key_of_bar = {}
    keyed = title.endswith("ii-V-I")              # the drills: each section is a key
    for idx, (label, bar) in enumerate(sections):
        end = sections[idx + 1][1] if idx + 1 < len(sections) else len(bars) + 1
        for b in range(bar, end):
            key_of_bar[b - 1] = label if keyed else key
    chords, beat = [], 0
    for i, (bar, symbol, beats) in enumerate(flat):
        root, quality = split(symbol)
        chords.append({"beat": beat, "beats": beats, "symbol": symbol, "root": root, "quality": quality,
                       "bass": None, "key": key_of_bar.get(bar, key), "inversion": None, "ending": None})
        beat += beats
    for i, c in enumerate(chords):
        nxt = chords[i + 1] if i + 1 < len(chords) else chords[0]
        prev = chords[i - 1] if i else None
        after = chords[i + 2] if i + 2 < len(chords) else None
        c["function"] = function(c, nxt, c["key"], prev, after)
        c["scale"] = scale(c, nxt, c["key"])
    modulations = []
    for a, b in zip(chords, chords[1:]):
        if a["key"] != b["key"]:
            modulations.append({"beat": b["beat"], "key": b["key"], "from": a["key"]})
    marks = [] if keyed else [{"label": label, "beat": (bar - 1) * 4} for label, bar in sections]
    uid = hashlib.md5(title.encode()).hexdigest()[:20]
    return {"uid": uid, "title": title, "composer": "Jazz Lab starter tune", "meter": "4/4",
            "sections": marks, "modulations": modulations, "source": "Jazz Lab starter tunes",
            "key": key, "tempo": tempo, "bars": len(bars), "chords": chords, "confidence": 1.0}


def main() -> int:
    songs = [tune(*t) for t in TUNES]
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(songs, indent=1) + "\n")
    print(f"{len(songs)} starter tunes -> {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
