"""Jazz Lab: pick a standard, read the changes, play along.

The sound comes from jazz-lab-player, a headless build of Pengo's engine that
this server runs as a subprocess and talks to over stdin. One command per line,
one JSON line back, so there is no port to manage and the player dies with this
process.

Deliberately small, and the front end is a single page with no build step -
packaging is what kills tools like this, not missing features.

Start it with ./jazz-lab, then open the address it prints.
"""

from __future__ import annotations

from collections import Counter
import base64
import hashlib
import json
import re
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

from fastapi import Body, FastAPI, HTTPException, Request
from fastapi.responses import FileResponse, JSONResponse
from fastapi.staticfiles import StaticFiles

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from jazzlab.transpose import KEYS, transpose  # noqa: E402
from jazzlab.scales import TUNINGS, keyboard, neck  # noqa: E402
from jazzlab import analyse as analysis, gp5, harmony as H, ireal, midifile, pdfchart, scorefile  # noqa: E402

# The style engine is optional: a checkout without one has no style picker and
# plays the built-in comping.
sys.path.insert(0, str(ROOT / "tools"))
try:
    from style_engine import realise as R  # noqa: E402
except Exception:  # noqa: BLE001 - absent or broken: the built-in comping still works
    R = None
PICKER = ROOT / "data" / "styles" / "picker.json"
# Display names for the styles, shown in the menu. The style's file name stays the
# ID everywhere else, so a missing or partial file just shows the file names.
STYLE_NAMES = ROOT / "data" / "styles" / "style_names.json"
import import_instrument  # noqa: E402

# The Library: one JSON file of charts per collection in data/collections/.
# Imported charts sit with the default collection.
COLLECTIONS = ROOT / "data" / "collections"
DEFAULT_COLLECTION = "starter"


def collection_names() -> list[str]:
    names = sorted(p.stem for p in COLLECTIONS.glob("*.json"))
    return sorted(names, key=lambda n: n != DEFAULT_COLLECTION)
PROJECTS = ROOT / "projects"
INSTRUMENTS = ROOT / "instruments"
BUILD = ROOT / "tools" / "build_project.py"

# Device order in a generated project, which is also the mixer channel order.
# The built-in comping has these three; a style project can have up to eight
# (the mixer's channels), and the player reports the real list after each load.
PARTS = ["Piano", "Bass", "Drums"]


def role_of(name: str) -> str:
    """What a part is for, from its name: piano, guitar, strings, bass or drums."""
    n = name.lower()
    for role, words in (("drums", ("drum",)), ("bass", ("bass",)), ("strings", ("string",)),
                        ("guitar", ("guitar",)), ("piano", ("piano", "rhodes", "keys"))):
        if any(w in n for w in words):
            return role
    return "other"


def player_binary() -> Path:
    """Prefer the release build; fall back to debug so a dev tree still runs."""
    for profile in ("release", "debug"):
        candidate = ROOT / "player" / "target" / profile / "jazz-lab-player"
        if candidate.exists():
            return candidate
    raise RuntimeError("jazz-lab-player is not built - run cargo build --release in player/")


MAX_UPLOAD = 20 * 1024 * 1024        # bytes, after decoding


def decoded(data: str) -> bytes:
    """A base64 upload, refused before decoding if it would be over MAX_UPLOAD."""
    if len(data) > MAX_UPLOAD * 4 // 3 + 4:
        raise HTTPException(413, "that file is over 20 MB")
    return base64.b64decode(data)


def check_line(line: str) -> None:
    """The player reads one command per line, so a line break inside a value
    would start a second command. Refuse any control character outright."""
    if any(ord(c) < 32 or ord(c) == 127 for c in line):
        raise HTTPException(400, "that value has a control character in it")


NO_SOUND = ("Jazz Lab can't find a sound output. Check your speakers or headphones are "
            "connected and your computer's sound is working, then try again.")


def plain_error(error: str) -> str:
    """What the player says when it can't start, in words for the person at the screen."""
    return NO_SOUND if error.startswith("no audio device") else error


class Player:
    """One long-lived player subprocess, serialised behind a lock.

    Every command yields exactly one reply line, so a write followed by a read
    is a complete transaction. The lock is what stops two browser tabs
    interleaving their halves of two different transactions.
    """

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._proc: subprocess.Popen | None = None
        self.loaded: str | None = None
        self.parts: list[str] = list(PARTS)

    def _ensure(self) -> subprocess.Popen:
        if self._proc and self._proc.poll() is None:
            return self._proc
        self._proc = subprocess.Popen(
            [str(player_binary())],
            # Sample paths in patches and projects are relative to this.
            cwd=INSTRUMENTS,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            text=True, bufsize=1,
        )
        banner = json.loads(self._proc.stdout.readline() or "{}")
        if not banner.get("ok"):
            raise RuntimeError(plain_error(banner.get("error", "the player would not start")))
        self.loaded = None
        self.parts = list(PARTS)
        return self._proc

    def command(self, line: str) -> dict:
        check_line(line)
        with self._lock:
            proc = self._ensure()
            proc.stdin.write(line + "\n")
            proc.stdin.flush()
            reply = proc.stdout.readline()
            if not reply:
                self._proc = None
                raise RuntimeError("the player stopped responding")
            return json.loads(reply)

    def stop(self) -> None:
        with self._lock:
            if self._proc and self._proc.poll() is None:
                try:
                    self._proc.stdin.write("quit\n")
                    self._proc.stdin.flush()
                    self._proc.wait(timeout=3)
                except Exception:
                    self._proc.kill()
            self._proc = None


player = Player()
app = FastAPI(title="Jazz Lab")

LOCAL_HOSTS = {"127.0.0.1", "localhost"}
CSP = ("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; "
       "object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'")


@app.exception_handler(RuntimeError)
async def player_trouble(request: Request, err: RuntimeError):
    """The player couldn't start or stopped answering: say why, rather than a bare 500."""
    return JSONResponse({"detail": str(err)}, status_code=503)


@app.middleware("http")
async def local_only(request: Request, call_next):
    """Only this machine's own page may drive the server. The Host check stops a
    web page that points its own domain at 127.0.0.1 (DNS rebinding); the Origin
    check stops any other web page sending requests that change things."""
    host = request.headers.get("host", "").rsplit(":", 1)[0]
    if host not in LOCAL_HOSTS:
        return JSONResponse({"detail": "Jazz Lab only answers on 127.0.0.1 or localhost"}, status_code=403)
    if int(request.headers.get("content-length") or 0) > MAX_UPLOAD * 4 // 3 + 1024 * 1024:
        return JSONResponse({"detail": "that file is over 20 MB"}, status_code=413)
    if request.method not in ("GET", "HEAD", "OPTIONS"):
        origin = request.headers.get("origin")
        if origin is not None and origin not in (f"http://{h}:{request.url.port}" for h in LOCAL_HOSTS):
            return JSONResponse({"detail": "requests from other websites are refused"}, status_code=403)
        if request.headers.get("sec-fetch-site") in ("cross-site", "same-site"):
            return JSONResponse({"detail": "requests from other websites are refused"}, status_code=403)
    response = await call_next(request)
    response.headers["Content-Security-Policy"] = CSP
    response.headers["X-Content-Type-Options"] = "nosniff"
    return response
_loaded: dict[str, list[dict]] = {}
_functions: dict | None = None


IMPORTED = ROOT / "data" / "imported"
_imported: tuple[tuple, list[dict]] = ((), [])


def imported_songs() -> list[dict]:
    """Charts the user has imported (iReal Pro and the like), newest folder state wins."""
    global _imported
    files = sorted(IMPORTED.glob("*.json")) if IMPORTED.exists() else []
    stamp = tuple((f.name, f.stat().st_mtime_ns) for f in files)
    if stamp != _imported[0]:
        loaded = []
        for f in files:
            try:
                loaded.append(json.loads(f.read_text()) | {"_path": str(f)})
            except json.JSONDecodeError:
                continue
        _imported = (stamp, loaded)
    return _imported[1]


def songs(collection: str = DEFAULT_COLLECTION) -> list[dict]:
    path = COLLECTIONS / f"{collection}.json"
    if collection not in _loaded:
        if path.exists():
            _loaded[collection] = json.loads(path.read_text())
        elif collection == DEFAULT_COLLECTION:
            _loaded[collection] = []           # no starter tunes yet: imports only
        else:
            raise HTTPException(400, f"no collection called {collection!r}")
    loaded = _loaded[collection]
    return loaded + imported_songs() if collection == DEFAULT_COLLECTION else loaded


def song_source(song: dict) -> str:
    """Where a chart came from, for the tune list ("iReal Pro: Jazz 1460", ...)."""
    return song.get("source") or song.get("source_book") or ""


def functions() -> dict:
    global _functions
    if _functions is None:
        _functions = json.loads((ROOT / "data" / "functions.json").read_text())
    return _functions


def find(title: str, collection: str = DEFAULT_COLLECTION) -> dict:
    for song in songs(collection):
        if song["title"].lower() == title.lower():
            return song
    raise HTTPException(404, f"no tune called {title!r} in the {collection} collection")


def stale(project: Path, extra: tuple[Path, ...] = ()) -> bool:
    """A cached project older than what it was built from is rebuilt.

    A project bakes in its instrument patches and the comping rules, so one
    built before either changed would keep playing the old sound. That is how a
    fixed instrument could have gone on sounding wrong from the cache.
    """
    sources = [BUILD, *extra, *INSTRUMENTS.glob("*/*.orpt"), *INSTRUMENTS.glob("*/*.orkit")]
    return project.stat().st_mtime < max(p.stat().st_mtime for p in sources)


def project_path(title: str, collection: str = DEFAULT_COLLECTION, key: str = "") -> Path:
    safe = "".join(c if c.isalnum() else "_" for c in title).strip("_")
    while "__" in safe:
        safe = safe.replace("__", "_")
    if collection != DEFAULT_COLLECTION:
        safe += "_" + "".join(c for c in collection if c.isalnum())
    if key:
        safe += "_in_" + "".join(c for c in key if c.isalnum())
    return PROJECTS / f"{safe}.orsn"


@app.get("/api/tunes")
def tunes(q: str = "", collection: str = DEFAULT_COLLECTION, limit: int = 60) -> dict:
    query = q.strip().lower()
    hits = [
        {"title": s["title"], "composer": s["composer"], "key": s["key"],
         "bars": s["bars"], "from": song_source(s), "chords": len(s["chords"]),
         "ready": project_path(s["title"], collection).exists(),
         "source": "imported" if s.get("_path") else "library"}
        for s in songs(collection)
        if not query or query in s["title"].lower() or query in s["composer"].lower()
    ]
    hits.sort(key=lambda h: (not h["ready"], h["title"]))
    return {"total": len(hits), "tunes": hits[:limit], "keys": KEYS}


@app.get("/api/collections")
def collections() -> dict:
    """The Library's collections; the page shows a switch only when there are two or more."""
    return {"collections": collection_names() or [DEFAULT_COLLECTION], "default": DEFAULT_COLLECTION}


def how_different(title: str, collection: str) -> dict | None:
    """How much another collection's version of the same tune changes, chord for chord.

    Worth stating outright: two versions can differ by only a few chords, so
    flipping the switch can sound like nothing happened.
    """
    others = [n for n in collection_names() if n != collection]
    if not others:
        return None
    try:
        mine, theirs = find(title, collection), find(title, others[0])
    except HTTPException:
        return None
    # Compare by beat rather than index: another version often adds chords.
    a = {c["beat"]: c["symbol"] for c in mine["chords"]}
    b = {c["beat"]: c["symbol"] for c in theirs["chords"]}
    beats = a.keys() | b.keys()
    changed = sum(1 for beat in beats if a.get(beat) != b.get(beat))
    return {"changed": changed, "of": len(beats),
            "share": round(changed / max(1, len(beats)), 3)}


@app.get("/api/harmony/{title}")
def harmony_for(title: str, collection: str = DEFAULT_COLLECTION, key: str = "", strength: int = 0,
                seed: int = 1) -> dict:
    """Every substitution the rules offer for this tune, in this key, and the ones a preset
    of `strength` (1 light, 2 medium, 3 heavy) would pick with `seed`."""
    song = find(title, collection)
    if key and key != song["key"]:
        song = transpose(song, key, functions())
    beats = int((song.get("meter") or "4/4").split("/")[0])
    opts = H.options(song)
    picked = {o["id"] for o in H.choose(opts, strength, song["bars"], beats, seed)} if strength else set()
    rows = [{"id": o["id"], "rule": o["rule"], "name": o["name"], "strength": o["strength"],
             "bar": int(o["beat"] // beats) + 1, "beat": o["beat"], "end": o["end"],
             "was": o["was"], "now": o["now"],
             "text": o["text"], "picked": o["id"] in picked} for o in opts]
    return {"title": song["title"], "count": len(rows), "options": rows,
            "rules": {k: {"name": v[0], "strength": v[1]} for k, v in H.RULES.items()}}


@app.get("/api/altscales")
def alt_scales(root: str, quality: str, key: str = "", limit: int = 12) -> dict:
    """Every scale that can be played over a chord, the usual choices first."""
    model = analysis_model()
    prior = Counter(((model or {}).get("scale_by_quality") or {}).get(quality, {}))
    try:
        found = H.alternates(root, quality, key or None, prior or None, limit)
    except KeyError as err:
        raise HTTPException(400, f"unknown chord {root}{quality}") from err
    return {"chord": root + quality, "scales": found}


@app.post("/api/import")
def import_charts(payload: dict = Body(...)) -> dict:
    """Read iReal Pro links (irealb://, irealbook://, a playlist, or an exported page)
    from `text`, analyse each chart (key areas, function, chord-scale) and add it.

    A chart with the title of a Library tune is kept as "TITLE (iReal)", so it never
    hides the Library's version.
    """
    text = (payload.get("text") or "").strip()
    if not text:
        raise HTTPException(400, "paste an iReal Pro link, or choose a file")
    read = ireal.read_charts(text)
    return {"imported": add_imported(read["songs"]), "failed": read.get("failed", [])}


def add_imported(songs_read: list[dict], tag: str = "iReal") -> list[dict]:
    """Analyse charts read from any source, name them clear of the Library's tunes, save them."""
    model = analysis.load_model()
    taken = {s["title"].lower() for s in songs(DEFAULT_COLLECTION) if not s.get("_path")}
    mine = {s["title"].lower(): s["uid"] for s in imported_songs()}
    done, to_save = [], []
    for song in songs_read:
        title = song["title"]
        if title.lower() in taken:
            title = f"{title} ({tag})"
        n = 1
        while title.lower() in mine and mine[title.lower()] != song["uid"]:
            n += 1
            title = f"{song['title']} ({n})"
        song = song | {"title": title}
        if song["chords"]:                         # the trained analyser if there is one, else the rules
            song = analysis.analyse(song, model)
        mine[title.lower()] = song["uid"]
        to_save.append(song)
        report = song.get("import_report", {})
        done.append({"title": title, "key": song["key"], "bars": song["bars"],
                     "chords": len(song["chords"]), "analysed": "analysis" in song,
                     "problems": report.get("problems", []), "reduced": report.get("reduced", {})})
    ireal.save_songs(to_save, IMPORTED)
    return done


@app.post("/api/import/pdf")
def import_pdf_chart(payload: dict = Body(...)) -> dict:
    """A chord-grid chart as a PDF with a text layer (base64 in `data`) or as plain text in `text`."""
    try:
        if payload.get("data"):
            with tempfile.TemporaryDirectory() as tmp:
                path = Path(tmp) / (Path(payload.get("name") or "chart.pdf").name or "chart.pdf")
                path.write_bytes(decoded(payload["data"]))
                song = pdfchart.read_pdf(path)
        elif (payload.get("text") or "").strip():
            song = pdfchart.parse_text(payload["text"], payload.get("name") or "pasted chart")
        else:
            raise HTTPException(400, "choose a PDF, or paste the chart")
    except pdfchart.ChartError as err:
        raise HTTPException(400, str(err)) from err
    return {"imported": add_imported([song], "PDF"), "failed": []}


@app.post("/api/import/score")
def import_score_file(payload: dict = Body(...)) -> dict:
    """A MusicXML, MIDI or Guitar Pro 3-5 file (base64 in `data`, its name in `name`)."""
    if not payload.get("data"):
        raise HTTPException(400, "choose a MusicXML, MIDI or Guitar Pro file")
    name = Path(payload.get("name") or "score").name
    try:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / name
            path.write_bytes(decoded(payload["data"]))
            song = scorefile.read_file(path)
    except scorefile.ScoreError as err:
        raise HTTPException(400, str(err)) from err
    return {"imported": add_imported([song], "score"), "failed": []}


@app.delete("/api/import/{title}")
def remove_import(title: str) -> dict:
    """Remove an imported chart. Library tunes cannot be removed."""
    for f in IMPORTED.glob("*.json") if IMPORTED.exists() else []:
        song = json.loads(f.read_text())
        if song["title"].lower() == title.lower() and song.get("ireal"):
            f.unlink()
            return {"ok": True, "removed": song["title"]}
    raise HTTPException(404, f"no imported chart called {title!r}")


@app.post("/api/import/instrument")
def import_instrument_folder(payload: dict = Body(...)) -> dict:
    """Turn a folder of note-named WAVs on this machine into a Multi Sampler patch."""
    folder = (payload.get("folder") or "").strip()
    if not folder:
        raise HTTPException(400, "type the path of a folder of WAVs")
    try:
        return import_instrument.import_folder(folder, (payload.get("name") or "").strip() or None)
    except import_instrument.InstrumentError as err:
        raise HTTPException(400, str(err)) from err


@app.get("/api/chart/{title}")
def chart(title: str, collection: str = DEFAULT_COLLECTION, key: str = "", harmony: str = "",
          hseed: int = 1, subs: str = "") -> dict:
    song = find(title, collection)
    written_in = song["key"]
    if key and key != written_in:
        song = transpose(song, key, functions())
    song, _ = harmonised(song, harmony, hseed, subs)
    meter = song.get("meter")
    beats_per_bar = int(meter.split("/")[0]) if meter else (
        3 if song["bars"] and round(
            (song["chords"][-1]["beat"] + song["chords"][-1]["beats"]) / song["bars"]) == 3 else 4)
    last = song["chords"][-1]
    total = last["beat"] + last["beats"]

    # Turn the rehearsal letters into spans, so a section can be looped rather
    # than its bar numbers read off and typed in.
    marks = song.get("sections") or []
    sections = []
    for i, mark in enumerate(marks):
        end = marks[i + 1]["beat"] if i + 1 < len(marks) else total
        sections.append({"label": mark["label"], "start": mark["beat"], "end": end,
                         "bar": mark["beat"] // beats_per_bar + 1, "derived": False})

    # Plenty of charts print no rehearsal letters, and one letter on its own
    # is the same thing as the whole form. Fall back to even phrases so every
    # tune can be drilled a chunk at a time, marked as worked out rather than
    # printed.
    if len(sections) < 2:
        phrase = 8 if song["bars"] >= 24 else 4
        step = phrase * beats_per_bar
        sections = []
        start = 0
        while start < total:
            end = min(start + step, total)
            first = start // beats_per_bar + 1
            last = int((end - 1) // beats_per_bar) + 1
            sections.append({"label": f"{first}-{last}", "start": start, "end": end,
                             "bar": first, "derived": True})
            start = end

    return {
        "sections": sections, "meter": meter, "total_beats": total,
        "difference": how_different(title, collection),
        "modulations": song.get("modulations") or [],
        "title": song["title"], "composer": song["composer"], "key": song["key"],
        "written_in": written_in, "collection": collection,
        "bars": song["bars"], "beats_per_bar": beats_per_bar,
        "tempo": song["tempo"], "confidence": song["confidence"],
        "chords": [
            # root and quality go out too: the fretboard needs them to work out
            # which notes are chord tones and which are the colour around them.
            {"beat": c["beat"], "beats": c["beats"], "symbol": c["symbol"],
             "scale": c["scale"], "function": c["function"], "key": c["key"],
             "root": c["root"], "quality": c["quality"], "bass": c["bass"]}
            for c in song["chords"]
        ],
    }


_functions: list | dict | None = None


def functions_table():
    global _functions
    if _functions is None:
        _functions = json.loads((ROOT / "data" / "functions.json").read_text())
    return _functions


def picker_data() -> dict:
    if R is None or not PICKER.exists():
        return {"groups": []}
    return json.loads(PICKER.read_text())


def style_entry(name: str) -> dict | None:
    for group in picker_data()["groups"]:
        for entry in group["styles"]:
            if entry["name"] == name:
                return entry | {"group": group["label"]}
    return None


def have_patch(name: str) -> bool:
    return (INSTRUMENTS / "multi_sampler" / f"{name}.orpt").exists()


# Defaults for a style project, used only where the instrument exists on this
# machine; otherwise the realiser's own built-in choices stand.
STYLE_DEFAULTS: dict[str, str] = {}      # filled in once the Shared version's instruments land


HARMONY_PRESETS = {"light": 1, "medium": 2, "heavy": 3}
_model = None


def analysis_model() -> dict | None:
    global _model
    if _model is None:
        _model = analysis.load_model() or {}
    return _model or None


def harmonised(song: dict, harmony: str = "", hseed: int = 1, subs: str = "") -> tuple[dict, str]:
    """`song` with substitutions or negative harmony applied, and a short token for file names.

    `subs` (a comma-separated list of option ids from /api/harmony) wins over a `harmony`
    preset. The result is re-analysed, when the analyser is installed, so every new chord
    has its function and chord-scale like any other.
    """
    model = analysis_model()
    prior = (model or {}).get("scale_by_quality")
    if subs:
        wanted = {x for x in subs.split(",") if x}
        chosen = [o for o in harmony_options(song) if o["id"] in wanted]
        out = H.apply(song, chosen)
        token = "subs" + hashlib.md5(",".join(sorted(wanted)).encode()).hexdigest()[:8]
    elif harmony in HARMONY_PRESETS:
        beats = int((song.get("meter") or "4/4").split("/")[0])
        chosen = H.choose(harmony_options(song), HARMONY_PRESETS[harmony], song["bars"], beats, hseed)
        out = H.apply(song, chosen)
        token = f"{harmony}{hseed}"
    elif harmony == "negative":
        out, token = H.negative_song(song, prior), "negative"
    else:
        return song, ""
    out = analysis.analyse(out, model, key=song.get("key")) | {
        k: out[k] for k in ("substitutions", "negative_harmony") if k in out}
    return out, token


def harmony_options(song: dict) -> list[dict]:
    return H.options(song)


def build_style_project(song: dict, collection: str, key: str, style: str, seed: int,
                        hmode: str = "", hseed: int = 1, subs: str = "",
                        choruses: int = 1, ending: bool = False) -> Path:
    """Play `song` in the style `style`, as a project.

    One chorus with no ending loops in the app; an export asks for more choruses
    and the style's ending (patterns vary from chorus to chorus)."""
    entry = style_entry(style)
    if entry is None:
        raise HTTPException(404, f"no style called {style!r}")
    slug = re.sub(r"[^A-Za-z0-9]+", "_", style).strip("_")
    played = transpose(song, key, functions_table()) if key else song
    played, token = harmonised(played, hmode, hseed, subs)
    out = PROJECTS / (f"{project_path(song['title'], collection, key).stem}__{slug}_s{seed}"
                      + (f"__{token}" if token else "")
                      + (f"__x{choruses}{'e' if ending else ''}" if choruses > 1 or ending else "")
                      + ".orsn")
    style_json = ROOT / "data" / "styles" / f"{style}.json"
    if out.exists() and not stale(out, (Path(R.__file__), style_json, Path(H.__file__))):
        return out
    try:
        chart = R.chart_from_jazzlab(played)
        gm_kit = have_patch(entry["kit"])
        result = R.Realiser(R.load_style(style), seed=seed, gm_kit=gm_kit).realise(
            chart, choruses=choruses, ending=ending)
    except SystemExit as err:                    # the realiser's own "no such style" exit
        raise HTTPException(404, str(err)) from err
    except Exception as err:  # noqa: BLE001 - surface the reason rather than a bare 500
        raise HTTPException(500, f"could not play {song['title']} in {style}: {err}") from err
    # The tune's own tempo if the style can play it, else the style's.
    lo, hi = entry.get("tempo_min") or 40, entry.get("tempo_max") or 300
    written = played.get("tempo") or 0
    tempo = written if lo <= written <= hi else max(lo, min(hi, written or entry["tempo"]))
    patches = {part: name for part, name in STYLE_DEFAULTS.items() if have_patch(name)}
    if gm_kit:
        patches["drums"] = entry["kit"]
    PROJECTS.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(R.to_project(result, float(tempo), patches), indent=1))
    return out


@app.get("/api/styles")
def styles_list(meter: int = 0) -> dict:
    """The styles the picker offers, grouped. `meter` keeps to tunes' beats per bar."""
    groups = []
    names = json.loads(STYLE_NAMES.read_text()) if STYLE_NAMES.exists() else {}
    for group in picker_data()["groups"]:
        items = [s | {"label": names.get(s["name"], s["name"])}
                 for s in group["styles"] if not meter or s["beats_per_bar"] == meter]
        if items:
            groups.append({"label": group["label"], "styles": items})
    return {"available": bool(groups) or bool(picker_data()["groups"]), "groups": groups}


def build_harmonised_project(song: dict, collection: str, key: str, hmode: str, hseed: int, subs: str) -> Path:
    """The built-in comping over a tune with substitutions or negative harmony applied."""
    played = transpose(song, key, functions_table()) if key else song
    played, token = harmonised(played, hmode, hseed, subs)
    stem = project_path(song["title"], collection, key).stem + f"__{token}"
    PROJECTS.mkdir(parents=True, exist_ok=True)
    source, out = PROJECTS / f"{stem}.json", PROJECTS / f"{stem}.orsn"
    if not out.exists() or stale(out, (Path(H.__file__),)):
        source.write_text(json.dumps(played))
        result = subprocess.run([sys.executable, str(BUILD), played["title"], "--file", str(source), "--out", str(out)],
                                capture_output=True, text=True)
        if result.returncode != 0 or not out.exists():
            raise HTTPException(500, result.stderr.strip() or "could not build the project")
    return out


@app.post("/api/load/{title}")
def load(title: str, collection: str = DEFAULT_COLLECTION, key: str = "",
         style: str = "", seed: int = 1, harmony: str = "", hseed: int = 1, subs: str = "") -> dict:
    song = find(title, collection)
    if key and key == song["key"]:
        key = ""                       # already in that key; nothing to do
    path = project_for(song, collection, key, style, seed, harmony, hseed, subs)
    reply = player.command(f"load {path}")
    if not reply.get("ok"):
        raise HTTPException(500, reply.get("error", "the player refused the project"))
    # The parts differ from project to project: ask the player what it has.
    live = player.command("parts").get("parts", [])
    player.parts = [p["name"] for p in live] or list(PARTS)
    for index, name in enumerate(player.parts):
        patch_path = chosen.get(role_of(name))
        if patch_path:
            # Best effort: a patch that no longer fits stays as the project had it.
            player.command(f"patch {index} {patch_path}")
    player.loaded = song["title"]
    # A load resets the player's mixer and tempo to the project's.
    mixed.clear()
    mixed["tempo"] = reply.get("tempo")
    return reply | {"title": song["title"], "collection": collection, "key": key or song["key"],
                    "style": style, "seed": seed, "parts": player.parts}


def project_for(song: dict, collection: str, key: str, style: str, seed: int,
                harmony: str, hseed: int, subs: str) -> Path:
    """The project for these settings, built on demand."""
    if style:
        if R is None:
            raise HTTPException(404, "styles are not available on this machine")
        path = build_style_project(song, collection, key, style, seed, harmony, hseed, subs)
    elif harmony or subs:
        path = build_harmonised_project(song, collection, key, harmony, hseed, subs)
    else:
        path = project_path(song["title"], collection, key)
    if not style and not (harmony or subs) and (not path.exists() or stale(path)):
        # Build it on demand so every tune, collection and key is one click away,
        # not just the handful generated by hand.
        argv = [sys.executable, str(BUILD), song["title"]]
        if song.get("_path"):                      # an imported chart is not in a collection
            argv += ["--file", song["_path"]]
        if collection != DEFAULT_COLLECTION:
            argv += ["--collection", collection]
        if key:
            argv += ["--key", key]
        result = subprocess.run(argv, capture_output=True, text=True)
        if result.returncode != 0 or not path.exists():
            raise HTTPException(500, result.stderr.strip() or "could not build the project")
    return path


@app.post("/api/transport/{action}")
def transport(action: str, value: float | None = None, to: float | None = None) -> dict:
    if action in ("play", "stop"):
        line = action
    elif action == "tempo" and value is not None:
        line = f"tempo {value:g}"
        mixed["tempo"] = value
    elif action == "seek" and value is not None:
        line = f"seek {value:g}"
    elif action == "loop" and value is not None and to is not None:
        line = f"loop {value:g} {to:g}"
    elif action == "loop":
        line = "loop off"
    elif action == "click" and value is not None:
        line = f"click {'on' if value else 'off'}"
    elif action == "countin" and value is not None:
        line = f"countin {int(value)}"
    else:
        raise HTTPException(400, f"cannot do {action!r} with those arguments")
    reply = player.command(line)
    if not reply.get("ok"):
        raise HTTPException(400, reply.get("error", "the player refused that"))
    return reply


@app.post("/api/part/{index}/mute")
def mute(index: int, on: bool = True) -> dict:
    if not 0 <= index < len(player.parts):
        raise HTTPException(400, f"there are only {len(player.parts)} parts")
    reply = player.command(f"mixer {index} mute {1 if on else 0}")
    mixed.setdefault(index, {})["mute"] = on
    if not reply.get("ok"):
        raise HTTPException(400, reply.get("error", "the player refused that"))
    return {"ok": True, "part": player.parts[index], "muted": on}


PATCH_FOLDERS = {"MultiSampler": "multi_sampler", "DrumSampler": "drum_sampler"}

# Instruments are baked into each generated project, so loading a tune would
# otherwise drop you back to the Rhodes every time. Remember what was picked
# and put it back after each load.
def patch_file(path: str) -> str:
    """The patch a part may take: an .orpt file in one of the instrument folders."""
    resolved = Path(path).resolve()
    if (resolved.suffix != ".orpt" or not resolved.is_file()
            or not any(resolved.is_relative_to((INSTRUMENTS / f).resolve()) for f in PATCH_FOLDERS.values())):
        raise HTTPException(400, "that is not one of Jazz Lab's instruments")
    return str(resolved)


chosen: dict[str, str] = {}          # by role (piano, bass, drums, ...), not position
# What the player has been told since the last load (tempo, and per part index
# "mute" / "level"), so an export renders what is being heard.
mixed: dict = {}


@app.get("/api/neck")
def fretboard(root: str = "", quality: str = "", scale: str = "",
              tuning: str = "6-string", frets: int = 15) -> dict:
    """Where a chord's scale falls on the neck.

    Asked for per chord rather than bundled into the chart, because a tune has
    far more chords than distinct chord-scales and the client caches by shape.
    """
    if tuning not in TUNINGS:
        raise HTTPException(400, f"tuning must be one of {', '.join(TUNINGS)}")
    return neck({"root": root, "quality": quality, "scale": scale},
                tuning=tuning, frets=max(5, min(24, frets)))


@app.get("/api/keys")
def keys(root: str = "", quality: str = "", scale: str = "") -> dict:
    """The same chord-scale on a keyboard, from the same data as the neck."""
    return keyboard({"root": root, "quality": quality, "scale": scale})


@app.get("/api/patches")
def patches() -> dict:
    """Every instrument the player can load, grouped by the device that takes it.

    A part can only take a patch of its own device kind - a drum kit cannot go
    on the comping part - so the grouping is what the picker filters by.
    """
    out: dict[str, list[dict]] = {kind: [] for kind in PATCH_FOLDERS}
    for kind, folder in PATCH_FOLDERS.items():
        for path in sorted((INSTRUMENTS / folder).glob("*.orpt")):
            try:
                patch = json.loads(path.read_text())
            except json.JSONDecodeError:
                continue
            if patch.get("kind") != kind:
                continue
            out[kind].append({"name": patch.get("name") or path.stem,
                              "category": patch.get("category", ""), "path": str(path)})
    return out


@app.post("/api/part/{index}/patch")
def part_patch(index: int, path: str) -> dict:
    if not 0 <= index < len(player.parts):
        raise HTTPException(400, f"there are only {len(player.parts)} parts")
    path = patch_file(path)
    reply = player.command(f"patch {index} {path}")
    if not reply.get("ok"):
        raise HTTPException(400, reply.get("error", "the player refused that patch"))
    chosen[role_of(player.parts[index])] = path
    return reply


@app.post("/api/part/{index}/level")
def part_level(index: int, value: float) -> dict:
    if not 0 <= index < len(player.parts):
        raise HTTPException(400, f"there are only {len(player.parts)} parts")
    reply = player.command(f"mixer {index} level {max(0.0, min(1.0, value)):g}")
    mixed.setdefault(index, {})["level"] = max(0.0, min(1.0, value))
    if not reply.get("ok"):
        raise HTTPException(400, reply.get("error", "the player refused that"))
    return {"ok": True, "part": player.parts[index], "level": value}


@app.get("/api/parts")
def parts_now() -> dict:
    try:
        return player.command("parts")
    except RuntimeError as err:
        return {"ok": False, "error": str(err)}


@app.get("/api/status")
def status() -> dict:
    try:
        reply = player.command("status")
    except RuntimeError as err:
        return {"ok": False, "error": str(err)}
    return reply | {"parts": player.parts}


@app.on_event("shutdown")
def shutdown() -> None:
    player.stop()


@app.get("/")
def index() -> FileResponse:
    return FileResponse(ROOT / "app" / "static" / "index.html")


app.mount("/static", StaticFiles(directory=ROOT / "app" / "static"), name="static")


# ---- export ------------------------------------------------------------------

EXPORTS = Path.home() / "Music" / "Jazz Lab"
MAX_CHORUSES = 20


def repeat_form(project: Path, choruses: int) -> Path:
    """The built-in comping plays one chorus on a loop; an export writes it out
    `choruses` times end to end, unlooped."""
    out = project.with_name(f"{project.stem}__x{choruses}.orsn")
    if out.exists() and not stale(out, (project,)):
        return out
    data = json.loads(project.read_text())
    form = data["loop_end_beats"]
    for track in data["song"]["tracks"]:
        for clip in track["clips"]:
            notes = clip["notes"]
            clip["notes"] = [n | {"start": n["start"] + k * form} for k in range(choruses) for n in notes]
            clip["length"] = form * choruses
    data["loop_enabled"] = False
    data["loop_end_beats"] = form * choruses
    out.write_text(json.dumps(data))
    return out


def export_target(title: str, collection: str, key: str, style: str, seed: int, harmony: str,
                  hseed: int, subs: str, choruses: int, ending: bool, suffix: str):
    """What an export writes and where: the song, the project holding `choruses`
    times through the form (plus a style's ending), and the file in ~/Music/Jazz Lab."""
    choruses = max(1, min(MAX_CHORUSES, choruses))
    song = find(title, collection)
    if key and key == song["key"]:
        key = ""
    if style:
        if R is None:
            raise HTTPException(404, "styles are not available on this machine")
        path = build_style_project(song, collection, key, style, seed, harmony, hseed, subs,
                                   choruses=choruses, ending=ending)
    else:
        ending = False                 # the built-in comping has no ending
        path = repeat_form(project_for(song, collection, key, "", seed, harmony, hseed, subs), choruses)
    names = json.loads(STYLE_NAMES.read_text()) if style and STYLE_NAMES.exists() else {}
    label = names.get(style, style).split(" - ")[0] if style else "Jazz Lab"
    shown = key or song["key"]
    if shown[:1].islower():            # a minor key is written lower case: "e" is E minor
        shown = shown[0].upper() + shown[1:] + " minor"
    stem = " - ".join([song["title"].title(), label, shown,
                       f"{choruses}x" + (" with ending" if ending else "")])
    EXPORTS.mkdir(parents=True, exist_ok=True)
    out = EXPORTS / (re.sub(r"[^\w#' ,()+-]+", "_", stem).strip() + suffix)
    return song, path, out, choruses, ending


@app.post("/api/export/{title}")
def export(title: str, collection: str = DEFAULT_COLLECTION, key: str = "", style: str = "", seed: int = 1,
           harmony: str = "", hseed: int = 1, subs: str = "", choruses: int = 3,
           ending: bool = True) -> dict:
    """Render the tune as it is set up to a WAV in ~/Music/Jazz Lab: `choruses`
    times through the form, then the style's ending (styles only), with the
    instruments, mutes, levels and tempo the player has now. A second player
    process does the rendering, so whatever is playing carries on untouched."""
    song, path, wav, choruses, ending = export_target(title, collection, key, style, seed, harmony,
                                                      hseed, subs, choruses, ending, ".wav")
    same = player.loaded == song["title"]
    proc = subprocess.Popen([str(player_binary())], cwd=INSTRUMENTS, stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, text=True, bufsize=1)
    try:
        def ask(line: str) -> dict:
            check_line(line)
            proc.stdin.write(line + "\n")
            proc.stdin.flush()
            return json.loads(proc.stdout.readline() or "{}")
        banner = json.loads(proc.stdout.readline() or "{}")
        if not banner.get("ok"):
            raise HTTPException(503, plain_error(banner.get("error", "the player would not start")))
        reply = ask(f"load {path}")
        if not reply.get("ok"):
            raise HTTPException(500, reply.get("error", "the player refused the project"))
        parts = [p["name"] for p in ask("parts").get("parts", [])]
        for index, name in enumerate(parts):
            if chosen.get(role_of(name)):
                ask(f"patch {index} {chosen[role_of(name)]}")
        if same:                       # the mix only means something for the tune that's loaded
            for index, settings in mixed.items():
                if isinstance(index, int) and index < len(parts):
                    if "level" in settings:
                        ask(f"mixer {index} level {settings['level']:g}")
                    if settings.get("mute"):
                        ask(f"mixer {index} mute 1")
            if mixed.get("tempo"):
                ask(f"tempo {mixed['tempo']:g}")
        reply = ask(f"render {wav}")
        if not reply.get("ok"):
            raise HTTPException(500, reply.get("error", "the render failed"))
        ask("quit")
    finally:
        if proc.poll() is None:
            proc.kill()
    return {"ok": True, "wav": str(wav), "seconds": reply.get("seconds"), "choruses": choruses,
            "ending": ending}


@app.post("/api/export-midi/{title}")
def export_midi(title: str, collection: str = DEFAULT_COLLECTION, key: str = "", style: str = "", seed: int = 1,
                harmony: str = "", hseed: int = 1, subs: str = "", choruses: int = 3,
                ending: bool = True) -> dict:
    """The same notes as the audio export as MIDI, one track per part, twice: as
    played (every note at the player's own time) and lined up for notation (on
    the eighth, swing written straight), which is the one to open in MuseScore
    or TuxGuitar to read the voicings and rhythm."""
    song, path, mid, choruses, ending = export_target(title, collection, key, style, seed, harmony,
                                                      hseed, subs, choruses, ending, ".mid")
    project = json.loads(path.read_text())
    same = player.loaded == song["title"]
    tempo = (same and mixed.get("tempo")) or project["tempo_bpm"]
    parts = midifile.write(project, mid, float(tempo), song["title"].title())
    chart = mid.with_name(mid.stem + " (for notation).mid")
    midifile.write(project, chart, float(tempo), song["title"].title(), notation=True)
    return {"ok": True, "midi": str(mid), "notation": str(chart), "parts": parts, "tempo": tempo,
            "choruses": choruses, "ending": ending}


def played_chart(song: dict, key: str, harmony: str, hseed: int, subs: str, choruses: int) -> list[dict]:
    """The chords the comping played over (in `key`, with any substitutions),
    once per chorus, in project beats: what the tab names each voicing after."""
    played = transpose(song, key, functions_table()) if key and key != song["key"] else song
    played, _ = harmonised(played, harmony, hseed, subs)
    form = played["bars"] * int((played.get("meter") or "4/4").split("/")[0])
    return [c | {"beat": c["beat"] + n * form} for n in range(choruses) for c in played["chords"]]


@app.post("/api/export-tab/{title}")
def export_tab(title: str, collection: str = DEFAULT_COLLECTION, key: str = "", style: str = "", seed: int = 1,
               harmony: str = "", hseed: int = 1, subs: str = "", choruses: int = 3,
               ending: bool = True) -> dict:
    """The same parts as a Guitar Pro 5 file, for TuxGuitar or MuseScore: the
    comping as guitar tab, the bass as bass tab, the drums, with the rhythm
    written out (dotted, tied) and swing as Guitar Pro's triplet feel."""
    song, path, tab, choruses, ending = export_target(title, collection, key, style, seed, harmony,
                                                      hseed, subs, choruses, ending, ".gp5")
    project = json.loads(path.read_text())
    same = player.loaded == song["title"]
    tempo = (same and mixed.get("tempo")) or project["tempo_bpm"]
    made = gp5.write(project, tab, float(tempo), song["title"].title(), key or song["key"],
                     chart=played_chart(song, key, harmony, hseed, subs, choruses))
    return {"ok": True, "tab": str(tab), "tempo": tempo, "choruses": choruses, "ending": ending} | made
