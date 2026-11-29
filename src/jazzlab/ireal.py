"""Read iReal Pro charts into Jazz Lab's own song shape. No LLM, no network.

iReal Pro shares charts as links: ``irealbook://`` (the old, plain format) and
``irealb://`` (the current one, whose chord string is scrambled). A playlist is
many songs in one link. Users meet them as a link in a browser, an exported
.html file full of them, or a pasted string, and `read_charts()` takes any of
those.

What the format is, and where each fact came from
-------------------------------------------------
Nothing here is guessed; each rule is from one of these, cross-checked where
they overlap. The code is written fresh from the descriptions - none of it is
copied, and in particular none from the GPL implementation listed last.

* iReal Pro's own spec, "iReal Pro Custom Chord Chart Protocol"
  (irealpro.com/ireal-pro-file-format): the irealbook:// fields, every bar line,
  section, ending, time-signature and staff-text token, the chord qualities,
  and the cell model - a row is 16 cells, a chord or a space takes one cell,
  a comma separates without taking one, N.C. is ``n``, ``x``/``r`` repeat one
  or two bars, ``p`` is a slash, ``()`` holds a small alternate chord.
* Data::iRealPro by Johan Vromans (github.com/sciurius/perl-Data-iRealPro,
  Perl Artistic/GPL dual licence): the 10 fields of an irealb:// song, the
  ``1r34LbKcu7`` prefix, the 50-character block permutation and the three
  substitutions (``XyQ`` three spaces, ``LZ`` " |", ``Kcl`` "| x"), the rule
  that a final 50/51-character block is left unscrambled, and the ``===``
  playlist separator with the playlist name last.
* ireal-reader by pianosnake (github.com/pianosnake/ireal-reader, MIT) and
  accompaniser by Stephen Irons (github.com/ironss/accompaniser, MIT, whose
  doc/url_obfuscation.txt is where the permutation was first worked out):
  the same unscrambling, independently; the D.C./D.S./Fine directives.
* ireal-musicxml by Karim Ratib (github.com/infojunkie/ireal-musicxml,
  GPL-3.0; read for the format notes in doc/irealpro.md, not copied): that a
  cell is not a beat and that iReal schedules chords inside a bar from the empty
  cells as hints (citing the iReal forum thread "Using empty cells to control
  chord duration"): leading empty cells are discarded, each chord gets at least
  one beat; that T12 means 12/8; that ``U`` marks where the player stops on the
  last chorus; ``*NN`` position prefixes inside staff text.

How a chart becomes a song
--------------------------
1. Unscramble and tokenise the chord string.
2. Group tokens into *printed bars*, in page order, each with its cells,
   meter and markings. ``x`` and ``r`` bars are filled from the bars before
   them on the page. This is the order a chart is read in.
3. Time each bar: chords are placed by cell, then scaled to the bar's beats
   with every chord getting at least one pulse (largest remainder, ties to the
   earlier chord - so two chords in a 3/4 bar split 2+1).
4. Expand the form - repeats, numbered endings, ``<3x>`` counts, D.C./D.S. al
   Coda/Fine/Nth ending - into the bar sequence of one chorus.
5. Map each chord onto the 21 qualities Jazz Lab voices (notation.py,
   scales.CHORD). The chart's own text is kept beside it as ``written``.

Conventions where the format leaves room (stated, so they can be argued with):
repeats are not taken again after a D.C./D.S. jump, and the last ending is
taken then unless the directive names one; a coda reached only by the
``Q`` signs, with no D.C./D.S., is played after the last chorus, so it is kept
out of the looping chorus and listed in the report; a bar that is only empty
cells holds the chord before it; ``U`` (player end on the last chorus) does not
shorten the chorus.

Nothing is dropped silently. Anything the reader cannot place goes in the
song's ``import_report["problems"]``; lossy-but-understood reductions (a C-9
voiced as C-7) are counted in ``import_report["reduced"]``.
"""
from __future__ import annotations

import hashlib
import html
import re
import urllib.parse
from dataclasses import dataclass, field

from .notation import PITCH_CLASS

PREFIX = "1r34LbKcu7"
SCHEME = re.compile(r"irealb(?:ook)?://[^\s\"'<>]+")

# ---------------------------------------------------------------- unscramble

def _swap(i: int) -> int:
    """Where character i of a 50-character block came from.

    The scramble mirrors positions 0-4 with 45-49 and 10-23 with 26-39 and
    leaves the rest; mirroring twice is the identity, so one function both
    scrambles and unscrambles.
    """
    return 49 - i if (i < 5 or i >= 45 or 10 <= i < 24 or 26 <= i < 40) else i


def unscramble(body: str) -> str:
    """The plain chord string from an irealb:// music field."""
    if body.startswith(PREFIX):
        body = body[len(PREFIX):]
    out = []
    # Whole blocks are permuted, except that a tail of 50 or 51 characters is
    # left as it is - so a block is only touched while more than 51 remain.
    while len(body) > 51:
        block, body = body[:50], body[50:]
        out.append("".join(block[_swap(i)] for i in range(50)))
    out.append(body)
    text = "".join(out)
    return text.replace("XyQ", "   ").replace("LZ", " |").replace("Kcl", "| x")


# ------------------------------------------------------------------ tokenise

# Quality vocabulary. Anything outside it is reported, not guessed at silently.
_QUALITY = r"(?:sus|alt|add|maj|min|[-+^ho#b\d]|\((?:add)?\d+\))*"
_NOTE = r"[A-G][b#]?"
CHORD_RE = re.compile(
    rf"(?P<root>{_NOTE}|W)(?P<qual>{_QUALITY})(?P<custom>\*[^*|\[\]{{}}<>]{{0,16}}\*)?"
    rf"(?:/(?P<bass>{_NOTE}))?(?:\((?P<alt>[^)]*)\))?")
ALT_ONLY_RE = re.compile(r"\((?P<alt>[^)]*)\)")
TIME_RE = re.compile(r"T(\d)(\d)")
METERS = {"22": (2, 2), "32": (3, 2), "24": (2, 4), "34": (3, 4), "44": (4, 4),
          "54": (5, 4), "64": (6, 4), "74": (7, 4), "28": (2, 8), "38": (3, 8),
          "48": (4, 8), "58": (5, 8), "68": (6, 8), "78": (7, 8), "98": (9, 8),
          "12": (12, 8)}


@dataclass
class Token:
    kind: str
    value: object = None
    pos: int = 0


def tokenize(music: str) -> tuple[list[Token], list[str]]:
    """Tokens of a plain chord string, and a problem line per character that
    matches nothing in the format."""
    tokens, problems, i = [], [], 0
    simple = {"{": "open_repeat", "}": "close_repeat", "[": "open_double",
              "]": "close_double", "|": "bar", "Z": "final", " ": "space",
              ",": None, "x": "repeat1", "r": "repeat2", "n": "nc", "p": "slash",
              "Q": "coda", "S": "segno", "U": "end", "f": "fermata", "Y": None,
              "s": None, "l": None, "\n": None, "\r": None}
    while i < len(music):
        ch = music[i]
        rest = music[i:]
        if ch == "<":
            end = music.find(">", i)
            if end < 0:
                problems.append(f"unclosed staff text at {i}: {rest[:20]!r}")
                break
            tokens.append(Token("text", music[i + 1:end], i))
            i = end + 1
            continue
        if ch == "*" and i + 1 < len(music) and music[i + 1].isalpha():
            tokens.append(Token("section", music[i + 1], i))
            i += 2
            continue
        m = TIME_RE.match(rest)
        if m and (m.group(1) + m.group(2)) in METERS:
            tokens.append(Token("time", METERS[m.group(1) + m.group(2)], i))
            i += 3
            continue
        if ch == "N" and i + 1 < len(music) and music[i + 1].isdigit():
            tokens.append(Token("ending", int(music[i + 1]), i))
            i += 2
            continue
        m = CHORD_RE.match(rest)
        if m:
            tokens.append(Token("chord", m.groupdict(), i))
            i += m.end()
            continue
        m = ALT_ONLY_RE.match(rest)
        if m:
            tokens.append(Token("alt_only", m.group("alt"), i))
            i += m.end()
            continue
        if ch in simple:
            if simple[ch]:
                tokens.append(Token(simple[ch], None, i))
            i += 1
            continue
        problems.append(f"unknown character {ch!r} at {i}: "
                        f"...{music[max(0, i - 12):i + 12]!r}...")
        i += 1
    return tokens, problems


# --------------------------------------------------------------- chord names

# Jazz Lab voices exactly these (scales.CHORD); everything maps onto one.
JAZZLAB_QUALITIES = {"", "6", "maj7", "maj7#11", "7", "7b9", "7#9", "7#11", "7#5",
                     "7b5", "7sus4", "sus4", "-", "-7", "-6", "-7b5", "-maj7",
                     "dim", "dim7", "+", "+maj7"}

_FEATURE = re.compile(r"sus|alt|add|maj|min|[b#]\d+|\d+|[-+^ho]|\(add\d+\)|\(\d+\)")


def map_quality(qual: str) -> tuple[str, bool, str | None]:
    """iReal quality text -> (Jazz Lab quality, lossy, problem or None).

    Read as features rather than looked up, so a combination nobody listed
    still lands sensibly. Lossy means the chord carries something Jazz Lab's 21
    qualities cannot say (a ninth, a second alteration); the root and the
    chord's family are always kept.
    """
    q = qual.replace("min", "-").replace("maj", "^")
    parts = _FEATURE.findall(q)
    if "".join(parts) != q:
        return _family(q), True, f"quality {qual!r} has characters outside the format"
    minor = "-" in parts
    major7 = "^" in parts
    half = "h" in parts
    dim = "o" in parts
    aug = "+" in parts
    sus = "sus" in parts
    alt = "alt" in parts
    # "add9" adds a tone to a triad; that 9 is not a seventh chord's ninth.
    added = {parts[k + 1] for k, p in enumerate(parts[:-1]) if p == "add"}
    numbers = [p for k, p in enumerate(parts) if p.isdigit()
               and not (k and parts[k - 1] == "add")]
    altered = [p for p in parts if p[0] in "b#" and p[1:].isdigit()]
    seventh = any(n in ("7", "9", "11", "13") for n in numbers) or alt
    sixth = any(n in ("6", "69") for n in numbers)
    plain = {"", "-", "^", "o", "h", "+", "sus", "7", "-7", "^7", "o7", "h7", "6",
             "-6", "-^7", "7sus", "7b9", "7#9", "7#11", "7#5", "7b5", "-7b5",
             "^7#11", "^7#5", "+"}
    lossy = q not in plain

    if half or (minor and seventh and "b5" in altered):
        return "-7b5", lossy, None
    if dim:
        return ("dim7" if seventh or major7 else "dim"), lossy, None
    if minor:
        if major7:
            return "-maj7", lossy, None
        if seventh:
            return "-7", lossy, None
        if sixth:
            return "-6", lossy, None
        return "-", lossy or bool(altered), None
    if major7:
        if "#11" in altered or "b5" in altered:
            return "maj7#11", lossy, None
        if "#5" in altered or aug:
            return "+maj7", lossy, None
        return "maj7", lossy, None
    if aug and not seventh:
        return "+", lossy, None
    if sus or numbers == ["11"]:
        return ("7sus4" if seventh else "sus4"), lossy or numbers == ["11"], None
    if seventh:
        # The first alteration the voicings can sound decides; b13 is a #5.
        for token, quality in (("b9", "7b9"), ("#9", "7#9"), ("#5", "7#5"),
                               ("b13", "7#5"), ("b5", "7b5"), ("#11", "7#11")):
            if token in altered:
                return quality, lossy, None
        if aug:
            return "7#5", lossy, None
        if alt:
            return "7#9", True, None
        return "7", lossy, None
    if sixth:
        return "6", lossy, None
    # Triads with added colour: 2, add9, 5 (a power chord).
    return "", lossy or bool(added), None


def _family(q: str) -> str:
    for start, quality in (("-", "-7"), ("^", "maj7"), ("h", "-7b5"), ("o", "dim7"),
                           ("+", "+"), ("sus", "7sus4"), ("7", "7"), ("6", "6")):
        if q.startswith(start):
            return quality
    return ""


def jazzlab_chord(root: str, quality: str, bass: str | None) -> str:
    return root + quality + (f"/{bass}" if bass else "")


# ---------------------------------------------------------------- page bars

@dataclass
class Cell:
    kind: str                 # chord | nc | space | slash
    chord: dict | None = None


@dataclass
class Bar:
    index: int = 0
    cells: list[Cell] = field(default_factory=list)
    meter: tuple[int, int] = (4, 4)
    section: str | None = None
    repeat_start: bool = False
    repeat_end: bool = False
    ending: int | None = None
    segno: bool = False
    coda_before: bool = False      # Q before the bar's first cell
    coda_after: bool = False       # Q after it: "to coda" once the bar is played
    fine: bool = False
    directive: dict | None = None  # D.C./D.S. and where it goes
    times: int | None = None       # <3x>
    final: bool = False
    double_end: bool = False       # closed by ]
    end_mark: bool = False         # U
    repeat_sign: int = 0           # 1 for x, 2 for r
    texts: list[str] = field(default_factory=list)
    chords: list[dict] = field(default_factory=list)   # timed, filled later
    held: bool = False             # nothing written: the chord before continues


DIRECTIVE = re.compile(
    r"D\.?\s*([CS])\.?\s*al\s+(coda|fine|(\d)\s*(?:st|nd|rd|th)?\s*end)", re.I)
TIMES = re.compile(r"^\s*(?:(\d+)\s*x|x\s*(\d+))\s*$", re.I)


def _read_text(raw: str) -> str:
    # "<*74Solos>" carries a vertical offset first.
    return re.sub(r"^\*\d\d", "", raw).strip()


def page_bars(tokens: list[Token], problems: list[str], notes: list[str]) -> list[Bar]:
    """Group tokens into the bars as printed, in page order."""
    bars: list[Bar] = []
    meter = (4, 4)
    bar: Bar | None = None
    pending = Bar()                 # markings seen while no bar is open

    def open_bar() -> Bar:
        nonlocal pending
        b = pending
        b.meter = meter
        pending = Bar()
        return b

    def close(b: Bar | None) -> None:
        nonlocal pending
        if b is None:
            return
        if b.cells or b.repeat_sign:
            b.index = len(bars)
            bars.append(b)
        else:
            # A bar line straight after another ("||"): no bar, but whatever was
            # marked on it belongs to the next one.
            for name in ("section", "ending", "times", "directive"):
                if getattr(b, name) is not None and getattr(pending, name) is None:
                    setattr(pending, name, getattr(b, name))
            for name in ("repeat_start", "segno", "coda_before", "fine", "end_mark"):
                if getattr(b, name):
                    setattr(pending, name, True)
            pending.texts += b.texts
            # A close marked on an empty bar applies to the bar before it.
            if bars and (b.repeat_end or b.final or b.coda_after):
                bars[-1].repeat_end |= b.repeat_end
                bars[-1].final |= b.final
                bars[-1].double_end |= b.double_end
                bars[-1].coda_after |= b.coda_after

    for t in tokens:
        target = bar if bar is not None else pending
        k = t.kind
        if k in ("open_repeat", "open_double", "bar"):
            close(bar)
            bar = open_bar()
            if k == "open_repeat":
                bar.repeat_start = True
        elif k in ("close_repeat", "close_double", "final"):
            if bar is None:
                if bars:
                    bars[-1].repeat_end |= k == "close_repeat"
                    bars[-1].final |= k == "final"
                    bars[-1].double_end |= k == "close_double"
                continue
            bar.repeat_end |= k == "close_repeat"
            bar.final |= k == "final"
            bar.double_end |= k == "close_double"
            close(bar)
            bar = None
        elif k == "time":
            meter = t.value
            target.meter = meter
        elif k == "section":
            target.section = t.value
        elif k == "ending":
            target.ending = t.value
        elif k == "segno":
            target.segno = True
        elif k == "end":
            target.end_mark = True
        elif k == "fermata":
            pass
        elif k == "coda":
            if bar is not None and bar.cells:
                bar.coda_after = True
            else:
                target.coda_before = True
        elif k == "text":
            text = _read_text(t.value)
            if not text or text == "/":
                continue
            m = DIRECTIVE.search(text)
            if m:
                target.directive = {"from": m.group(1).upper(),
                                    "to": "ending" if m.group(3) else m.group(2).lower(),
                                    "ending": int(m.group(3)) if m.group(3) else None,
                                    "text": text}
            elif text.lower() == "fine":
                target.fine = True
            elif TIMES.match(text):
                m = TIMES.match(text)
                target.times = int(m.group(1) or m.group(2))
            else:
                target.texts.append(text)
        elif k == "space":
            if bar is not None:
                bar.cells.append(Cell("space"))
            # A space outside any bar is layout between a closing and an
            # opening bar line, not a beat.
        elif k in ("chord", "nc", "slash", "repeat1", "repeat2", "alt_only"):
            if bar is None:
                bar = open_bar()
            if k == "chord":
                bar.cells.append(Cell("chord", t.value))
            elif k == "nc":
                bar.cells.append(Cell("nc"))
            elif k == "slash":
                bar.cells.append(Cell("slash"))
            elif k == "alt_only":
                # "(A7b9)" on its own: the small chord printed above the one
                # before it. Shown, never played.
                last = next((c for c in reversed(bar.cells) if c.kind == "chord"), None)
                if last is not None:
                    last.chord = {**last.chord, "alt": last.chord.get("alt") or t.value}
                else:
                    notes.append(f"alternate chord ({t.value}) printed over a repeat sign "
                                 f"or an empty cell; shown in iReal, not played")
            else:
                bar.repeat_sign = 1 if k == "repeat1" else 2
    close(bar)
    return bars


def _chord_from(raw: dict, previous: dict | None, problems: list[str]) -> dict | None:
    """A chord cell as Jazz Lab chord fields (untimed)."""
    root = raw["root"]
    qual = raw["qual"] or ""
    custom = (raw["custom"] or "").strip("*").strip()
    if custom and not qual:
        # "D*m*": a quality typed as free text. Read it the same way, after
        # the usual handwritten spellings (m, M7, the triangle, o-slash).
        qual = (custom.replace("Δ", "^").replace("ø", "h").replace("°", "o")
                .replace("maj", "^").replace("min", "-").replace("M", "^"))
        qual = re.sub(r"^m(?!aj)", "-", qual)
    written = raw["root"] + (raw["qual"] or "") + (raw["custom"] or "") + (f"/{raw['bass']}" if raw["bass"] else "")
    if root == "W":
        # An invisible root: the chord before it, over a new bass.
        if previous is None:
            problems.append(f"invisible-root chord {written!r} with no chord before it")
            return None
        root, qual = previous["root"], previous["ireal_quality"]
        written = root + qual + (f"/{raw['bass']}" if raw["bass"] else "")
    quality, lossy, problem = map_quality(qual)
    if custom:
        lossy = True
    if problem:
        problems.append(f"{written}: {problem}; read as {quality or 'major'}")
    if root not in PITCH_CLASS or (raw["bass"] and raw["bass"] not in PITCH_CLASS):
        problems.append(f"{written}: a note name Jazz Lab cannot spell")
        return None
    return {"symbol": jazzlab_chord(root, quality, raw["bass"]), "root": root,
            "quality": quality, "bass": raw["bass"], "written": written,
            "ireal_quality": qual, "lossy": lossy, "alt": raw.get("alt")}


def resolve_repeat_signs(bars: list[Bar], problems: list[str]) -> None:
    """Fill x and r bars from the bars before them on the page."""
    for i, b in enumerate(bars):
        if b.repeat_sign == 1:
            if i == 0:
                problems.append("bar 1 repeats a bar that does not exist")
                continue
            b.cells = [Cell(c.kind, c.chord) for c in bars[i - 1].cells]
        elif b.repeat_sign == 2:
            if i < 2:
                problems.append(f"bar {i + 1} repeats two bars that do not exist")
                continue
            b.cells = [Cell(c.kind, c.chord) for c in bars[i - 2].cells]
            nxt = bars[i + 1] if i + 1 < len(bars) else None
            if nxt is not None and not any(c.kind in ("chord", "nc") for c in nxt.cells) \
                    and not nxt.repeat_sign:
                nxt.cells = [Cell(c.kind, c.chord) for c in bars[i - 1].cells]
                nxt.repeat_sign = -2       # filled by the r before it
            else:
                problems.append(f"bar {i + 1}: two-bar repeat without its empty partner bar")


def time_bars(bars: list[Bar], problems: list[str], reduced: dict) -> None:
    """Give every chord in every bar a start and a length, in quarter beats."""
    previous: dict | None = None
    for b in bars:
        num, den = b.meter
        # Pulses: quarters for /2 and /4 meters, eighths for /8.
        unit = 0.5 if den == 8 else 1.0
        pulses = num if den == 8 else int(num * 4 / den)
        segments: list[list] = []          # [chord or None for N.C., cells]
        lead = 0
        for c in b.cells:
            if c.kind == "chord":
                chord = _chord_from(c.chord, previous, problems)
                if chord is None:
                    if segments:
                        segments[-1][1] += 1
                    continue
                segments.append([chord, 1])
                previous = chord
            elif c.kind == "nc":
                segments.append([{"symbol": "N.C.", "root": None, "quality": "",
                                  "bass": None, "written": "n", "lossy": False}, 1])
            elif c.kind == "slash":
                if segments:
                    segments[-1][1] += 1
                elif previous is not None:
                    # A slash opening a bar: the chord before sounds again here.
                    segments.append([previous, 1])
            elif segments:                  # space
                segments[-1][1] += 1
            else:
                lead += 1                   # leading empty cells are discarded
        if not segments:
            if previous is None:
                # Nothing to hold yet (a count-in, or a chart with no chords).
                b.chords = []
                continue
            segments = [[previous, 1]]
            b.held = True
        for chord, _ in segments:
            if chord.get("lossy"):
                key = f"{chord['written'][len(chord['root'] or ''):].split('/')[0]} -> {chord['quality'] or 'major'}"
                reduced[key] = reduced.get(key, 0) + 1
        sizes = _allocate([n for _, n in segments], pulses)
        if sizes is None:
            problems.append(f"bar {b.index + 1}: {len(segments)} chords in a bar of "
                            f"{pulses} pulses; split evenly")
            sizes = [pulses / len(segments)] * len(segments)
        at = 0.0
        b.chords = []
        for (chord, _), size in zip(segments, sizes):
            b.chords.append({**chord, "at": at * unit, "beats": size * unit})
            at += size


def _allocate(cells: list[int], pulses: int) -> list[int] | None:
    """Share a bar's pulses out in proportion to cells, at least one each.

    Largest remainder, with ties going to the earlier chord, so two equal
    chords in a three-pulse bar get 2 and 1.
    """
    if len(cells) > pulses:
        return None
    total = sum(cells)
    exact = [n * pulses / total for n in cells]
    sizes = [max(1, int(e)) for e in exact]
    while sum(sizes) > pulses:             # minimums overshot: trim the largest
        i = max(range(len(sizes)), key=lambda j: (sizes[j] - exact[j], j))
        if sizes[i] <= 1:
            i = max(range(len(sizes)), key=lambda j: sizes[j])
        sizes[i] -= 1
    while sum(sizes) < pulses:
        i = max(range(len(sizes)), key=lambda j: (exact[j] - sizes[j], -j))
        sizes[i] += 1
    return sizes


# ------------------------------------------------------------------- the form

def expand(bars: list[Bar], problems: list[str], notes: list[str]) -> list[int]:
    """Page bars -> the bar order of one chorus, as indices into `bars`."""
    n = len(bars)
    order: list[int] = []
    codas = [i for i, b in enumerate(bars) if b.coda_before or b.coda_after]
    al_coda = any(b.directive and b.directive["to"] == "coda" for b in bars)
    # The coda section starts at the last Q that opens a bar; the "to coda"
    # sign is the first Q before it. A Q opening a bar with none before it is
    # a coda iReal's player goes to after the last chorus.
    # A Q on the very first bar is not a coda after the chart: it marks the
    # intro as where the last chorus goes to vamp out (Killer Joe, Off Minor).
    # Read as a coda, it left the whole chart out of the chorus.
    coda_start = next((i for i in reversed(codas) if bars[i].coda_before and i > 0), None)
    to_coda = next((i for i in codas if coda_start is not None and i < coda_start), None)
    if codas and coda_start is None:
        if bars[0].coda_before:
            notes.append("the last chorus goes back to the intro (a coda sign on the first bar); "
                         "the chorus is played as written")
        else:
            notes.append("a 'to coda' sign with no coda after it; ignored")

    stop_at = n
    if coda_start is not None and not al_coda:
        # Reached only by the player on the last chorus: not part of the loop.
        stop_at = coda_start
        notes.append(f"coda of {n - coda_start} bars (from page bar {coda_start + 1}) "
                     f"is played after the last chorus; left out of the chorus")
    elif al_coda and to_coda is None:
        problems.append("D.C./D.S. al Coda but no 'to coda' sign; played through to the coda")

    # After "D.S. al Coda" the pass ends at the 'to coda' sign; when that sign
    # sits inside a numbered ending, that is the ending the pass takes.
    coda_ending = None
    if to_coda is not None:
        for k in range(to_coda, -1, -1):
            if bars[k].ending is not None:
                coda_ending = bars[k].ending
                break
            if k < to_coda and (bars[k].repeat_end or bars[k].section):
                break

    repeat_start, passes, times = 0, 1, 2
    jumped = None                       # the directive once it has been taken
    in_coda = False                     # repeats count again inside the coda
    armed = None                        # read, waiting for the end of its section
    i, guard = 0, 0
    while i < stop_at:
        guard += 1
        if guard > 20 * n + 100:
            problems.append("form did not terminate; stopped expanding")
            break
        b = bars[i]
        if b.repeat_start and i != repeat_start:
            repeat_start, passes, times = i, 1, 2
        if b.times and (not jumped or in_coda):
            times = b.times
        if b.ending is not None:
            if not jumped or in_coda:
                # Three endings mean three passes.
                times = max(times, _last_ending(bars, i))
                if b.ending == passes + 1:
                    # Flowing out of one ending into the next: the chart left
                    # out the repeat sign that ends the first. Repeat anyway.
                    notes.append(f"ending {passes} has no repeat sign; repeated anyway")
                    passes += 1
                    i = repeat_start
                    continue
            want = passes
            if jumped and not in_coda:
                want = jumped["ending"] or _last_ending(bars, i)
                if jumped["to"] == "coda" and coda_ending in _group(bars, i):
                    want = coda_ending
            if b.ending != want and b.ending != 0:
                j = next((k for k in range(i + 1, n) if bars[k].ending == want), None)
                close = next((k for k in range(i, n) if bars[k].repeat_end), None)
                if j is None and not jumped and want == b.ending + 1 and close is not None \
                        and close + 1 < n and bars[close + 1].ending is None:
                    # The next ending is not marked: it is the bars straight
                    # after the repeat sign that closes this one.
                    notes.append(f"ending {want} is not marked; took the bars after "
                                 f"page bar {close + 1}")
                    passes, times, repeat_start = 1, 2, close + 1
                    i = close + 1
                    continue
                if j is None:
                    problems.append(f"page bar {i + 1}: no ending {want} to jump to; "
                                    f"played ending {b.ending}")
                else:
                    i = j
                    continue
        if jumped and jumped["to"] == "coda" and b.coda_before and i == to_coda:
            i, in_coda = coda_start, True
            continue
        order.append(i)
        if b.ending and (not jumped or in_coda) and _final_ending(bars, i):
            # The last ending has no repeat sign of its own: the repeat is done.
            passes, times, repeat_start = 1, 2, i + 1
        if jumped and b.fine:
            break
        if jumped and jumped["to"] == "coda" and i == to_coda and b.coda_after:
            i, in_coda = coda_start, True
            continue
        if b.repeat_end and (not jumped or in_coda):
            if passes < times:
                passes += 1
                i = repeat_start
                continue
            passes, times, repeat_start = 1, 2, i + 1
        if b.directive and not jumped:
            armed = b.directive
        # Staff text sits under whichever cell had room for it, often a bar
        # early, so a D.C./D.S. is taken where its section ends: at the next
        # double, repeat or final bar line, or a new section.
        nxt = bars[i + 1] if i + 1 < n else None
        boundary = (b.final or b.double_end or b.repeat_end or nxt is None or i + 1 >= stop_at
                    or nxt.section is not None or nxt.repeat_start)
        if armed and boundary:
            jumped, armed = armed, None
            if jumped["from"] == "S":
                segno = next((k for k in range(n) if bars[k].segno), None)
                if segno is None:
                    problems.append("D.S. with no segno; went to the top")
                    segno = 0
                i = segno
            else:
                i = 0
            if jumped["to"] == "coda" and coda_start is None:
                problems.append(f"{jumped['text']!r} but no coda sign pair")
            if jumped["to"] == "fine" and not any(x.fine for x in bars):
                problems.append(f"{jumped['text']!r} but no Fine")
            continue
        i += 1
    return order


def _group(bars: list[Bar], i: int) -> list[int]:
    """Ending numbers of the group that the ending at bar i belongs to.

    A group runs on until the next start-repeat or a fresh first ending, and
    may span a whole section: a second ending can hold the bridge.
    """
    numbers = [bars[i].ending or 1]
    for k in range(i + 1, len(bars)):
        if bars[k].repeat_start or bars[k].ending == 1:
            break
        if bars[k].ending:
            numbers.append(bars[k].ending)
    return numbers


def _final_ending(bars: list[Bar], i: int) -> bool:
    """True when the ending starting at bar i is the last pass: no higher
    ending follows it and no repeat sign closes it."""
    if max(_group(bars, i)) > (bars[i].ending or 1):
        return False
    for k in range(i, len(bars)):
        if k > i and (bars[k].ending is not None or bars[k].repeat_start or bars[k].section):
            break
        if bars[k].repeat_end:
            return False
    return True


def _last_ending(bars: list[Bar], i: int) -> int:
    """The highest ending number in the group that bar i belongs to."""
    return max(_group(bars, i))


# ------------------------------------------------------------ songs and links

KEY_NAMES = {"C", "C#", "Db", "D", "D#", "Eb", "E", "F", "F#", "Gb", "G", "G#",
             "Ab", "A", "A#", "Bb", "B", "Cb"}


def jazzlab_key(key: str) -> str:
    """iReal "G-" -> "g"; Jazz Lab writes minor keys lowercase."""
    key = key.strip()
    if key.endswith("-") and key[:-1] in KEY_NAMES:
        return key[:-1].lower()
    return key if key in KEY_NAMES else key


def tidy_title(title: str) -> str:
    """"Gentle Rain, The" -> "The Gentle Rain", the way iReal files titles."""
    m = re.match(r"^(.*), (The|A|An)$", title.strip())
    return f"{m.group(2)} {m.group(1)}" if m else title.strip()


def tidy_composer(composer: str) -> str:
    """iReal stores "Last First"; two plain words are turned round."""
    parts = composer.split()
    if len(parts) == 2 and all(p.isalpha() for p in parts):
        return f"{parts[1]} {parts[0]}"
    return composer.strip()


def _fields(song: str, old: bool) -> dict:
    f = song.split("=")
    if old:
        # Title=Composer=Style=Key=n=Music (key and "n" are sometimes swapped)
        if len(f) < 6:
            raise ValueError(f"irealbook song has {len(f)} fields, wants 6")
        key, n = f[3], f[4]
        if key == "n":
            key = n
        return {"title": f[0], "composer": f[1], "style": f[2], "key": key,
                "transpose": None, "music": "=".join(f[5:]), "groove": "",
                "bpm": 0, "repeats": 0}
    if len(f) != 10:
        raise ValueError(f"irealb song has {len(f)} fields, wants 10")
    if not f[6].strip():
        raise ValueError("the chart is empty (no chord string)")
    if not f[6].startswith(PREFIX):
        raise ValueError("music field lacks the 1r34LbKcu7 prefix")

    def num(s: str) -> int:
        return int(s) if s.strip().lstrip("-").isdigit() else 0
    return {"title": f[0], "composer": f[1], "style": f[3], "key": f[4],
            "transpose": f[5] or None, "music": unscramble(f[6]), "groove": f[7],
            "bpm": num(f[8]), "repeats": num(f[9])}


def split_playlist(link: str) -> tuple[str | None, list[tuple[str, bool]]]:
    """A link -> (playlist name, [(raw song, old format?)])."""
    link = html.unescape(link.strip())
    m = re.match(r"irealb(ook)?://", link)
    if not m:
        raise ValueError("not an irealb:// or irealbook:// link")
    old = bool(m.group(1))
    body = urllib.parse.unquote(link[m.end():])
    parts = body.split("===")
    if len(parts) > 1:
        return parts[-1], [(p, old) for p in parts[:-1]]
    if old:
        # Old playlists are runs of six fields with the name left over.
        f = body.split("=")
        if len(f) > 7:
            songs = ["=".join(f[k:k + 6]) for k in range(0, len(f) - 5, 6)]
            leftover = f[len(songs) * 6:]
            return ("=".join(leftover) or None), [(s, True) for s in songs]
    return None, [(body, old)]


def song_from_fields(fields: dict, playlist: str | None = None) -> dict:
    """One song, in the shape of the Library's charts, plus its import report."""
    problems: list[str] = []
    notes: list[str] = []
    reduced: dict[str, int] = {}
    tokens, tok_problems = tokenize(fields["music"])
    problems += tok_problems
    bars = page_bars(tokens, problems, notes)
    resolve_repeat_signs(bars, problems)
    time_bars(bars, problems, reduced)
    order = expand(bars, problems, notes)

    held = sum(1 for b in bars if b.held and b.repeat_sign == 0)
    if held:
        notes.append(f"{held} page bar(s) hold no chord of their own; the chord before is held")
    for b in bars:
        for t in b.texts:
            notes.append(f"page bar {b.index + 1} text: {t!r}")
    meters = []
    chords: list[dict] = []
    sections: list[dict] = []
    beat = 0.0
    for idx in order:
        b = bars[idx]
        if b.section:
            sections.append({"beat": _num(beat), "label": b.section})
        meter = f"{b.meter[0]}/{b.meter[1]}"
        if not meters or meters[-1]["meter"] != meter:
            meters.append({"beat": _num(beat), "meter": meter})
        for c in b.chords:
            start = beat + c["at"]
            last = chords[-1] if chords else None
            # A chord written again (or repeated by x) is one held chord, the
            # way the builder counts it - but a section
            # always starts on a chord of its own.
            if (last and last["symbol"] == c["symbol"] and c["at"] == 0 and b.section is None) \
                    or (last and last["symbol"] == c["symbol"] and c["at"] > 0):
                last["beats"] = _num(last["beats"] + c["beats"])
                continue
            chords.append({
                "beat": _num(start), "beats": _num(c["beats"]), "symbol": c["symbol"],
                "root": c["root"], "quality": c["quality"], "bass": c["bass"],
                "written": c["written"], "alternate": c.get("alt"),
                # Analysis fields an import cannot carry: left empty rather
                # than invented. The analyser fills them.
                "scale": None, "function": "", "inversion": None,
                "ending": b.ending, "key": None,
            })
        beat += (b.meter[0] * 4 / b.meter[1])

    key = jazzlab_key(fields["key"])
    for c in chords:
        c["key"] = key
    if any(m["meter"].split("/")[1] != "4" for m in meters) or len(meters) > 1:
        notes.append("meter is " + ", ".join(f"{m['meter']} from beat {m['beat']}" for m in meters)
                     + "; the builder plays one meter and reads its top number as beats")
    if fields.get("transpose"):
        notes.append(f"iReal had this chart set to play transposed ({fields['transpose']}); "
                     f"imported in its written key")
    if not chords:
        problems.append("no chords found")

    title = tidy_title(fields["title"])
    uid = "ireal-" + hashlib.sha1((fields["title"] + fields["music"]).encode()).hexdigest()[:12]
    # Page bars as [symbol, beat within the bar, as written], for checking.
    printed = [[[c["symbol"], _num(c["at"]), c["written"]] for c in b.chords] for b in bars]
    return {
        "uid": uid, "title": title, "composer": tidy_composer(fields["composer"]),
        "meter": meters[0]["meter"] if meters else "4/4", "sections": sections,
        "modulations": [], "source": "iReal Pro" + (f": {playlist}" if playlist else ""),
        "key": key, "tempo": fields["bpm"] if 40 <= fields["bpm"] <= 320 else 120,
        "bars": len(order), "volume": None, "page": None, "chords": chords,
        "confidence": None, "checked": None, "wrong": None,
        "ireal": {
            "title": fields["title"], "composer": fields["composer"],
            "style": fields["style"], "key": fields["key"], "groove": fields["groove"],
            "bpm": fields["bpm"], "repeats": fields["repeats"],
            "transpose": fields["transpose"], "music": fields["music"],
            "meters": meters, "page_bars": printed,
            "page_endings": [b.ending for b in bars],
            "form": [i + 1 for i in order],
        },
        "import_report": {"problems": list(dict.fromkeys(problems)),
                          "notes": list(dict.fromkeys(notes)), "reduced": reduced},
    }


def _num(x: float):
    return int(x) if float(x).is_integer() else round(x, 4)


def find_links(text: str) -> list[str]:
    """Every iReal link in a pasted string, a .txt or an exported .html."""
    text = html.unescape(text.strip())
    if text.startswith("irealb"):
        # Pasted links: one per line, and an unencoded irealbook:// link may
        # hold spaces, so the whole line is the link.
        return [line.strip() for line in text.splitlines() if line.strip().startswith("irealb")]
    return SCHEME.findall(text)


def read_charts(text: str) -> dict:
    """The function an endpoint calls: links, a playlist, or a whole file.

    Returns {"playlists": [names], "songs": [song...], "failed": [{title, error}]}.
    A song that cannot be read at all is listed under "failed" with the reason;
    one that reads with problems carries them in its own import_report.
    """
    out = {"playlists": [], "songs": [], "failed": []}
    links = find_links(text)
    if not links:
        out["failed"].append({"title": None, "error": "no irealb:// or irealbook:// link found"})
        return out
    for link in links:
        try:
            name, raw_songs = split_playlist(link)
        except ValueError as err:
            out["failed"].append({"title": None, "error": str(err)})
            continue
        if name:
            out["playlists"].append(name)
        for raw, old in raw_songs:
            title = raw.split("=", 1)[0]
            try:
                out["songs"].append(song_from_fields(_fields(raw, old), name))
            except (ValueError, IndexError) as err:
                out["failed"].append({"title": title, "error": str(err)})
    return out


def summary(song: dict) -> str:
    """A few lines a person can check against the chart in iReal."""
    rep = song["import_report"]
    lines = [f"{song['title']} - {song['composer']}  ({song['key']}, {song['meter']}, "
             f"{song['bars']} bars, {len(song['chords'])} chords)"]
    form = " ".join(s["label"] for s in song["sections"])
    if form:
        lines.append(f"  form: {form}")
    if rep["reduced"]:
        lines.append("  voiced as: " + ", ".join(f"{k} x{v}" for k, v in sorted(rep["reduced"].items())))
    for p in rep["problems"]:
        lines.append(f"  PROBLEM: {p}")
    for n in rep["notes"]:
        lines.append(f"  note: {n}")
    return "\n".join(lines)


def safe_name(title: str) -> str:
    return re.sub(r"[^A-Za-z0-9]+", "_", title).strip("_") or "untitled"


def save_songs(songs: list[dict], folder) -> list:
    """Write each song to <folder>/<Title>.json in Jazz Lab's song shape.

    One file per tune, so an endpoint can list, load or delete them one at a
    time. A title already taken by a different chart gets a numbered name
    rather than overwriting it; re-importing the same chart replaces itself.
    """
    import json
    from pathlib import Path
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    written = []
    for song in songs:
        base = safe_name(song["title"])
        path, n = folder / f"{base}.json", 1
        while path.exists() and json.loads(path.read_text()).get("uid") != song["uid"]:
            n += 1
            path = folder / f"{base}_{n}.json"
        path.write_text(json.dumps(song, indent=1, ensure_ascii=False))
        written.append(path)
    return written
