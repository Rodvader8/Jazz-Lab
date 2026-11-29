"""Chord-grid charts as text (a PDF with a real text layer, or plain text) -> Jazz Lab songs.

Reads charts laid out as bars:

    Autumn Leaves                      Key: Gm   Tempo: 120   4/4
    Joseph Kosma
    A  |: Cm7 | F7 | Bbmaj7 | Ebmaj7 |
       | Am7b5 | D7b9 | Gm7 | % :|
    B  | Am7b5 | D7b9 | Gm | % |

Each bar is turned into an iReal Pro token string and handed to `ireal.song_from_fields`,
so repeats, numbered endings, beat timing and chord-quality mapping are the importer's
own, and a chart read here plays, transposes and analyses like any other import.

What is understood: `|` `||` `|:` `:|` `|]` barlines, `[1.` `1.` `2.` endings, `%` for
"repeat the last bar", section labels (A, B, Intro, Verse, Bridge...), `N.C.`, slash
chords, and the usual ways of printing a chord (`Dm7`, `D-7`, `Dmin7`, `C△7`, `Bø`, `C°7`).
What is not: a page whose barlines are drawn rather than typed (a scanned fake-book page),
handwriting, and charts of chords over lyrics with no bars. Those say so rather than guess.
Directions like "D.S. al Coda" are noted, not followed. One chart per file.
"""
from __future__ import annotations

import re
import shutil
import subprocess
from pathlib import Path

from . import ireal


class ChartError(ValueError):
    """The text is not a chord grid, or the PDF cannot be read; the message says why."""


# ---------------------------------------------------------------- chord names

_ROOT = r"[A-G][#b]?"
_PRINTED = re.compile(rf"^(?P<root>{_ROOT})(?P<qual>[^/\s]*)(?:/(?P<bass>{_ROOT}))?$")


def chord_to_ireal(token: str) -> str | None:
    """A chord as printed on a lead sheet -> iReal Pro's spelling, or None if it is not a chord."""
    t = (token.replace("♯", "#").replace("♭", "b").replace("–", "-").replace("−", "-")
         .replace("△", "^").replace("Δ", "^").replace("∆", "^").replace("°", "o").replace("ø", "h"))
    if t.startswith("(") and t.endswith(")"):
        t = t[1:-1]
    m = _PRINTED.match(t)
    if not m:
        return None
    root, q, bass = m["root"], m["qual"], m["bass"]
    q = re.sub(r"\(([^)]*)\)", r"\1", q)                   # G7(b9) -> G7b9
    q = re.sub(r"^(?:m7b5|min7b5|mi7b5|-7b5)", "h7", q)
    q = re.sub(r"^(?:maj|Maj|MAJ|ma|Ma|MA)(?=\d|$|#|b|\^)", "^", q)
    q = re.sub(r"^M(?=\d)", "^", q)
    q = re.sub(r"^(?:min|mi|Min|MIN)", "-", q)
    q = re.sub(r"^m(?!aj)", "-", q)
    q = re.sub(r"^dim", "o", q)
    q = re.sub(r"^aug", "+", q)
    q = q.replace("h", "h") if q.startswith("h") else q
    # What is left must be something the importer's chord reader takes whole.
    candidate = root + q + (f"/{bass}" if bass else "")
    parsed = ireal.CHORD_RE.fullmatch(candidate)
    if not parsed:
        return None
    return candidate


# ------------------------------------------------------------------ the text

_BARLINE = re.compile(r"\|\|:|\|:|:\|:|:\|\||:\||\|\]|\|\||\|")
_ENDING = re.compile(r"^\s*\[?\s*([1-9])(?:\.|st|nd|rd|\)|\])\s*")
_SECTION_WORD = {"intro": "i", "verse": "V", "chorus": "A", "bridge": "B", "head": "A",
                 "coda": None, "tag": None, "solo": "A", "ending": None, "outro": None}
_LABEL = re.compile(r"^\s*(?:\[([A-Z])\]|([A-Z])(?::|\)|\s{2,}(?=\||:))|(?i:(Intro|Verse|Chorus|Bridge|Head|Coda|Tag|Solo|Ending|Outro))\s*:?\s*)(?=\s*(?:\||$))")
def _label_of(m: re.Match) -> str:
    return next(g for g in m.groups() if g)


_METER = re.compile(r"\b(\d{1,2})\s*/\s*(\d{1,2})\b")
_KEY = re.compile(r"\bkey(?:\s+of)?\s*[:=\-]?\s*([A-G][#b♯♭]?)\s*(m(?:in(?:or)?)?|-)?(?![A-Za-z])", re.I)
_TEMPO = re.compile(r"(?:tempo\s*[:=]?\s*|[♩♪]\s*=\s*|\bq\s*=\s*|\bbpm\s*[:=]?\s*)(\d{2,3})|(\d{2,3})\s*bpm", re.I)
_COMPOSER = re.compile(r"^\s*(?:composer|music|by|words and music|written by)\s*[:\-]?\s*(.+)$", re.I)

_DIRECTION = re.compile(r"\b(?:D\.?\s?[CS]\.?(?:\s+al\s+\w+(?:\s+\w+)?)?|To\s+Coda|Fine|Segno)\b\.?", re.I)
_NORMALISE = {"‖": "||", "𝄆": "|:", "𝄇": ":|", "│": "|", "┃": "|", "｜": "|"}


def _normalise(text: str) -> str:
    for a, b in _NORMALISE.items():
        text = text.replace(a, b)
    return text.replace("\f", "\n").replace("\t", "    ")


def _is_grid_line(line: str) -> bool:
    if "|" not in line:
        return False
    return any(chord_to_ireal(w) for w in re.split(r"[\s|:,]+", line) if w) or "%" in line


def read_pdf_text(path: str | Path) -> str:
    """The PDF's text layer, laid out the way it is printed. Needs poppler's pdftotext."""
    exe = shutil.which("pdftotext")
    if not exe:
        raise ChartError("reading a PDF needs pdftotext (sudo apt install poppler-utils)")
    run = subprocess.run([exe, "-layout", str(path), "-"], capture_output=True, text=True)
    if run.returncode != 0:
        raise ChartError(f"pdftotext could not read that file: {run.stderr.strip()[:200]}")
    if not run.stdout.strip():
        raise ChartError("that PDF has no text layer (it is a scan or a drawing); "
                         "the text reader can't read it")
    return run.stdout


def _bars(line: str) -> tuple[str | None, list[tuple[str, str]]]:
    """One grid line -> (section label or None, [(barline before, bar text)]).
    The last pair's text is empty when the line ends on a barline."""
    label = None
    lab = _LABEL.match(line)
    if lab:
        label, line = _label_of(lab), line[lab.end():]
    parts, pos, prev = [], 0, ""
    for m in _BARLINE.finditer(line):
        text = line[pos:m.start()]
        if text.strip() or parts:
            parts.append((prev, text))
        pos, prev = m.end(), m.group()
    tail = line[pos:]
    if tail.strip():
        parts.append((prev, tail))
    else:
        parts.append((prev, ""))
    return label, parts


_OPEN = {"|:": "{", "||:": "{", ":|": "}", ":||": "}", ":|:": "}{"}
_DELIMS = "|{}[]"


def _header(lines: list[str]) -> dict:
    """Title, composer, key, tempo and meter from the lines above the first bar.
    Wide gaps separate the items on a line ("Autumn Leaves     Key: Gm   Tempo: 120")."""
    h = {"title": "", "composer": "", "key": None, "bpm": 0, "meter": "T44", "style": ""}
    meters = {f"T{a}{b}" for a, b in ireal.METERS.values()}
    for line in lines:
        for seg in re.split(r"\s{2,}", line.strip()):
            km, tm, mm, cm = _KEY.search(seg), _TEMPO.search(seg), _METER.fullmatch(seg.strip()), _COMPOSER.match(seg)
            if km and not h["key"]:
                h["key"] = km.group(1).replace("♯", "#").replace("♭", "b") + ("-" if km.group(2) else "")
            elif tm and not h["bpm"]:
                h["bpm"] = int(tm.group(1) or tm.group(2))
            elif mm and f"T{mm.group(1)}{mm.group(2)}" in meters:
                h["meter"] = f"T{mm.group(1)}{mm.group(2)}"
            elif cm and not h["composer"]:
                h["composer"] = cm.group(1).strip()
            elif km or tm or mm or not seg.strip():
                continue
            elif not h["title"]:
                h["title"] = seg.strip()
            elif not h["composer"]:
                h["composer"] = seg.strip()
            elif not h["style"]:
                h["style"] = seg.strip()
    return h


def parse_text(text: str, source: str = "chart") -> dict:
    """Chord-grid text -> a Jazz Lab song (same shape as an iReal import)."""
    lines = [ln.rstrip() for ln in _normalise(text).splitlines()]
    first = next((i for i, ln in enumerate(lines) if _is_grid_line(ln)), None)
    if first is None:
        raise ChartError("no chord grid found: this reader wants bars written as | Dm7 | G7 | Cmaj7 |")

    notes: list[str] = []
    problems: list[str] = []
    head = _header([ln.strip() for ln in lines[:first] if ln.strip()])
    title = head["title"] or Path(source).stem.replace("_", " ")
    if not head["title"]:
        notes.append("no title found above the chart; named after the file")

    out: list[str] = []

    def emit(delim: str, body: str = "") -> None:
        # "|" is only needed between two bars; after { } or another | there is already one.
        if delim == "|" and (not out or out[-1][-1:] in _DELIMS):
            delim = ""
        out.append(delim + body)

    bar_no = 0
    last_chord = ""
    pending: str | None = None
    for ln_no, line in enumerate(lines[first:], start=first + 1):
        if not _is_grid_line(line):
            stripped = line.strip()
            lab = _LABEL.match(stripped) if stripped else None
            if lab and not stripped[lab.end():].strip():
                pending = _label_of(lab)
            elif re.search(r"\b(D\.?\s?[CS]\.?|Coda|Fine|segno)\b", stripped, re.I):
                notes.append(f"direction not followed: {stripped!r}")
            continue
        for d in _DIRECTION.findall(line):
            notes.append(f"direction not followed: {d.strip()!r}")
        line = _DIRECTION.sub(" ", line)
        label, parts = _bars(line)
        label, pending = label or pending, None
        for barline, bar in parts:
            if not bar.strip():
                if barline in (":|", ":||"):           # a repeat that ends the line closes the last bar
                    emit("}")
                continue
            ending = _ENDING.match(bar)
            ending_tok = f"N{ending.group(1)}" if ending else ""
            cells = _cells(ending and bar[ending.end():] or bar, bar_no + 1, notes)
            if not cells:
                problems.append(f"line {ln_no}: a bar with no readable chord: {bar.strip()!r}")
                continue
            last_chord = next((c for c in reversed(cells) if c not in ("x", "n")), last_chord)
            tag = ""
            if label is not None:
                code = label.upper() if len(label) == 1 else _SECTION_WORD.get(label.lower())
                if code:
                    tag = f"*{code}"
                else:
                    notes.append(f"section label {label!r} has no iReal equivalent; left out")
                label = None
            emit(_OPEN.get(barline, "|"), tag + ending_tok + "".join(c + " " for c in cells))   # a chord and its space are two cells
            bar_no += 1
    if not bar_no:
        raise ChartError("found grid lines but no readable bars")
    music = head["meter"] + "".join(out) + " Z"

    key = head["key"]
    if not key:
        # Not printed: the last chord is the best available guess (tunes usually end on
        # the tonic), and it is reported. The analyser finds the key areas from the chords anyway.
        m = re.match(r"([A-G][#b]?)(-?)", last_chord)
        key = m.group(1) + m.group(2)
        notes.append(f"no key printed on the chart; {key} taken from the last chord")
    song = ireal.song_from_fields({"title": title, "composer": head["composer"], "style": "", "key": key,
                                   "transpose": None, "music": music, "groove": "",
                                   "bpm": head["bpm"], "repeats": 0})
    song["source"] = f"PDF chart: {Path(source).name}"
    if head["composer"]:                       # printed as read; the importer assumes iReal's "Last First"
        song["composer"] = song["ireal"]["composer"] = head["composer"]
    rep = song["import_report"]
    rep["problems"] = list(dict.fromkeys(problems + rep["problems"]))
    rep["notes"] = list(dict.fromkeys(notes + rep["notes"]))
    return song


def _cells(body: str, bar_no: int, notes: list[str]) -> list[str]:
    cells: list[str] = []
    for w in re.split(r"[\s,]+", body.strip()):
        if not w or set(w) <= {".", "-", "_", "/"}:
            if w and set(w) == {"/"} and not cells:
                cells.append("x")                      # a bar of slashes: play the last bar again
            continue
        if w in ("%", "%%"):
            cells.append("x")
        elif re.fullmatch(r"N\.?C\.?", w, re.I):
            cells.append("n")
        elif chord_to_ireal(w):
            cells.append(chord_to_ireal(w))
        else:
            notes.append(f"bar {bar_no}: ignored text {w!r}")
    return cells


def read_pdf(path: str | Path) -> dict:
    return parse_text(read_pdf_text(path), source=str(path))
