"""Harmonic analysis from standard jazz theory: key areas, functions and chord-scales.

No learned data. Each chord is scored against all 24 keys for how well it fits
(diatonic chords and the common borrowed ones), cadences pull their chords
towards the key they resolve to, and a Viterbi pass picks the path of key areas
that fits best while charging for every change of key. Within a key area each
chord gets its roman-numeral function, with secondary dominants, their related
ii chords and tritone substitutes named by where they resolve, and a chord-scale.

    from jazzlab import rules
    analysed = rules.analyse(song)              # key taken from the song, or detected
"""
from __future__ import annotations

import copy

from .notation import PITCH_CLASS

NAMES = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"]
NUMERALS = {0: "I", 1: "bII", 2: "II", 3: "bIII", 4: "III", 5: "IV", 6: "#IV", 7: "V",
            8: "bVI", 9: "VI", 10: "bVII", 11: "VII"}
ALL_KEYS = NAMES + [n.lower() for n in NAMES]
CHANGE_PENALTY = 7.0
HOME_PULL = 0.8


def family(quality: str) -> str:
    q = quality
    if q in ("maj7", "maj7#11", "6", "", "+maj7", "maj9", "69", "6/9"):
        return "maj"
    if q.startswith("7") or q in ("9", "13", "11"):
        return "sus" if "sus" in q else "dom"
    if q in ("sus4",):
        return "sus"
    if q == "-7b5" or q.startswith("-7b5"):
        return "half"
    if q.startswith("dim"):
        return "dim"
    if q in ("-6", "-maj7", "-69"):
        return "min6"
    if q.startswith("-"):
        return "min"
    if q.startswith("+"):
        return "aug"
    return "maj"


# Which chord families each degree carries, in major and minor keys, with how well they fit.
MAJOR = {0: {"maj": 3, "dom": 2.5}, 2: {"min": 3, "dom": 1}, 4: {"min": 3, "dom": 1}, 5: {"maj": 3, "dom": 2.5, "min6": 1.5, "min": 1},
         7: {"dom": 3, "sus": 3}, 9: {"min": 3, "dom": 1}, 11: {"half": 2.5}, 10: {"dom": 1.5}, 8: {"dom": 1, "maj": 1},
         6: {"dim": 1.5, "half": 1.5}, 1: {"dim": 1}, 3: {"dim": 1}}
MINOR = {0: {"min": 3, "min6": 3}, 2: {"half": 3}, 3: {"maj": 2.5}, 5: {"min": 3, "min6": 2.5, "dom": 1},
         7: {"dom": 3, "sus": 2}, 8: {"maj": 2.5, "dom": 2}, 10: {"dom": 2}, 11: {"dim": 2}}


def tonic_pc(key: str) -> int:
    return PITCH_CLASS[key[0].upper() + key[1:]]


def is_minor(key: str) -> bool:
    return key[0].islower()


def fit(chord: dict, key: str) -> float:
    deg = (PITCH_CLASS[chord["root"]] - tonic_pc(key)) % 12
    table = MINOR if is_minor(key) else MAJOR
    return table.get(deg, {}).get(family(chord["quality"]), 0.0)


def resolves(a: dict, b: dict) -> bool:
    """Does `a` resolve down a fifth to `b`?"""
    return (PITCH_CLASS[a["root"]] - PITCH_CLASS[b["root"]]) % 12 == 7


def emissions(chords: list[dict]) -> list[dict]:
    """How well each chord sits in each key, cadences included."""
    out = [{k: fit(c, k) for k in ALL_KEYS} for c in chords]
    for i, c in enumerate(chords):
        nxt = chords[i + 1] if i + 1 < len(chords) else None
        if nxt is None or family(c["quality"]) != "dom" or not resolves(c, nxt):
            continue
        if family(nxt["quality"]) not in ("maj", "min", "min6"):
            continue                       # a dominant into another dominant is a chain, not a cadence
        # A V-I points at the key of the chord it resolves to.
        target_pc = PITCH_CLASS[nxt["root"]]
        tf = family(nxt["quality"])
        keys = [NAMES[target_pc].lower()] if tf in ("min", "min6", "half") else [NAMES[target_pc]]
        for k in keys:
            out[i][k] += 2.0
            out[i + 1][k] += 2.0
            prev = chords[i - 1] if i else None
            if prev is not None and family(prev["quality"]) in ("min", "half") and resolves(prev, c):
                out[i - 1][k] += 2.0
    return out


def key_areas(chords: list[dict], home: str) -> list[str]:
    """The key of each chord: the best path through the 24 keys, paying for each change."""
    if not chords:
        return []
    em = emissions(chords)
    weight = [max(0.5, c.get("beats", 4) / 4) for c in chords]
    score = {k: em[0][k] * weight[0] + (1.0 if k == home else 0) for k in ALL_KEYS}
    back = []
    for i in range(1, len(chords)):
        best_prev = max(score, key=score.get)
        new, ptr = {}, {}
        for k in ALL_KEYS:
            stay = score[k]
            move = score[best_prev] - CHANGE_PENALTY
            if stay >= move:
                new[k], ptr[k] = stay, k
            else:
                new[k], ptr[k] = move, best_prev
            new[k] += em[i][k] * weight[i] + (HOME_PULL if k == home else 0)
        score = new
        back.append(ptr)
    end = home if score.get(home, -1e9) >= max(score.values()) - 1.0 else max(score, key=score.get)
    path = [end]
    for ptr in reversed(back):
        path.append(ptr[path[-1]])
    return list(reversed(path))


def detect_key(chords: list[dict]) -> str:
    """The home key: what fits the whole tune best, with a lift for the last chord being the tonic."""
    if not chords:
        return "C"
    em = emissions(chords)
    totals = {k: sum(e[k] * max(0.5, c.get("beats", 4) / 4) for e, c in zip(em, chords)) for k in ALL_KEYS}
    last, first = chords[-1], chords[0]
    for k in ALL_KEYS:
        for c, lift in ((last, 4.0), (first, 2.0)):
            if PITCH_CLASS[c["root"]] == tonic_pc(k) and fit(c, k) >= 2.5:
                totals[k] += lift
    return max(totals, key=totals.get)


def numeral(root_pc: int, key: str, quality: str = "") -> str:
    """The roman numeral, lower case for minor and half-diminished chords."""
    n = NUMERALS[(root_pc - tonic_pc(key)) % 12]
    return n.lower() if family(quality) in ("min", "min6", "half") else n


def target_numeral(root_pc: int, key: str) -> str:
    """Secondary targets are written upper case: V7/II, ii7/IV."""
    return NUMERALS[(root_pc - tonic_pc(key)) % 12]


def tail(quality: str) -> str:
    """The function's quality mark: one per chord family, alterations left to the symbol."""
    fam = family(quality)
    if fam == "dom":
        if quality.startswith("7#5") or quality.startswith("+7") or quality == "7+":
            return "+7"
        return "7b5" if quality == "7b5" else "7"
    if fam == "sus":
        return "7sus4" if quality.startswith("7") else "sus4"
    if fam == "half":
        return "7b5"
    if fam == "dim":
        return "dim7" if "7" in quality else "dim"
    if quality in ("maj7", "maj7#11", "maj9", "+maj7"):
        return "maj7"
    if quality in ("-7", "-9", "-11"):
        return "7"
    return ""                                                   # 6 chords, triads, minor 6


def function(chords: list[dict], i: int, key: str) -> str:
    c = chords[i]
    q, r = c["quality"], PITCH_CLASS[c["root"]]
    nxt = chords[i + 1] if i + 1 < len(chords) else None
    after = chords[i + 2] if i + 2 < len(chords) else None
    prev = chords[i - 1] if i else None
    tonic = tonic_pc(key)
    fam = family(q)
    t = tail(q)
    if fam in ("dom", "sus") and nxt is not None:
        target = PITCH_CLASS[nxt["root"]]
        own_ii = prev is not None and family(prev["quality"]) in ("min", "half") and resolves(prev, c)
        if resolves(c, nxt) and target != tonic:
            return f"V{t}/{target_numeral(target, key)}"
        # A secondary dominant can reach its target through that target's ii: D7 -> D-7 G7 -> C.
        if (fam == "dom" and after is not None and PITCH_CLASS[nxt["root"]] == r
                and family(nxt["quality"]) in ("min", "half") and resolves(nxt, after)):
            goal = (r + 5) % 12
            if goal != tonic:
                return f"V{t}/{target_numeral(goal, key)}"
        if fam == "dom" and (r - target) % 12 == 1:              # down a semitone: a tritone substitute
            return f"subV{t}" if target == tonic else f"subV{t}/{target_numeral(target, key)}"
    if fam in ("min", "half") and nxt is not None and family(nxt["quality"]) in ("dom", "sus"):
        dom_target = None
        if after is not None:
            if resolves(nxt, after):
                dom_target, sub = PITCH_CLASS[after["root"]], False
            elif (PITCH_CLASS[nxt["root"]] - PITCH_CLASS[after["root"]]) % 12 == 1:
                dom_target, sub = PITCH_CLASS[after["root"]], True
        if dom_target is not None and resolves(c, nxt):
            name = f"subii{t}" if sub else f"ii{t}"
            return name if dom_target == tonic else f"{name}/{target_numeral(dom_target, key)}"
    if fam == "dim":
        return NUMERALS[(r - tonic) % 12] + t
    return numeral(r, key, q) + t


def scale(chords: list[dict], i: int, key: str) -> str:
    c = chords[i]
    q, r = c["quality"], PITCH_CLASS[c["root"]]
    nxt = chords[i + 1] if i + 1 < len(chords) else None
    deg = (r - tonic_pc(key)) % 12
    fam = family(q)
    if q in ("7b9", "7b9b13"):
        return "Phrygian Dominant"
    if q in ("7#9", "7alt", "7#5#9", "7b9#9"):
        return "Altered"
    if q in ("7#11", "9#11", "13#11"):
        return "Lydian b7"
    if q in ("7#5", "7+", "+7"):
        return "Whole Tone"
    if fam == "maj":
        tonic_major = deg == 0 and not is_minor(key)
        return "Ionian" if tonic_major and q != "maj7#11" else "Lydian"
    if fam == "min6":
        return "Melodic Minor"
    if fam == "min":
        if is_minor(key) and deg == 0:
            return "Dorian"
        if nxt and family(nxt["quality"]) == "dom" and resolves(c, nxt):
            return "Dorian"
        return {4: "Phrygian", 9: "Aeolian"}.get(deg, "Dorian") if not is_minor(key) else "Dorian"
    if fam == "half":
        return "Locrian #2" if nxt and nxt["quality"] in ("7b9", "7#9", "7alt") else "Locrian"
    if fam == "dim":
        return "Diminished"
    if fam == "sus":
        return "Mixolydian sus"
    if fam == "aug":
        return "Whole Tone"
    if fam == "dom":
        if nxt and family(nxt["quality"]) in ("min", "min6", "half") and resolves(c, nxt):
            return "Phrygian Dominant"
        if nxt and (r - PITCH_CLASS[nxt["root"]]) % 12 == 1:
            return "Lydian b7"                              # a tritone substitute
        return "Mixolydian"
    return "Ionian"


def analyse(song: dict, key: str | None = None) -> dict:
    """A copy of `song` with key, function and scale filled in on every chord."""
    out = copy.deepcopy(song)
    chords = [c for c in out["chords"] if c.get("root") in PITCH_CLASS]
    given = key or song.get("key")
    detected = detect_key(chords)
    home = given if given and given[0].upper() + given[1:] in PITCH_CLASS else detected
    areas = key_areas(chords, home)
    for i, c in enumerate(chords):
        c["key"] = areas[i]
        c["function"] = function(chords, i, areas[i])
        c["scale"] = scale(chords, i, areas[i])
    for c in out["chords"]:
        if c not in chords:
            c.setdefault("function", ""), c.setdefault("scale", None), c.setdefault("key", home)
    # Key names follow the chart's own spelling: F# major where its chords are written with sharps.
    sharp = {"Db": "C#", "Gb": "F#", "Ab": "G#", "Eb": "D#", "Bb": "A#"}
    for c in chords:
        k = c["key"]
        up = k[0].upper() + k[1:]
        if up in sharp and any("#" in d["root"] for d in chords if d["key"] == k):
            if up in ("Gb", "Db") or k[0].islower():
                c["key"] = sharp[up] if k[0].isupper() else sharp[up].lower()
    out["key"] = home
    mods, here = [], home
    for c in chords:
        if c["key"] != here:
            mods.append({"beat": c["beat"], "key": c["key"], "from": here})
            here = c["key"]
    out["modulations"] = mods
    out["analysis"] = {"method": "rules (jazzlab.rules)", "key": home,
                       "key_from": "given" if home == given else "detected", "detected_key": detected}
    return out
