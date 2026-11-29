"""Put a chart in another key.

A chord in this data is really a harmonic function seen in a key, and the
function table (data/functions.json) lists what every function becomes in all
twelve keys. So transposing is not arithmetic on pitch classes: shift the key,
look the function up again, and the table hands back the chord - correctly
spelled, with F#-7 in A rather than Gb-7.

It also handles a tune that modulates, because each chord carries the key area
it sits in, and every one of those shifts by the same interval.
"""
from __future__ import annotations

from .notation import PITCH_CLASS, split_symbol, skeleton

# The twelve names the function table is indexed by.
KEYS = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"]

# Where the function table cannot answer, spell by the key signature instead:
# sharp keys get sharps, flat keys get flats. Crude, but it only has to cover
# the few functions the table does not list.
SHARP_KEYS = {"G", "D", "A", "E", "B", "F#", "C#"}
SHARP_NAMES = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"]
FLAT_NAMES = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"]


def interval(from_key: str, to_key: str) -> int:
    a = PITCH_CLASS.get(from_key.strip().capitalize())
    b = PITCH_CLASS.get(to_key.strip().capitalize())
    if a is None or b is None:
        raise ValueError(f"cannot read the key {from_key!r} or {to_key!r}")
    return (b - a) % 12


def shift_key(key: str, semitones: int) -> str:
    """Move a key, keeping minor keys lowercase the way Jazz Lab writes them."""
    pc = PITCH_CLASS.get(key.strip().capitalize())
    if pc is None:
        return key
    name = KEYS[(pc + semitones) % 12]
    return name.lower() if key[:1].islower() else name


def spell(pitch_class: int, key: str) -> str:
    names = SHARP_NAMES if key.strip().capitalize().rstrip("m") in SHARP_KEYS else FLAT_NAMES
    return names[pitch_class % 12]


def table_root(functions: dict, by_skeleton: dict, chord: dict, key: str) -> int | None:
    """The pitch class the function table gives this function in this key."""
    entry = (functions.get(f"{chord['function']}|{chord['inversion'] or ''}")
             or functions.get(f"{chord['function']}|")
             or by_skeleton.get(skeleton(chord["function"])))
    if entry is None:
        return None
    pc = PITCH_CLASS.get(key.strip().capitalize())
    if pc is None:
        return None
    symbol = entry["chords"].get(KEYS[pc % 12])
    root = split_symbol(symbol)[0] if symbol else None
    return PITCH_CLASS.get(root) if root else None


def transpose(song: dict, to_key: str, functions: dict) -> dict:
    """Return the song in `to_key`. The original is not touched."""
    by_skeleton: dict[str, dict] = {}
    for entry in functions.values():
        by_skeleton.setdefault(entry["skeleton"], entry)

    semitones = interval(song["key"], to_key)
    if semitones == 0:
        return song

    out = dict(song, key=shift_key(song["key"], semitones), chords=[])
    for chord in song["chords"]:
        here = shift_key(chord.get("key") or song["key"], semitones)
        # Pitch from the function table, spelling from the key area the chord sits in.
        # A twelve-key table leans flat, so taken literally it writes
        # Eb7b9 in B where D#7b9 reads better; its pitch is never wrong, only
        # its choice of name, and the local key is what decides that.
        pc = table_root(functions, by_skeleton, chord, here)
        if pc is None and chord["root"]:
            pc = PITCH_CLASS[chord["root"]] + semitones
        root = spell(pc, here) if pc is not None else None
        bass = chord.get("bass")
        if bass and bass in PITCH_CLASS:
            bass = spell(PITCH_CLASS[bass] + semitones, here)
        symbol = f"{root}{chord['quality']}" if root else chord["symbol"]
        if bass:
            symbol += f"/{bass}"
        out["chords"].append(dict(chord, key=here, root=root, bass=bass, symbol=symbol))
    out["transposed_from"] = song["key"]
    return out
