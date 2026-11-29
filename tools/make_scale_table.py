#!/usr/bin/env python3
"""Write data/scales.json: the chord-scales Jazz Lab draws, from standard theory.

Each scale is its semitones above the root; the degree labels and the step
pattern are worked out from those, so the table can't contradict itself.

    python3 tools/make_scale_table.py
"""
from __future__ import annotations

import json
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "data" / "scales.json"

# name: (semitones, aliases)
SCALES = {
    # Modes of the major scale
    "Ionian":           ([0, 2, 4, 5, 7, 9, 11], ["Major"]),
    "Dorian":           ([0, 2, 3, 5, 7, 9, 10], []),
    "Phrygian":         ([0, 1, 3, 5, 7, 8, 10], []),
    "Lydian":           ([0, 2, 4, 6, 7, 9, 11], []),
    "Mixolydian":       ([0, 2, 4, 5, 7, 9, 10], []),
    "Aeolian":          ([0, 2, 3, 5, 7, 8, 10], ["Natural Minor"]),
    "Locrian":          ([0, 1, 3, 5, 6, 8, 10], []),
    # Modes of melodic minor
    "Melodic Minor":    ([0, 2, 3, 5, 7, 9, 11], ["Jazz Minor"]),
    "Dorian b2":        ([0, 1, 3, 5, 7, 9, 10], ["Phrygian #6"]),
    "Lydian #5":        ([0, 2, 4, 6, 8, 9, 11], ["Lydian Augmented"]),
    "Lydian b7":        ([0, 2, 4, 6, 7, 9, 10], ["Lydian Dominant", "Overtone"]),
    "Mixolydian b13":   ([0, 2, 4, 5, 7, 8, 10], ["Aeolian Dominant"]),
    "Locrian #2":       ([0, 2, 3, 5, 6, 8, 10], ["Half Diminished", "Locrian n9", "Aeolian b5"]),
    "Altered":          ([0, 1, 3, 4, 6, 8, 10], ["Super Locrian", "Altered Dominant"]),
    # Modes of harmonic minor
    "Harmonic Minor":   ([0, 2, 3, 5, 7, 8, 11], []),
    "Locrian #6":       ([0, 1, 3, 5, 6, 9, 10], ["Locrian n13"]),
    "Ionian #5":        ([0, 2, 4, 5, 8, 9, 11], ["Ionian Augmented"]),
    "Dorian #4":        ([0, 2, 3, 6, 7, 9, 10], ["Ukrainian Dorian"]),
    "Phrygian Dominant": ([0, 1, 4, 5, 7, 8, 10], ["Mixolydian b9 b13"]),
    "Lydian #2":        ([0, 3, 4, 6, 7, 9, 11], []),
    "Altered bb7":      ([0, 1, 3, 4, 6, 8, 9], ["Locrian bb7", "Ultralocrian"]),
    # Symmetric
    "Diminished":       ([0, 2, 3, 5, 6, 8, 9, 11], ["Whole-Half Diminished"]),
    "Half-Whole Diminished": ([0, 1, 3, 4, 6, 7, 9, 10], ["Dominant Diminished", "Octatonic"]),
    "Whole Tone":       ([0, 2, 4, 6, 8, 10], []),
    "Augmented":        ([0, 3, 4, 7, 8, 11], ["Hexatonic Augmented"]),
    # Pentatonic, blues and bebop
    "Major Pentatonic": ([0, 2, 4, 7, 9], []),
    "Minor Pentatonic": ([0, 3, 5, 7, 10], []),
    "Blues":            ([0, 3, 5, 6, 7, 10], ["Minor Blues"]),
    "Major Blues":      ([0, 2, 3, 4, 7, 9], []),
    "Bebop Dominant":   ([0, 2, 4, 5, 7, 9, 10, 11], ["Mixolydian Bebop"]),
    # Sus chords
    "Mixolydian sus":   ([0, 2, 5, 7, 9, 10], ["Mixolydian Omit 3"]),
    "Phrygian sus":     ([0, 1, 5, 7, 8, 10], ["Phrygian Omit 3"]),
}

MAJOR = [0, 2, 4, 5, 7, 9, 11]
ACCIDENTAL = {-2: "bb", -1: "b", 0: "", 1: "#", 2: "##"}
# For scales that aren't seven notes, each semitone gets its usual jazz name.
PLAIN = {0: "1", 1: "b2", 2: "2", 3: "b3", 4: "3", 5: "4", 6: "#4", 7: "5", 8: "b6",
         9: "6", 10: "b7", 11: "7"}


# Where position-by-position spelling reads wrong to a jazz player.
SPELLED = {
    "Altered": ["1", "b2", "#2", "3", "b5", "b6", "b7"],
    "Half-Whole Diminished": ["1", "b2", "#2", "3", "#4", "5", "6", "b7"],
}


def degrees(semitones: list[int], name: str = "") -> list[str]:
    if name in SPELLED:
        return SPELLED[name]
    if len(semitones) == 7:
        return [ACCIDENTAL[s - MAJOR[i]] + str(i + 1) for i, s in enumerate(semitones)]
    return [PLAIN[s] for s in semitones]


def steps(semitones: list[int]) -> list[str]:
    name = {1: "H", 2: "W", 3: "W+H", 4: "2W"}
    gaps = [b - a for a, b in zip(semitones, semitones[1:] + [12])]
    return [name.get(g, str(g)) for g in gaps]


def main() -> int:
    table = {}
    for name, (semitones, aliases) in sorted(SCALES.items()):
        table[name] = {"degrees": degrees(semitones, name), "semitones": semitones,
                       "intervals": steps(semitones), "notes": len(semitones),
                       "aliases": [name, *aliases]}
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(table, indent=1) + "\n")
    print(f"{len(table)} scales -> {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
