"""Chord-symbol helpers shared by the readers, the analyser and the views.

A chord is written as a root, a quality and an optional bass note ("F-7/Eb").
"""
from __future__ import annotations

import re


PITCH_CLASS = {
    "C": 0, "C#": 1, "Db": 1, "D": 2, "D#": 3, "Eb": 3, "E": 4, "Fb": 4,
    "F": 5, "E#": 5, "F#": 6, "Gb": 6, "G": 7, "G#": 8, "Ab": 8,
    "A": 9, "A#": 10, "Bb": 10, "B": 11, "Cb": 11,
}


def split_symbol(sym: str) -> tuple[str | None, str, str | None]:
    """"F-7/Eb" -> ("F", "-7", "Eb")"""
    body, _, bass = sym.partition("/")
    m = re.match(r"^([A-G][b#]?)(.*)$", body.strip())
    if not m:
        return None, body.strip(), bass.strip() or None
    return m.group(1), m.group(2).strip(), bass.strip() or None


_QUALITY = re.compile(
    r"(maj7|dim7|dim|sus\d*|b5|#5|b9|#9|#11|b13|\+|\d+)"
)


def skeleton(function: str) -> str:
    """Reduce a function to the degree that decides its root.

    "V+7", "V7" and "V" are all the fifth degree and all rooted on the same
    note. Stripping the quality leaves the degree, which gives the root in any
    key. The quality itself comes from the chord symbol, which states it
    directly.
    """
    parts = []
    for part in function.split("/"):
        part = _QUALITY.sub("", part.strip())
        parts.append(part)
    return "/".join(p for p in parts if p)
