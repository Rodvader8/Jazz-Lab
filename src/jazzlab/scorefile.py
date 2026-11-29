"""MusicXML, MIDI and Guitar Pro (3-5) files -> Jazz Lab songs.

Each format is read into one common `Score` (bars, notes, and any chord symbols
the file carries). Chord symbols are used when the file has them; otherwise the
chords are worked out from the notes (`infer_chords`). Either way the result is
turned into iReal token text and handed to `ireal.song_from_fields`, so repeats,
endings, timing and quality mapping are the importer's own and the song plays,
transposes and analyses like any other import.

What the inference can and cannot do is measured, not assumed: see
tools/check_chord_inference.py. A file of a melody alone has no harmony to find.

Not read: Guitar Pro 6/7 (.gpx, .gp), which needs a container reader of its own.
One meter and one tempo per file; changes are noted, not followed.
"""
from __future__ import annotations

import io
import math
import re
import struct
import zipfile
from dataclasses import dataclass, field
from pathlib import Path

from . import ireal
from .scales import CHORD

MAX_SCORE = 20 * 1024 * 1024     # bytes, once unpacked


class ScoreError(ValueError):
    """The file can't become a chart; the message says why, for the user."""


# ------------------------------------------------------------------- the score

@dataclass
class Bar:
    start: float                 # in quarter notes from the start of the score
    open: bool = False           # repeat starts here
    close: bool = False          # repeat ends here
    ending: int = 0              # numbered ending this bar belongs to (0 = none)


@dataclass
class Score:
    title: str = ""
    composer: str = ""
    key: str | None = None       # iReal spelling: "Bb", "G-"
    tempo: int = 0
    num: int = 4
    den: int = 4
    bars: list[Bar] = field(default_factory=list)
    notes: list[tuple[float, float, int]] = field(default_factory=list)    # (start, length, pitch) in quarters
    chords: list[tuple[float, str]] = field(default_factory=list)          # (start, iReal spelling)
    notes_about: list[str] = field(default_factory=list)
    source: str = ""

    @property
    def bar_len(self) -> float:
        return self.num * 4 / self.den


# ------------------------------------------------------------------ chord names

# Jazz Lab quality -> iReal spelling (the reader in ireal.map_quality takes these back).
_IREAL = {"": "", "6": "6", "maj7": "^7", "maj7#11": "^7#11", "7": "7", "7b9": "7b9", "7#9": "7#9",
          "7#11": "7#11", "7#5": "7#5", "7b5": "7b5", "7sus4": "7sus", "sus4": "sus", "-": "-",
          "-7": "-7", "-6": "-6", "-7b5": "h7", "-maj7": "-^7", "dim": "o", "dim7": "o7",
          "+": "+", "+maj7": "+^7"}
_NOTE = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"]
_PC = {"C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11}


def pc_name(pc: int) -> str:
    return _NOTE[pc % 12]


def _root_pc(letter: str, accidental: str) -> int:
    return (_PC[letter.upper()] + {"#": 1, "b": -1, "": 0}[accidental]) % 12


# MusicXML <kind> values -> iReal quality text
_XML_KIND = {
    "major": "", "minor": "-", "augmented": "+", "diminished": "o", "dominant": "7",
    "major-seventh": "^7", "minor-seventh": "-7", "diminished-seventh": "o7",
    "augmented-seventh": "7#5", "half-diminished": "h7", "major-minor": "-^7",
    "major-sixth": "6", "minor-sixth": "-6", "dominant-ninth": "7", "major-ninth": "^7",
    "minor-ninth": "-7", "dominant-11th": "7", "dominant-13th": "7", "major-11th": "^7",
    "major-13th": "^7", "minor-11th": "-7", "minor-13th": "-7", "suspended-fourth": "sus",
    "suspended-second": "sus", "power": "", "none": "", "other": "",
}


def _spell(root_step: str, root_alter: int, quality: str, bass: tuple[str, int] | None) -> str | None:
    root = pc_name(_root_pc(root_step, "#" if root_alter > 0 else "b" if root_alter < 0 else ""))
    # keep the printed spelling of the root (Bb, not A#) so the chart reads as written
    root = root_step.upper() + ("#" if root_alter > 0 else "b" if root_alter < 0 else "")
    text = root + quality
    if bass:
        text += "/" + bass[0].upper() + ("#" if bass[1] > 0 else "b" if bass[1] < 0 else "")
    return text if ireal.CHORD_RE.fullmatch(text) else None


def gp_chord_name(name: str) -> str | None:
    """Guitar Pro's own chord naming ("Bb7M", "Dm9", "Db79-/5-", "F6add9") -> iReal spelling."""
    m = re.match(r"^\s*([A-G])([#b]?)(.*)$", name)
    if not m:
        return None
    letter, acc, rest = m.groups()
    rest = rest.strip()
    bass = ""
    if "/" in rest and re.search(r"/[A-G][#b]?$", rest):
        rest, b = rest.rsplit("/", 1)
        bass = "/" + b
    rest = rest.replace("m7M", "-^7").replace("mM7", "-^7").replace("7M", "^7").replace("M7", "^7").replace("maj", "^").replace("Maj", "^")
    rest = re.sub(r"^m(?!\^)", "-", rest)
    rest = rest.replace("min", "-").replace("dim", "o").replace("aug", "+")
    rest = rest.replace("/", "")
    rest = re.sub(r"(?<=[\d^+-])(5|9|11|13)-", r"b\1", rest)      # GP writes "7 flat 9" as 79- and a flat 5 as 5-
    rest = re.sub(r"(?<=[\d^+-])(5|9|11|13)\+", r"#\1", rest)    # and a sharp 5 as 5+
    rest = re.sub(r"^-\^(?=\d)", "-^", rest)
    if re.fullmatch(r"-?\^?\d?", rest) is None and not ireal.CHORD_RE.fullmatch(letter + acc + rest):
        # something custom: reduce to the features the importer reads, or give up
        rest = re.sub(r"[^-^+hob#\d]|sus", lambda mm: mm.group(0) if mm.group(0) == "sus" else "", rest)
    text = letter + acc + rest + bass
    return text if ireal.CHORD_RE.fullmatch(text) else None


# ----------------------------------------------------------------------- MusicXML

def read_musicxml(path: Path) -> Score:
    import xml.etree.ElementTree as ET
    raw = path.read_bytes()
    if path.suffix.lower() == ".mxl" or raw[:2] == b"PK":
        with zipfile.ZipFile(io.BytesIO(raw)) as z:
            inner = next((n for n in z.namelist() if n.lower().endswith((".xml", ".musicxml"))
                          and not n.startswith("META-INF")), None)
            if not inner:
                raise ScoreError("that .mxl holds no score")
            if z.getinfo(inner).file_size > MAX_SCORE:
                raise ScoreError("that .mxl unpacks to more than 20 MB")
            with z.open(inner) as f:
                raw = f.read(MAX_SCORE + 1)      # the size in the header can lie
            if len(raw) > MAX_SCORE:
                raise ScoreError("that .mxl unpacks to more than 20 MB")
    try:
        root = ET.fromstring(raw)
    except ET.ParseError as err:
        raise ScoreError(f"not valid MusicXML: {err}") from err
    root_tag = root.tag.split("}")[-1]
    if root_tag == "score-timewise":
        raise ScoreError("timewise MusicXML isn't read; export it as partwise")
    if root_tag != "score-partwise":
        raise ScoreError("this XML isn't a MusicXML score")
    sc = Score(source=str(path))
    sc.title = (root.findtext("work/work-title") or root.findtext("movement-title") or "").strip()
    for c in root.findall("identification/creator"):
        if c.get("type") == "composer" and c.text:
            sc.composer = c.text.strip()
    parts = root.findall("part")
    if not parts:
        raise ScoreError("the score has no parts")

    start = 0.0
    divisions = 1.0
    for pi, part in enumerate(parts):
        divisions, pos0 = 1.0, 0.0
        ending_open = 0
        for mi, meas in enumerate(part.findall("measure")):
            pos = 0.0                                  # quarters from the measure start
            longest = 0.0
            last_dur = 0.0
            if pi == 0:
                bar = Bar(start=pos0)
                sc.bars.append(bar)
            bar = sc.bars[mi] if mi < len(sc.bars) else None
            for el in meas:
                tag = el.tag
                if tag == "attributes":
                    d = el.findtext("divisions")
                    if d:
                        divisions = float(d)
                    ts = el.find("time")
                    if ts is not None and pi == 0 and mi == 0:
                        sc.num, sc.den = int(ts.findtext("beats")), int(ts.findtext("beat-type"))
                    ks = el.find("key")
                    if ks is not None and pi == 0 and sc.key is None and ks.findtext("fifths") is not None:
                        sc.key = _key_from_fifths(int(ks.findtext("fifths")), ks.findtext("mode") == "minor")
                elif tag == "note":
                    dur = float(el.findtext("duration") or 0) / divisions
                    if el.find("grace") is not None:
                        continue
                    chord_tone = el.find("chord") is not None
                    at = pos - (last_dur if chord_tone else 0.0)
                    pitch = el.find("pitch")
                    if pitch is not None and el.find("rest") is None:
                        step = pitch.findtext("step")
                        alter = int(float(pitch.findtext("alter") or 0))
                        midi = 12 * (int(pitch.findtext("octave")) + 1) + _PC[step] + alter
                        sc.notes.append((pos0 + at, dur, midi))
                    if not chord_tone:
                        last_dur = dur
                        pos += dur
                    longest = max(longest, pos)
                elif tag == "backup":
                    pos -= float(el.findtext("duration") or 0) / divisions
                elif tag == "forward":
                    pos += float(el.findtext("duration") or 0) / divisions
                    longest = max(longest, pos)
                elif tag == "harmony" and pi == 0:
                    text = _xml_harmony(el)
                    if text:
                        sc.chords.append((pos0 + pos, text))
                elif tag == "direction" and pi == 0:
                    snd = el.find("sound")
                    if snd is not None and snd.get("tempo") and not sc.tempo:
                        sc.tempo = int(float(snd.get("tempo")))
                elif tag == "barline" and bar is not None:
                    rep = el.find("repeat")
                    if rep is not None:
                        if rep.get("direction") == "forward":
                            bar.open = True
                        else:
                            bar.close = True
                    end = el.find("ending")
                    if end is not None and end.get("type") == "start":
                        ending_open = int(re.match(r"\d+", end.get("number", "1")).group())
                    if end is not None and end.get("type") in ("stop", "discontinue"):
                        pass
            if bar is not None and ending_open:
                bar.ending = ending_open
            # an ending stops at its own closing barline
            if meas.find("barline/ending[@type='stop']") is not None or meas.find("barline/ending[@type='discontinue']") is not None:
                ending_open = 0
            span = max(longest, pos, 0.0)
            pos0 += span if span > 0 else sc.bar_len
        if pi == 0:
            continue
    if not sc.bars:
        raise ScoreError("the score has no bars")
    return sc


def _key_from_fifths(fifths: int, minor: bool) -> str:
    majors = ["Cb", "Gb", "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#"]
    minors = ["Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#", "G#", "D#", "A#"]
    i = max(-7, min(7, fifths)) + 7
    return minors[i] + "-" if minor else majors[i]


def _xml_harmony(el) -> str | None:
    root = el.find("root")
    if root is None:
        return None
    step = root.findtext("root-step")
    alter = int(float(root.findtext("root-alter") or 0))
    kind_el = el.find("kind")
    kind = (kind_el.text or "").strip() if kind_el is not None else "major"
    quality = None
    printed = kind_el.get("text") if kind_el is not None else None
    if printed:
        from .pdfchart import chord_to_ireal
        got = chord_to_ireal(step + ("#" if alter > 0 else "b" if alter < 0 else "") + printed)
        if got:
            quality = got[len(step) + (1 if alter else 0):]
    if quality is None:
        quality = _XML_KIND.get(kind, "")
        for deg in el.findall("degree"):
            v, a, t = deg.findtext("degree-value"), int(float(deg.findtext("degree-alter") or 0)), deg.findtext("degree-type")
            if t == "alter" and v in ("5", "9", "11", "13"):
                quality += {("9", -1): "b9", ("9", 1): "#9", ("5", -1): "b5", ("5", 1): "#5", ("11", 1): "#11", ("13", -1): "b13"}.get((v, a), "")
    bass = el.find("bass")
    b = (bass.findtext("bass-step"), int(float(bass.findtext("bass-alter") or 0))) if bass is not None else None
    return _spell(step, alter, quality, b)


# --------------------------------------------------------------------------- MIDI

def read_midi(path: Path) -> Score:
    data = path.read_bytes()
    if data[:4] != b"MThd":
        raise ScoreError("not a MIDI file")
    fmt, ntrk, division = struct.unpack(">HHH", data[8:14])
    if division & 0x8000:
        raise ScoreError("SMPTE-timed MIDI isn't read")
    sc = Score(source=str(path), title=path.stem.replace("_", " "))
    pos, tempo_us = 14, None
    for _ in range(ntrk):
        if data[pos:pos + 4] != b"MTrk":
            break
        (length,) = struct.unpack(">I", data[pos + 4:pos + 8])
        track, pos = data[pos + 8:pos + 8 + length], pos + 8 + length
        i, tick, status, held = 0, 0, 0, {}
        while i < len(track):
            delta = 0
            while True:
                b = track[i]; i += 1
                delta = (delta << 7) | (b & 0x7F)
                if not b & 0x80:
                    break
            tick += delta
            b = track[i]
            if b == 0xFF:
                kind, ln = track[i + 1], track[i + 2]
                j = i + 3
                if ln & 0x80:                            # a multi-byte length
                    ln, j = ln & 0x7F, i + 3
                    while True:
                        c = track[j - 0]; j += 1
                        ln = (ln << 7) | (c & 0x7F)
                        if not c & 0x80:
                            break
                body = track[j:j + ln]
                i = j + ln
                if kind == 0x51 and tempo_us is None and ln == 3:
                    tempo_us = int.from_bytes(body, "big")
                elif kind == 0x58 and ln >= 2 and not sc.bars and sc.num == 4 and sc.den == 4 and tick == 0:
                    sc.num, sc.den = body[0], 2 ** body[1]
                elif kind == 0x59 and ln == 2 and sc.key is None:
                    sc.key = _key_from_fifths(struct.unpack("b", body[:1])[0], body[1] == 1)
                elif kind == 0x03 and body and not sc.title.strip():
                    sc.title = body.decode("latin-1").strip()
                continue
            if b in (0xF0, 0xF7):
                ln, j = track[i + 1], i + 2
                i = j + ln
                continue
            if b & 0x80:
                status, i = b, i + 1
            ch, kind = status & 0x0F, status & 0xF0
            if kind in (0xC0, 0xD0):
                i += 1
                continue
            d1, d2 = track[i], track[i + 1]
            i += 2
            if ch == 9:
                continue                                  # drums carry no harmony
            if kind == 0x90 and d2 > 0:
                again = held.get((ch, d1))
                if again is not None:                     # struck again before it was released
                    sc.notes.append((again / division, max(1, tick - again) / division, d1))
                held[(ch, d1)] = tick
            elif kind == 0x80 or (kind == 0x90 and d2 == 0):
                t0 = held.pop((ch, d1), None)
                if t0 is not None:
                    sc.notes.append((t0 / division, max(1, tick - t0) / division, d1))
        for (_, key), t0 in held.items():                 # a note nothing ended: it sounds to the end of the track
            sc.notes.append((t0 / division, max(1, tick - t0) / division, key))
    if not sc.notes:
        raise ScoreError("that MIDI file has no pitched notes")
    sc.tempo = round(60_000_000 / tempo_us) if tempo_us else 0
    end = max(s + l for s, l, _ in sc.notes)
    n = max(1, math.ceil(end / sc.bar_len - 0.05))
    sc.bars = [Bar(start=k * sc.bar_len) for k in range(n)]
    return sc


# ----------------------------------------------------------------- Guitar Pro 3-5

def read_guitarpro(path: Path) -> Score:
    try:
        import guitarpro
    except ImportError as err:
        raise ScoreError("reading Guitar Pro files needs pyguitarpro (pip install pyguitarpro)") from err
    if path.suffix.lower() in (".gpx", ".gp"):
        raise ScoreError("Guitar Pro 6/7 files (.gpx, .gp) aren't read yet; save it as .gp5 first")
    try:
        song = guitarpro.parse(str(path))
    except Exception as err:  # noqa: BLE001 - the library raises assorted errors on bad files
        raise ScoreError(f"couldn't read that Guitar Pro file: {err}") from err
    sc = Score(source=str(path), title=(song.title or "").strip(), composer=(song.music or song.artist or "").strip(),
               tempo=int(song.tempo or 0))
    heads = song.measureHeaders
    if not heads:
        raise ScoreError("the file has no bars")
    t0 = heads[0].start
    ts = heads[0].timeSignature
    sc.num, sc.den = ts.numerator, ts.denominator.value
    sc.key = _key_from_fifths(*heads[0].keySignature.value[:1], bool(heads[0].keySignature.value[1]))
    for h in heads:
        alt = h.repeatAlternative
        ending = (alt & -alt).bit_length() if alt else 0
        sc.bars.append(Bar(start=(h.start - t0) / 960, open=bool(h.isRepeatOpen),
                           close=h.repeatClose > 0, ending=ending))
    for tr in song.tracks:
        if tr.isPercussionTrack:
            continue
        for m in tr.measures:
            for v in m.voices:
                for b in v.beats:
                    if b.effect.chord is not None and b.effect.chord.name:
                        text = gp_chord_name(b.effect.chord.name)
                        if text and (b.start - t0) / 960 not in {c[0] for c in sc.chords}:
                            sc.chords.append(((b.start - t0) / 960, text))
                    for n in b.notes:
                        if n.type == guitarpro.NoteType.rest or n.type == guitarpro.NoteType.dead:
                            continue
                        pitch = tr.strings[n.string - 1].value + n.value + tr.offset
                        sc.notes.append(((b.start - t0) / 960, b.duration.time / 960, pitch))
    sc.chords.sort()
    return sc


# ----------------------------------------------------------- chords from notes

# What each quality is made of, with how much each tone counts as evidence. The
# third and seventh say what the chord is; the fifth is often left out.
_TONE_WEIGHT = {0: 1.0, 3: 1.0, 4: 1.0, 10: 0.9, 11: 0.9, 9: 0.6, 7: 0.45, 6: 0.7, 8: 0.7, 1: 0.7, 5: 0.7}
_COMMON = {"7": 0.03, "-7": 0.03, "maj7": 0.02, "": 0.0, "-": 0.0, "-7b5": -0.01, "dim7": -0.02,
           "7b9": -0.03, "7#9": -0.04, "7#11": -0.04, "maj7#11": -0.05, "7#5": -0.04, "7b5": -0.05,
           "+": -0.06, "+maj7": -0.08, "sus4": -0.04, "7sus4": -0.02, "-6": -0.01, "6": -0.01,
           "-maj7": -0.03, "dim": -0.04}
_COLOUR = {2, 5, 9}          # a ninth, eleventh or thirteenth over a chord is colour, not a clash


def _weights(notes: list[tuple[float, float, int]], t0: float, t1: float) -> tuple[list[float], int | None]:
    w = [0.0] * 12
    lowest = None
    for s, ln, p in notes:
        ov = min(s + ln, t1) - max(s, t0)
        if ov <= 0:
            continue
        reg = 1.0
        if p < 55:
            reg = 1.6               # low notes carry the root
        elif p > 80:
            reg = 0.5               # a melody's high notes are not the harmony
        w[p % 12] += ov * reg
        if lowest is None or p < lowest:
            lowest = p
    return w, (lowest % 12 if lowest is not None else None)


def best_chord(w: list[float], bass: int | None) -> tuple[str, float] | None:
    total = sum(w)
    if total < 0.25:
        return None
    best = (-9.0, "", 0)
    for root in range(12):
        for q, ivs in CHORD.items():
            tones = set(ivs)
            matched = sum(w[(root + i) % 12] * _TONE_WEIGHT[i] for i in ivs)
            outside = sum(w[(root + i) % 12] * (0.25 if i in _COLOUR else 0.9)
                          for i in range(12) if i not in tones)
            missing = sum(0.12 for i in ivs if _TONE_WEIGHT[i] >= 0.9 and w[(root + i) % 12] <= 0.02 * total)
            s = (matched - outside) / total - missing + _COMMON.get(q, 0)
            if bass is not None:
                if bass == root:
                    s += 0.22
                elif (bass - root) % 12 in tones:
                    s += 0.05
            if s > best[0]:
                best = (s, q, root)
    return pc_name(best[2]) + _IREAL[best[1]], best[0]


SPLIT_MARGIN = -0.05         # how much better each half must fit than the whole bar to split it


def infer_chords(sc: Score) -> list[tuple[float, str]]:
    """A chord per bar, or per half bar where the two halves clearly differ."""
    out: list[tuple[float, str]] = []
    half = sc.num // 2 if sc.num % 2 == 0 and sc.num >= 4 else 0
    for i, bar in enumerate(sc.bars):
        end = sc.bars[i + 1].start if i + 1 < len(sc.bars) else bar.start + sc.bar_len
        whole = best_chord(*_weights(sc.notes, bar.start, end))
        pick = [(bar.start, whole)]
        if half:
            mid = bar.start + half * 4 / sc.den
            a, b = best_chord(*_weights(sc.notes, bar.start, mid)), best_chord(*_weights(sc.notes, mid, end))
            if a and b and a[0] != b[0] and whole and min(a[1], b[1]) > whole[1] + SPLIT_MARGIN:
                pick = [(bar.start, a), (mid, b)]
        for t, c in pick:
            if c is not None:
                out.append((t, c[0]))
            elif out:
                out.append((t, out[-1][1]))            # silence: the chord before carries on
    return out


# -------------------------------------------------------------------- into a song

def _bar_of(sc: Score, t: float) -> int:
    lo, hi = 0, len(sc.bars) - 1
    while lo < hi:
        mid = (lo + hi + 1) // 2
        if sc.bars[mid].start <= t + 1e-6:
            lo = mid
        else:
            hi = mid - 1
    return lo


def to_song(sc: Score, force_infer: bool = False) -> dict:
    notes = list(sc.notes_about)
    explicit = sorted(sc.chords)
    covered = {_bar_of(sc, t) for t, _ in explicit}
    if explicit and not force_infer and len(covered) >= max(1, len(sc.bars) // 2):
        chords, how = explicit, "chord symbols in the file"
    elif sc.notes:
        chords, how = infer_chords(sc), "worked out from the notes (no chord symbols in the file); about 2 roots in 3 were right on the jazz tabs tested, so check them"
    else:
        raise ScoreError("the file has no chord symbols and no notes to work chords out from")
    notes.append(f"chords: {how}")
    pulse = 4 / sc.den                                   # quarters per cell
    if f"T{sc.num}{sc.den}" not in {f"T{a}{b}" for a, b in ireal.METERS.values()}:
        notes.append(f"meter {sc.num}/{sc.den} isn't one the importer reads; played as 4/4")
        sc.num, sc.den, pulse = 4, 4, 1.0
    per_bar: list[list[tuple[int, str]]] = [[] for _ in sc.bars]
    for t, c in chords:
        i = _bar_of(sc, t)
        off = min(sc.num - 1, max(0, round((t - sc.bars[i].start) / pulse)))
        per_bar[i].append((off, c))
    out: list[str] = []
    prev = None
    for i, bar in enumerate(sc.bars):
        cs = sorted(dict(per_bar[i]).items())
        if not cs and prev:
            cs = [(0, prev)]                              # nothing new in this bar: hold the last chord
        elif cs and cs[0][0] > 0 and prev:
            cs = [(0, prev)] + cs
        cells = [" "] * sc.num
        for off, c in cs:
            cells[off] = c
        body = "".join(cells)
        prev = cs[-1][1] if cs else prev
        if bar.open:
            out.append("{")
        elif out and out[-1][-1:] not in "{}|":
            out.append("|")
        out.append((f"N{bar.ending}" if bar.ending else "") + (body if body.strip() else " "))
        if bar.close:
            out.append("}")
    music = f"T{sc.num}{sc.den}" + "".join(out) + "Z"
    key = sc.key
    if not key:
        last = next((c for _, c in reversed(chords)), "C")
        m = re.match(r"([A-G][#b]?)(-?)", last)
        key = m.group(1) + m.group(2)
        notes.append(f"no key in the file; {key} taken from the last chord")
    song = ireal.song_from_fields({
        "title": sc.title or Path(sc.source).stem.replace("_", " "), "composer": "", "style": "", "key": key,
        "transpose": None, "music": music, "groove": "", "bpm": sc.tempo, "repeats": 0})
    if sc.composer:
        song["composer"] = song["ireal"]["composer"] = sc.composer
    song["source"] = f"Score file: {Path(sc.source).name}"
    rep = song["import_report"]
    rep["notes"] = list(dict.fromkeys(notes + rep["notes"]))
    return song


READERS = {".xml": read_musicxml, ".musicxml": read_musicxml, ".mxl": read_musicxml,
           ".mid": read_midi, ".midi": read_midi, ".kar": read_midi,
           ".gp3": read_guitarpro, ".gp4": read_guitarpro, ".gp5": read_guitarpro,
           ".gpx": read_guitarpro, ".gp": read_guitarpro}


def read_score(path: str | Path) -> Score:
    path = Path(path)
    reader = READERS.get(path.suffix.lower())
    if not reader:
        raise ScoreError(f"don't know how to read {path.suffix or 'that file'} "
                         f"(MusicXML, MIDI and Guitar Pro 3-5 are read)")
    return reader(path)


def read_file(path: str | Path, force_infer: bool = False) -> dict:
    return to_song(read_score(path), force_infer)
