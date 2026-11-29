"""Harmony tools: negative harmony, alternate scales and substitutions.

All three work on chords as Jazz Lab writes them (a root and one of 21 qualities) and on
the chord-scales of the scale table, so what they produce can be played, drawn on the
fretboard and fed straight back into the builders.

Everything here is standard jazz theory. The one learned piece (which scale is usual for
a chord) is an optional prior that a caller passes in.
"""
from __future__ import annotations

import json
import math
from collections import Counter
from pathlib import Path
from functools import lru_cache

from .notation import PITCH_CLASS
from .scales import CHORD, scale_table

NAMES = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"]


def name(pc: int) -> str:
    return NAMES[pc % 12]


def tones(root_pc: int, quality: str) -> frozenset[int]:
    return frozenset((root_pc + t) % 12 for t in CHORD[quality])


# How common each quality is in jazz charts, so that when a set of notes has several
# names the ordinary one is offered first. A fixed ranking, not a learned model.
COMMONNESS = {"-7": 12, "7": 11, "maj7": 10, "7b9": 9, "6": 8, "7#11": 7, "-7b5": 6, "": 5,
              "7#5": 4, "dim7": 4, "-": 4, "-6": 5, "7sus4": 3, "7#9": 3, "7b5": 2, "-maj7": 3,
              "+": 1, "maj7#11": 1, "+maj7": 1, "sus4": 1, "dim": 1}


# ---- negative harmony ------------------------------------------------------------------

def reflect_pc(pc: int, tonic_pc: int) -> int:
    """Mirror a note about the axis half way between the tonic and its fifth.

    In C the axis falls between E and Eb: C<->G, D<->F, E<->Eb, A<->Bb, B<->Ab. Reflecting
    twice returns the note, whatever the key, which is the property that makes it a mirror.
    """
    return (2 * tonic_pc + 7 - pc) % 12


def _fifth(root_pc: int, quality: str) -> int:
    """The chord's own fifth (flat, perfect or sharp), or the root if it has none."""
    for step in (7, 6, 8):
        if step in CHORD[quality]:
            return (root_pc + step) % 12
    return root_pc


def name_chord(pcs: frozenset[int], prefer_roots: tuple[int, ...] = ()) -> list[dict]:
    """Every chord, in Jazz Lab's vocabulary, that is exactly these notes, best name first.

    Falls back to the closest chords (marked ``approximate``) when the notes have no exact
    name, e.g. a reflected altered dominant. `prefer_roots` are tried in order as tie-breaks.
    """
    exact, near = [], []
    for root in range(12):
        for quality in CHORD:
            have = tones(root, quality)
            if have == pcs:
                exact.append((root, quality, 1.0))
            else:
                overlap = len(have & pcs)
                union = len(have | pcs)
                if overlap >= 3 and union:
                    near.append((root, quality, overlap / union))

    def rank(item):
        root, quality, sim = item
        pref = next((len(prefer_roots) - i for i, p in enumerate(prefer_roots) if p == root), 0)
        return (-sim, -pref, -COMMONNESS.get(quality, 0), len(CHORD[quality]))

    pool = exact if exact else sorted(near, key=rank)[:4]
    return [{"root": name(r), "quality": q, "symbol": f"{name(r)}{q}", "approximate": sim < 1.0,
             "similarity": round(sim, 2)} for r, q, sim in sorted(pool, key=rank)]


def reflect_chord(root: str, quality: str, tonic: str, bass: str | None = None) -> dict:
    """The negative of a chord about a key's axis.

    Following the usual practice the new chord is named from the reflection of the old
    chord's FIFTH (G7 in C becomes F-6, built on the mirror of D), and the mirror of the old
    root is kept as the bass note: F-6/C. Other names for the same notes are returned too,
    because one set of notes has several honest spellings (F-6 is also D-7b5).
    """
    t = PITCH_CLASS[tonic]
    r = PITCH_CLASS[root]
    pcs = frozenset(reflect_pc(p, t) for p in tones(r, quality))
    mirror_root = reflect_pc(r, t)
    mirror_fifth = reflect_pc(_fifth(r, quality), t)
    names = name_chord(pcs, prefer_roots=(mirror_fifth, mirror_root))
    best = names[0]
    bass_pc = reflect_pc(PITCH_CLASS[bass], t) if bass else mirror_root
    slash = name(bass_pc) if bass_pc != PITCH_CLASS[best["root"]] and bass_pc in pcs else None
    return {"symbol": best["symbol"] + (f"/{slash}" if slash else ""), "root": best["root"],
            "quality": best["quality"], "bass": slash, "approximate": best["approximate"],
            "alternatives": [n["symbol"] for n in names[1:4]], "notes": sorted(pcs),
            "mirror_of_root": name(mirror_root)}


def reflect_scale(root: str, scale: str | None, new_root: str, tonic: str) -> dict | None:
    """The scale to play over a reflected chord: the mirror of the original scale's notes,
    named from the scale table. Major reflects to natural minor, Mixolydian to Dorian-family
    sounds, and so on. Where no scale in the table is exactly the mirror, the closest one that
    contains the new chord's notes is returned, marked approximate."""
    from .scales import resolve
    resolved = resolve(scale) if scale else None
    entry = scale_table().get(resolved) if resolved else None
    if not entry:
        return None
    t = PITCH_CLASS[tonic]
    mirrored = frozenset(reflect_pc((PITCH_CLASS[root] + s) % 12, t) for s in entry["semitones"])
    target_root = PITCH_CLASS[new_root]
    best = None
    for gname, g in scale_table().items():
        for r in range(12):
            have = frozenset((r + s) % 12 for s in g["semitones"])
            sim = len(have & mirrored) / len(have | mirrored)
            key = (sim, r == target_root, -abs(len(have) - len(mirrored)))
            if best is None or key > best[0]:
                best = (key, gname, r, have)
    sim, rooted, _ = best[0]
    return {"scale": best[1], "root": name(best[2]), "approximate": sim < 1.0,
            "similarity": round(sim, 2), "rooted_on_chord": rooted,
            "degrees": scale_table()[best[1]]["degrees"]}


# ---- alternate scales --------------------------------------------------------------------

DIATONIC = (0, 2, 4, 5, 7, 9, 11)


def _scale_notes(root_pc: int, gname: str) -> frozenset[int]:
    return frozenset((root_pc + s) % 12 for s in scale_table()[gname]["semitones"])


def _is_dominant(quality: str) -> bool:
    return quality.startswith("7") and not quality.startswith("7sus") or quality in ("7sus4",)


@lru_cache(maxsize=None)
def _profile(root_pc: int, quality: str, gname: str, key_pc: int | None) -> dict | None:
    """What a scale does over a chord, or None if it does not contain the chord's tones."""
    chord = tones(root_pc, quality)
    scale = _scale_notes(root_pc, gname)
    if not chord <= scale:
        return None
    avoid = []
    for note in scale - chord:
        if (note - 1) % 12 in chord:
            # A scale note a semitone above a chord tone clashes with it. The flat 9 over a
            # dominant is the exception: it is the chord's own colour.
            rel = (note - root_pc) % 12
            if not (_is_dominant(quality) and rel == 1):
                avoid.append((note - root_pc) % 12)
    tension = [((n - root_pc) % 12) for n in scale - chord if ((n - root_pc) % 12) in (1, 3, 6, 8, 9)]
    outside = None
    if key_pc is not None:
        key_scale = {(key_pc + d) % 12 for d in DIATONIC}
        outside = len(scale - key_scale)
    return {"avoid": len(avoid), "avoid_degrees": sorted(avoid), "tensions": len(tension),
            "outside": outside, "size": len(scale)}


def alternates(root: str, quality: str, key: str | None = None, prior: Counter | None = None,
               limit: int = 12) -> list[dict]:
    """Every scale in the table that can be played over this chord, most usable first.

    A scale qualifies if it contains all of the chord's tones. Without a `prior` they are
    ordered by how few avoid-notes it has (a note a semitone above a chord tone), then how
    little colour it adds. With a `prior` (how often each scale is used with this quality)
    the usual choices come first. Each result says what kind of choice it is:
    ``inside`` (diatonic to the key), ``colour`` (one or two notes out) or ``outside``.
    """
    r = PITCH_CLASS[root]
    kp = PITCH_CLASS[key[0].upper() + key[1:]] if key else None
    if key and key[0].islower():
        kp = (kp + 3) % 12        # judge a minor key by its relative major's notes
    out = []
    for gname in scale_table():
        p = _profile(r, quality, gname, kp)
        if p is None:
            continue
        kind = "inside" if p["outside"] == 0 else ("colour" if (p["outside"] or 0) <= 2 else "outside")
        if p["outside"] is None:
            kind = "colour" if p["tensions"] <= 2 else "outside"
        conventional = (prior or Counter()).get(gname, 0)
        out.append({"scale": gname, "degrees": scale_table()[gname]["degrees"], "kind": kind,
                    "avoid_notes": p["avoid"], "tensions": p["tensions"], "outside": p["outside"],
                    "conventional": conventional})
    total = sum(c["conventional"] for c in out) or 1
    for c in out:
        c["conventional"] = round(c["conventional"] / total, 3)
    if prior:
        # How usual the scale is for this chord comes first, then how little it clashes.
        out.sort(key=lambda c: (-c["conventional"], c["avoid_notes"], c["tensions"], c["outside"] or 0, c["scale"]))
    else:
        out.sort(key=lambda c: (c["avoid_notes"], c["tensions"], c["outside"] or 0, c["scale"]))
    return out[:limit]


# ---- substitutions -------------------------------------------------------------------------
#
# A rule looks at the chart and offers replacements. Each offer says which chords it
# replaces and what it puts there, and carries a name a person can read ("Tritone
# substitution: G7 -> Db7"), so the app can show them, audition them one at a time, and
# apply any mix. Rules never change the length of the tune: the new chords share the
# old chords' time.

DOMINANTS = {"7", "7b9", "7#9", "7#11", "7#5", "7b5"}
MAJOR_TONICS = {"maj7", "6", "", "maj7#11"}
MINOR_QUALITIES = {"-", "-7", "-6", "-maj7"}

RULES = {
    "tritone": ("Tritone substitution", 1),
    "tritone_ii": ("Tritone substitution with its ii", 3),
    "related_ii": ("Related ii before the dominant", 1),
    "backdoor": ("Backdoor dominant", 2),
    "backdoor_ii": ("Backdoor ii-V", 3),
    "dim_passing": ("Diminished passing chord", 2),
    "tonic_sub": ("Tonic substitute", 1),
    "iv_minor": ("Minor iv for IV", 2),
    "turnaround_iii": ("iii-VI-ii-V turnaround", 2),
    "turnaround_dameron": ("Tadd Dameron turnaround", 3),
    "coltrane": ("Coltrane changes", 3),
    "approach": ("Chromatic approach chord", 3),
    "dom_colour": ("Recoloured dominant", 1),
    "tonic_colour": ("Tonic colour", 1),
    "minor_colour": ("Minor colour", 1),
    "dom_chain": ("Dominant chain", 2),
    "minor_ii": ("Minor ii-V", 2),
    # Hard-bop
    "sus_ii_v": ("Sus chord for the ii-V", 1),
    "upper_structure": ("Upper-structure triad", 1),
    "pedal": ("Pedal point under the ii-V", 2),
    "deceptive": ("Deceptive resolution", 2),
    "borrowed": ("Borrowed bVI-bVII cadence", 2),
    "constant_structure": ("Constant structure", 3),
    "side_slip": ("Side-slipped ii-V", 3),
}

# Which rules the Harmony control offers. data/substitutions.json can name a subset;
# without it every rule is on.
_OFFERED_FILE = Path(__file__).resolve().parents[2] / "data" / "substitutions.json"


def offered() -> set[str]:
    if _OFFERED_FILE.exists():
        return set(json.loads(_OFFERED_FILE.read_text())["offered"])
    return set(RULES)


def _pc(chord: dict) -> int:
    return PITCH_CLASS[chord["root"]]


def _mk(root_pc: int, quality: str, beat: float, beats: float, bass: int | None = None) -> dict:
    """A chord; `bass` makes it a slash chord (the bass note under another chord)."""
    return {"beat": beat, "beats": beats, "root": name(root_pc), "quality": quality,
            "symbol": f"{name(root_pc)}{quality}" + (f"/{name(bass)}" if bass is not None else ""),
            "bass": name(bass) if bass is not None else None}


def _adjacent(chords: list[dict], i: int) -> bool:
    return i + 1 < len(chords) and abs(chords[i]["beat"] + chords[i]["beats"] - chords[i + 1]["beat"]) < 1e-6


def _offer(rule: str, chords: list[dict], first: int, last: int, new: list[dict], text: str, tag: str = "",
           harder: bool = False) -> dict:
    """`harder` bumps the strength by one: the same idea in a less obvious place."""
    span = chords[first:last + 1]
    return {"id": f"{rule}:{first}" + (f":{tag}" if tag else ""), "rule": rule, "name": RULES[rule][0],
            "strength": min(3, RULES[rule][1] + (1 if harder else 0)),
            "text": text, "first": first, "last": last, "beat": span[0]["beat"],
            "end": span[-1]["beat"] + span[-1]["beats"],
            "was": [c["symbol"] for c in span], "now": [c["symbol"] for c in new], "new": new}


def _resolves_down_fifth(chords, i) -> bool:
    return _adjacent(chords, i) and (_pc(chords[i + 1]) - _pc(chords[i])) % 12 == 5


def options(song: dict, min_beats: float = 1.0) -> list[dict]:
    """Every substitution the rules can offer for this chart, overlapping ones included."""
    chords = [c for c in song["chords"] if c.get("root")]
    out: list[dict] = []
    for i, c in enumerate(chords):
        q, r, b, d = c["quality"], _pc(c), c["beat"], c["beats"]
        nxt = chords[i + 1] if _adjacent(chords, i) else None
        prev = chords[i - 1] if i > 0 and abs(chords[i - 1]["beat"] + chords[i - 1]["beats"] - b) < 1e-6 else None
        dom_to_tonic = q in DOMINANTS and nxt is not None and (_pc(nxt) - r) % 12 == 5
        major_target = dom_to_tonic and nxt["quality"] in MAJOR_TONICS

        if q in DOMINANTS:
            sub = (r + 6) % 12
            out.append(_offer("tritone", chords, i, i, [_mk(sub, "7#11" if q in ("7", "7#11") else "7", b, d)],
                              f"{c['symbol']} -> {name(sub)}7: shares the 3rd and 7th"
                              + (", and the bass slides down a semitone to the target." if dom_to_tonic else "."),
                              harder=not dom_to_tonic))
            if d >= 2 * min_beats + 1:
                half = d / 2
                out.append(_offer("tritone_ii", chords, i, i,
                                  [_mk((sub + 7) % 12, "-7", b, half), _mk(sub, "7", b + half, d - half)],
                                  f"{c['symbol']} -> {name((sub + 7) % 12)}-7 {name(sub)}7: the tritone sub with its own ii.",
                                  harder=not dom_to_tonic))
            prev_is_ii = prev is not None and (_pc(prev) - r) % 12 == 7 and prev["quality"] in ("-7", "-7b5")
            if not prev_is_ii and d >= 2:
                half = d / 2
                minor_target = nxt is not None and nxt["quality"] in MINOR_QUALITIES
                for ii_q in ("-7", "-7b5"):
                    if ii_q == "-7b5" and not minor_target:
                        continue                         # the major-target version is the separate "minor ii-V"
                    out.append(_offer("related_ii", chords, i, i,
                                      [_mk((r + 7) % 12, ii_q, b, half), _mk(r, q, b + half, d - half)],
                                      f"{c['symbol']} -> {name((r + 7) % 12)}{ii_q} {c['symbol']}: the ii that leads into it.",
                                      ii_q, harder=not dom_to_tonic))
        if major_target:
            bd = (_pc(nxt) + 10) % 12
            out.append(_offer("backdoor", chords, i, i, [_mk(bd, "7", b, d)],
                              f"{c['symbol']} -> {name(bd)}7: the backdoor dominant, a whole tone below the tonic."))
            if d >= 2:
                half = d / 2
                out.append(_offer("backdoor_ii", chords, i, i,
                                  [_mk((_pc(nxt) + 5) % 12, "-7", b, half), _mk(bd, "7", b + half, d - half)],
                                  f"{c['symbol']} -> {name((_pc(nxt) + 5) % 12)}-7 {name(bd)}7: the backdoor ii-V."))

        # A diminished chord a semitone above, passing up a whole step to the next chord.
        if nxt is not None and (_pc(nxt) - r) % 12 == 2 and q not in DOMINANTS and d >= 2:
            half = d / 2
            out.append(_offer("dim_passing", chords, i, i,
                              [_mk(r, q, b, half), _mk((r + 1) % 12, "dim7", b + half, d - half)],
                              f"{c['symbol']} -> {c['symbol']} {name((r + 1) % 12)}dim7: a passing diminished chord up to {nxt['symbol']}."))

        fn = c.get("function") or ""
        if q in ("maj7", "6") and fn.startswith("I") and not fn.startswith(("II", "IV", "V")) and d >= 2:
            for step, tag in ((4, "iii"), (9, "vi")):
                sub = (r + step) % 12
                out.append(_offer("tonic_sub", chords, i, i, [_mk(sub, "-7", b, d)],
                                  f"{c['symbol']} -> {name(sub)}-7: the {tag} chord shares most of the tonic's notes."))
        if q == "maj7" and fn.startswith("IV") and not fn.startswith("IVm"):
            out.append(_offer("iv_minor", chords, i, i, [_mk(r, "-7", b, d)],
                              f"{c['symbol']} -> {name(r)}-7: the minor iv, borrowed from the parallel minor."))

        # The same chord, coloured differently.
        if q in DOMINANTS:
            for alt in ("7b9", "7#9", "7#11", "7#5"):
                if alt != q:
                    out.append(_offer("dom_colour", chords, i, i, [_mk(r, alt, b, d)],
                                      f"{c['symbol']} -> {name(r)}{alt}: the same dominant with a different tension.", alt))
        if q == "maj7":
            for alt, why in (("6", "a sixth instead of the seventh"), ("maj7#11", "a lydian #11")):
                out.append(_offer("tonic_colour", chords, i, i, [_mk(r, alt, b, d)],
                                  f"{c['symbol']} -> {name(r)}{alt}: {why}.", alt))
        if q == "-7":
            for alt, why in (("-6", "a minor sixth"), ("-maj7", "a major seventh over the minor")):
                out.append(_offer("minor_colour", chords, i, i, [_mk(r, alt, b, d)],
                                  f"{c['symbol']} -> {name(r)}{alt}: {why}.", alt))
        # A minor seventh that leads down a fifth into a dominant becomes a dominant too.
        if q == "-7" and nxt is not None and nxt["quality"] in DOMINANTS and (_pc(nxt) - r) % 12 == 5:
            out.append(_offer("dom_chain", chords, i, i, [_mk(r, "7", b, d)],
                              f"{c['symbol']} -> {name(r)}7: a chain of dominants into {nxt['symbol']}."))
        # The minor ii-V (half-diminished then altered), used for a major target or none.
        if (q in DOMINANTS and d >= 2 and not (prev is not None and (_pc(prev) - r) % 12 == 7)
                and not (nxt is not None and nxt["quality"] in MINOR_QUALITIES)):
            half = d / 2
            out.append(_offer("minor_ii", chords, i, i,
                              [_mk((r + 7) % 12, "-7b5", b, half), _mk(r, "7b9", b + half, d - half)],
                              f"{c['symbol']} -> {name((r + 7) % 12)}-7b5 {name(r)}7b9: a minor ii-V.", "mi",
                              harder=not dom_to_tonic))

        # ii-V-I, a bar each: Coltrane changes through the ii, the V and the first bar of the I,
        # six chords two beats apart, the way the cycle is usually played over a ii-V-I.
        if (i + 2 < len(chords) and _adjacent(chords, i) and _adjacent(chords, i + 1) and q == "-7"
                and chords[i + 1]["quality"] in DOMINANTS and (_pc(chords[i + 1]) - r) % 12 == 5
                and chords[i + 2]["quality"] in MAJOR_TONICS and (_pc(chords[i + 2]) - r) % 12 == 10
                and d == 4 and chords[i + 1]["beats"] == 4 and chords[i + 2]["beats"] >= 4):
            tonic = _pc(chords[i + 2])
            seq = [(r, "-7"), ((tonic + 3) % 12, "7"), ((tonic + 8) % 12, "maj7"),
                   ((tonic + 11) % 12, "7"), ((tonic + 4) % 12, "maj7"), ((tonic + 7) % 12, "7")]
            new = [_mk(rt, ql, b + 2 * k, 2) for k, (rt, ql) in enumerate(seq)]
            rest = chords[i + 2]["beats"] - 4
            new.append(_mk(tonic, chords[i + 2]["quality"], b + 12, rest) if rest > 0 else None)
            out.append(_offer("coltrane", chords, i, i + 2, [c for c in new if c],
                              f"ii-V into {chords[i + 2]['symbol']}, through the major-third cycle: "
                              + " ".join(name(rt) + ql for rt, ql in seq) + f", landing on {chords[i + 2]['symbol']}."))

        # I vi ii V (adjacent, one chord each) as two different turnarounds.
        if i + 3 < len(chords) and all(_adjacent(chords, i + k) for k in range(3)):
            c0, c1, c2, c3 = chords[i:i + 4]
            if (q in ("maj7", "6") and c1["quality"] == "-7" and (_pc(c1) - r) % 12 == 9
                    and c2["quality"] == "-7" and (_pc(c2) - r) % 12 == 2
                    and c3["quality"] in DOMINANTS and (_pc(c3) - r) % 12 == 7):
                out.append(_offer("turnaround_iii", chords, i, i + 1,
                                  [_mk((r + 4) % 12, "-7", c0["beat"], c0["beats"]),
                                   _mk((r + 9) % 12, "7b9", c1["beat"], c1["beats"])],
                                  f"I vi -> {name((r + 4) % 12)}-7 {name((r + 9) % 12)}7b9: the iii-VI turnaround."))
                out.append(_offer("turnaround_dameron", chords, i, i + 3,
                                  [_mk(r, "maj7", c0["beat"], c0["beats"]),
                                   _mk((r + 3) % 12, "maj7", c1["beat"], c1["beats"]),
                                   _mk((r + 8) % 12, "maj7", c2["beat"], c2["beats"]),
                                   _mk((r + 1) % 12, "7", c3["beat"], c3["beats"])],
                                  "I vi ii V -> I bIII bVI bII7: the Tadd Dameron turnaround."))

        # ---- hard-bop -------------------------------------------------------------------
        ii_v = (nxt is not None and q in ("-7", "-7b5") and nxt["quality"] in DOMINANTS
                and (_pc(nxt) - r) % 12 == 5)
        target = chords[i + 2] if ii_v and i + 2 < len(chords) and _adjacent(chords, i + 1) else None
        resolves_home = target is not None and (_pc(target) - _pc(nxt)) % 12 == 5
        if ii_v:
            v = _pc(nxt)
            total = d + nxt["beats"]
            out.append(_offer("sus_ii_v", chords, i, i + 1, [_mk(v, "7sus4", b, total)],
                              f"{c['symbol']} {nxt['symbol']} -> {name(v)}7sus4: the ii and V as one sus chord."))
            out.append(_offer("pedal", chords, i, i + 1,
                              [_mk(r, q, b, d, bass=v), _mk(v, nxt["quality"], b + d, nxt["beats"])],
                              f"{c['symbol']} over {name(v)}: the ii sits on the V's root, a pedal into {nxt['symbol']}."))
            if d >= 4 and nxt["beats"] >= 4:
                out.append(_offer("side_slip", chords, i, i + 1,
                                  [_mk((r + 1) % 12, q, b, d / 2), _mk(r, q, b + d / 2, d / 2),
                                   _mk((v + 1) % 12, nxt["quality"], b + d, nxt["beats"] / 2),
                                   _mk(v, nxt["quality"], b + d + nxt["beats"] / 2, nxt["beats"] / 2)],
                                  f"Each chord of the ii-V slides in from a half step above."))
            if resolves_home and target["quality"] in MAJOR_TONICS:
                t = _pc(target)
                out.append(_offer("borrowed", chords, i, i + 1,
                                  [_mk((t + 8) % 12, "maj7", b, d), _mk((t + 10) % 12, "7", b + d, nxt["beats"])],
                                  f"ii-V -> {name((t + 8) % 12)}maj7 {name((t + 10) % 12)}7: bVI and bVII borrowed from the minor."))
                out.append(_offer("constant_structure", chords, i, i + 1,
                                  [_mk((t + 3) % 12, "maj7#11", b, d), _mk((t + 1) % 12, "maj7#11", b + d, nxt["beats"])],
                                  f"ii-V -> {name((t + 3) % 12)}maj7#11 {name((t + 1) % 12)}maj7#11: one shape sliding down into {target['symbol']}."))
        # The dominant with a triad on top: 13b9 (VI over it) or 13#11 (II over it).
        if q in DOMINANTS and d >= 2:
            for step, sound in ((9, "13b9"), (2, "13#11")):
                out.append(_offer("upper_structure", chords, i, i,
                                  [_mk((r + step) % 12, "", b, d, bass=r)],
                                  f"{c['symbol']} -> {name((r + step) % 12)}/{name(r)}: a major triad on top for a {sound} sound.", sound))
        # V into a long tonic: land first on bVImaj7, then the tonic.
        if dom_to_tonic and major_target and nxt["beats"] >= 8:
            t = _pc(nxt)
            nb = nxt["beat"]
            half = nxt["beats"] / 2
            out.append(_offer("deceptive", chords, i + 1, i + 1,
                              [_mk((t + 8) % 12, "maj7", nb, half), _mk(t, nxt["quality"], nb + half, half)],
                              f"{c['symbol']} lands on {name((t + 8) % 12)}maj7 before {nxt['symbol']}: a deceptive resolution."))

        # A chord a semitone above or below the next one, in its last beat.
        if nxt is not None and d >= 2 and q not in DOMINANTS:
            for step, word in ((1, "above"), (-1, "below")):
                ap = (_pc(nxt) + step) % 12
                if ap == r:
                    continue
                out.append(_offer("approach", chords, i, i,
                                  [_mk(r, q, b, d - 1), _mk(ap, nxt["quality"], b + d - 1, 1)],
                                  f"{name(ap)}{nxt['quality']} a semitone {word} {nxt['symbol']}, leaning in."))
    keep = offered()
    # Every new chord starts and lasts on the half-beat grid, or the band would play off the time.
    on_grid = lambda o: all((c["beat"] * 2) % 1 == 0 and (c["beats"] * 2) % 1 == 0 for c in o["new"])
    return [o for o in out if o["rule"] in keep and on_grid(o)]


def choose(opts: list[dict], strength: int, bars: float, beats_per_bar: int = 4, seed: int = 1) -> list[dict]:
    """A non-overlapping set of substitutions of about the right density.

    strength 1 (light) takes only the mildest rules, at most one per eight bars; 2 (medium)
    adds the rest of the middle rules, one per four bars; 3 (heavy) allows everything, one
    per two. The same seed always chooses the same ones; a new seed is a different roll.
    """
    import random
    if strength <= 0:
        return []
    per_bars = {1: 8, 2: 4, 3: 2}[min(strength, 3)]
    cap = max(1, int(bars / per_bars))
    pool = [o for o in opts if o["strength"] <= strength]
    rng = random.Random(seed)
    rng.shuffle(pool)
    chosen: list[dict] = []
    used: set[int] = set()
    per_rule: Counter = Counter()
    limit = max(1, math.ceil(cap / 2))           # no one rule supplies more than half of the picks
    for o in pool:
        span = set(range(o["first"], o["last"] + 1))
        if span & used or per_rule[o["rule"]] >= limit:
            continue
        chosen.append(o)
        used |= span
        per_rule[o["rule"]] += 1
        if len(chosen) >= cap:
            break
    return sorted(chosen, key=lambda o: o["first"])


def apply(song: dict, chosen: list[dict]) -> dict:
    """The tune with the chosen substitutions in place, same length and same sections."""
    import copy
    out = copy.deepcopy(song)
    playable = [c for c in out["chords"] if c.get("root")]
    replace = {o["first"]: o for o in chosen}
    skip = {i for o in chosen for i in range(o["first"] + 1, o["last"] + 1)}
    rebuilt: list[dict] = []
    for i, c in enumerate(playable):
        if i in skip:
            continue
        if i in replace:
            for new in replace[i]["new"]:
                rebuilt.append(new | {"inversion": None, "ending": c.get("ending"),
                                      "key": c.get("key"), "function": "", "scale": None})
        else:
            rebuilt.append(c)
    # Chords with no root (rests, N.C.) keep their place in time.
    rests = [c for c in out["chords"] if not c.get("root")]
    out["chords"] = sorted(rebuilt + rests, key=lambda c: c["beat"])
    out["substitutions"] = [{"id": o["id"], "name": o["name"], "beat": o["beat"], "was": o["was"], "now": o["now"]}
                            for o in chosen]
    return out


def negative_song(song: dict, prior: dict | None = None) -> dict:
    """The whole tune in negative harmony, each chord mirrored about its own key area.

    The length, sections and rests are untouched. Each chord's scale is the mirror of its
    scale when the scale table has one rooted on the new chord, else the most usual scale for
    the new chord, so the fretboard and the comping always have something sensible.
    """
    import copy
    out = copy.deepcopy(song)
    home = song.get("key") or "C"
    for c in out["chords"]:
        if not c.get("root"):
            continue
        key = c.get("key") or home
        tonic = key[0].upper() + key[1:]
        was_root, was_scale = c["root"], c.get("scale")
        r = reflect_chord(c["root"], c["quality"], tonic, c.get("bass"))
        scale = reflect_scale(was_root, was_scale, r["root"], tonic) if was_scale else None
        if not (scale and scale["rooted_on_chord"] and not scale["approximate"]):
            usual = alternates(r["root"], r["quality"], key, Counter((prior or {}).get(r["quality"], {})), limit=1)
            scale = {"scale": usual[0]["scale"]} if usual else None
        c.update(root=r["root"], quality=r["quality"], bass=r["bass"], symbol=r["symbol"],
                 function="", scale=scale["scale"] if scale else None, alternate=None)
    out["negative_harmony"] = True
    return out
