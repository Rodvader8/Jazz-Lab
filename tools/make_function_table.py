#!/usr/bin/env python3
"""Write data/functions.json: every roman-numeral function's root in all twelve keys.

Transposing reads a chord's function, finds its root in the new key here, and
spells it by the local key. Roots come from standard theory: a numeral is a
scale degree (with any flat or sharp), and a secondary function (V7/ii) is that
degree counted from its target. The quality is left to the chord symbol.

    python3 tools/make_function_table.py
"""
from __future__ import annotations

import json
import re
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "data" / "functions.json"
KEYS = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"]
DEGREE = {"I": 0, "II": 2, "III": 4, "IV": 5, "V": 7, "VI": 9, "VII": 11}
NUMERALS = ["I", "II", "III", "IV", "V", "VI", "VII"]
_ONE = re.compile(r"^([b#]?)(VII|VI|IV|V|III|II|I)([øo]?)$", re.IGNORECASE)


def degree(numeral: str) -> int:
    m = _ONE.match(numeral)
    if not m:
        raise ValueError(numeral)
    shift = {"b": -1, "#": 1, "": 0}[m.group(1)]
    return (DEGREE[m.group(2).upper()] + shift) % 12


def root_offset(skeleton: str) -> int:
    """Semitones from the key's tonic to this function's root: V/ii is V of the ii.
    subV is the tritone substitute (a semitone above its target), subii its related ii."""
    parts = skeleton.split("/")
    total = 0
    for part in parts:
        if part == "subV":
            total += 1
        elif part == "subii":
            total += 8
        else:
            total += degree(part)
    return total % 12


def numerals() -> list[str]:
    out = []
    for n in NUMERALS:
        for acc in ("", "b", "#"):
            for case in (n, n.lower()):
                for mark in ("", "ø", "o"):
                    if mark and case == n:
                        continue          # half-diminished and diminished are minor-case
                    out.append(f"{acc}{case}{mark}")
    return out


def main() -> int:
    table = {}
    singles = numerals()
    # Secondary functions point at a diatonic degree, major or minor.
    targets = [t for t in singles if not t.endswith(("ø", "o")) and not t.startswith(("b", "#"))]
    skeletons = singles + [f"{a}/{t}" for a in singles for t in targets if t.upper() != "I"]
    skeletons += ["subV", "subii"] + [f"{a}/{t}" for a in ("subV", "subii") for t in targets if t.upper() != "I"]
    for sk in skeletons:
        off = root_offset(sk)
        table[f"{sk}|"] = {
            "raw": sk, "skeleton": sk, "category": "secondary" if "/" in sk else "diatonic or borrowed",
            "chords": {key: KEYS[(i + off) % 12] for i, key in enumerate(KEYS)},
        }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(table, ensure_ascii=False, separators=(",", ":")) + "\n")
    print(f"{len(table)} functions -> {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
