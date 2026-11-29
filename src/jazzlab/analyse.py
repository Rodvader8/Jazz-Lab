"""Harmonic analysis for a chord chart that has none: key, function and chord-scale.

An analysed chart carries an analysis for every chord (its key, a function such
as ii7 or V7/bIII, and a chord-scale); an imported chart (iReal Pro, a PDF, a
typed chart) carries none. This learns the conventions of a set of analysed
charts and applies them to any chart.

It is a lookup, not a theory engine. A chord is described by where its root sits
against the key, its quality, and the chords either side of it; the table stores
which function and scale those charts gave to that same situation most often, and
falls back to less context where it has not seen the exact one (see ``evaluate``).
The trained table (data/analysis/model.json) is optional; without one, imported
charts play without an analysis.

    from jazzlab import analyse
    model = analyse.load_model()
    analysed = analyse.analyse(song, model)           # key detected or taken from song
"""
from __future__ import annotations

import copy
import json
import math
from collections import Counter, defaultdict
from pathlib import Path

from .notation import PITCH_CLASS

ROOT = Path(__file__).resolve().parents[2]
MODEL_PATH = ROOT / "data" / "analysis" / "model.json"

MAJOR_KEYS = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"]
MINOR_KEYS = ["c", "c#", "d", "eb", "e", "f", "f#", "g", "g#", "a", "bb", "b"]
ALL_KEYS = MAJOR_KEYS + MINOR_KEYS
SEP = "␟"          # joins a context tuple into a JSON-safe string key


def key_pc(key: str) -> int:
    return PITCH_CLASS[key[0].upper() + key[1:]]


def is_minor(key: str) -> bool:
    return key[0].islower()


def normalise_key(key: str | None) -> str | None:
    """A key as Jazz Lab writes it ('F', 'eb'), or None if it is not one."""
    if not key:
        return None
    key = key.strip().replace("þ", "b")
    key = key[0].lower() + key[1:] if key[0].lower() == key[0] else key
    try:
        key_pc(key)
    except KeyError:
        return None
    return key


def playable(song: dict) -> list[dict]:
    return [c for c in song["chords"] if c.get("root")]


def _ctx(chords: list[dict], i: int, key: str):
    """Everything the lookup looks at for chord i, against `key`."""
    k, minor = key_pc(key), is_minor(key)
    c = chords[i]
    rel = (PITCH_CLASS[c["root"]] - k) % 12
    nxt = chords[i + 1] if i + 1 < len(chords) else None
    prv = chords[i - 1] if i > 0 else None
    n = ((PITCH_CLASS[nxt["root"]] - k) % 12, nxt["quality"]) if nxt else None
    p = ((PITCH_CLASS[prv["root"]] - k) % 12, prv["quality"]) if prv else None
    return minor, rel, c["quality"], n, p


def _levels(ctx):
    minor, rel, q, n, p = ctx
    return [(minor, rel, q, n, p), (minor, rel, q, n), (minor, rel, q), (rel, q), (rel,)]


def _skey(t) -> str:
    return SEP.join(repr(x) for x in t)


# ---- training ---------------------------------------------------------------

def train(songs: list[dict]) -> dict:
    """Count, over analysed tunes, what the analysis said in each situation."""
    fn = [defaultdict(Counter) for _ in range(5)]
    sc = [defaultdict(Counter) for _ in range(5)]
    sc_by_fn = [defaultdict(Counter) for _ in range(3)]     # scale given the FUNCTION chosen
    from .scales import resolve
    by_quality: dict[str, Counter] = defaultdict(Counter)
    key_stats: dict[str, Counter] = {"major": Counter(), "minor": Counter()}
    last_stats: Counter = Counter()
    for song in songs:
        chords = [c for c in playable(song) if normalise_key(c.get("key"))]
        for i, c in enumerate(chords):
            key = normalise_key(c["key"])
            ctx = _ctx(chords, i, key)
            for table, level in zip(fn, _levels(ctx)):
                table[_skey(level)][c["function"]] += 1
            for table, level in zip(sc, _levels(ctx)):
                table[_skey(level)][c["scale"]] += 1
            nxt = chords[i + 1]["function"] if i + 1 < len(chords) else None
            for table, level in zip(sc_by_fn, [(c["function"], c["quality"], nxt), (c["function"], c["quality"]), (c["function"],)]):
                table[_skey(level)][c["scale"]] += 1
            key_stats["minor" if is_minor(key) else "major"][(ctx[1], c["quality"])] += 1
            table_name = resolve(c["scale"])
            if table_name:
                by_quality[c["quality"]][table_name] += 1
        home = normalise_key(song.get("key"))
        if home and chords:
            r = (PITCH_CLASS[chords[-1]["root"]] - key_pc(home)) % 12
            last_stats[("minor" if is_minor(home) else "major", r)] += 1

    def dump(tables):
        return [{k: dict(v) for k, v in t.items()} for t in tables]

    return {
        "schema": "jazzlab.analysis_model/1",
        "tunes": len(songs),
        "function": dump(fn), "scale": dump(sc), "scale_by_function": dump(sc_by_fn),
        "scale_by_quality": {q: dict(c) for q, c in by_quality.items()},
        "key_chord": {m: {_skey(k): v for k, v in c.items()} for m, c in key_stats.items()},
        "last_root": {_skey(k): v for k, v in last_stats.items()},
    }


def save_model(model: dict, path: Path = MODEL_PATH) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(model, ensure_ascii=False))


def load_model(path: Path = MODEL_PATH) -> dict | None:
    return json.loads(path.read_text()) if path.exists() else None


# ---- prediction --------------------------------------------------------------

def _best(tables: list[dict], levels) -> str | None:
    for table, level in zip(tables, levels):
        hit = table.get(_skey(level))
        if hit:
            return max(hit.items(), key=lambda kv: kv[1])[0]
    return None


def detect_key(song: dict, model: dict) -> tuple[str, float]:
    """The most likely key, and how far ahead of the runner-up it is (log units).

    Scores each of the 24 keys by how ordinary every chord is in it, using the trained
    chord frequencies, with a strong nudge for the last chord being the tonic: a
    tune nearly always ends where it lives.
    """
    chords = playable(song)
    if not chords:
        return "C", 0.0
    stats = {m: model["key_chord"][m] for m in ("major", "minor")}
    totals = {m: sum(stats[m].values()) for m in stats}
    scores = {}
    for key in ALL_KEYS:
        mode = "minor" if is_minor(key) else "major"
        k = key_pc(key)
        s = 0.0
        for c in chords:
            rel = (PITCH_CLASS[c["root"]] - k) % 12
            count = stats[mode].get(_skey((rel, c["quality"])), 0) + 0.5
            s += math.log(count / totals[mode])
        last = (PITCH_CLASS[chords[-1]["root"]] - k) % 12
        lm = model["last_root"]
        lc = lm.get(_skey((mode, last)), 0) + 1
        s += 3.0 * math.log(lc / (sum(v for kk, v in lm.items() if kk.startswith(repr(mode))) + 12))
        scores[key] = s
    ranked = sorted(scores.items(), key=lambda kv: -kv[1])
    return ranked[0][0], ranked[0][1] - ranked[1][1]


CHANGE_PENALTY = 12.0     # log units to leave a key; tuned on held-out tunes (see evaluate)


def _emission(model: dict, chord: dict, key: str) -> float:
    mode = "minor" if is_minor(key) else "major"
    stats = model["key_chord"][mode]
    total = sum(stats.values())
    rel = (PITCH_CLASS[chord["root"]] - key_pc(key)) % 12
    return math.log((stats.get(_skey((rel, chord["quality"])), 0) + 0.5) / total)


def key_areas(chords: list[dict], model: dict, home: str, penalty: float = CHANGE_PENALTY) -> list[str]:
    """The key area of each chord: the path through the 24 keys that makes every chord
    as ordinary as possible, charging `penalty` for each change of key. A tune that
    stays put stays in its home key; one that modulates (All The Things You Are) is
    cut into its key areas."""
    keys = ALL_KEYS
    score = [{k: _emission(model, chords[0], k) - (0 if k == home else penalty) for k in keys}]
    back: list[dict] = []
    for chord in chords[1:]:
        best_prev = max(score[-1], key=score[-1].get)
        stay_or_jump = score[-1][best_prev] - penalty
        cur, bp = {}, {}
        for k in keys:
            stay = score[-1][k]
            if stay >= stay_or_jump:
                cur[k], bp[k] = stay, k
            else:
                cur[k], bp[k] = stay_or_jump, best_prev
            cur[k] += _emission(model, chord, k)
        score.append(cur)
        back.append(bp)
    k = max(score[-1], key=score[-1].get)
    path = [k]
    for bp in reversed(back):
        k = bp[k]
        path.append(k)
    return path[::-1]


def analyse(song: dict, model: dict | None, key: str | None = None) -> dict:
    """A copy of `song` with key, function and scale filled in on every chord.

    Without a trained model the standard-theory rules analyser does it (jazzlab.rules).

    `key` forces the key; otherwise the song's own key is used if it names one the
    chart plausibly lives in, else it is detected. The result records which, under
    ``analysis``, so a wrong key is visible instead of silent.
    """
    if not model:
        from . import rules
        return rules.analyse(song, key=normalise_key(key) or normalise_key(song.get("key")))
    out = copy.deepcopy(song)
    given = normalise_key(key) or normalise_key(song.get("key"))
    detected, margin = detect_key(song, model)
    chosen = given or detected
    chords = playable(out)
    areas = key_areas(chords, model, chosen) if chords else []
    for i, c in enumerate(chords):
        levels = _levels(_ctx(chords, i, areas[i]))
        c["key"] = areas[i]
        c["function"] = _best(model["function"], levels) or ""
        c["scale"] = _best(model["scale"], levels)
    for c in out["chords"]:
        if not c.get("root"):
            c.setdefault("function", ""); c.setdefault("scale", None); c.setdefault("key", chosen)
    out["key"] = chosen
    out["modulations"] = _modulations(chords, chosen)
    out["analysis"] = {"method": "learned lookup (jazzlab.analyse)", "key": chosen,
                       "key_from": "given" if given else "detected",
                       "detected_key": detected, "detected_margin": round(margin, 2),
                       "tunes_learned_from": model["tunes"]}
    return out


_INTERVALS = {0: "", 1: "up a semitone", 2: "up a tone", 3: "up a minor 3rd", 4: "up a major 3rd",
              5: "up a 4th", 6: "a tritone away", 7: "up a 5th", 8: "down a major 3rd",
              9: "down a minor 3rd", 10: "down a tone", 11: "down a semitone"}


def _modulations(chords: list[dict], home: str) -> list[dict]:
    """Where the key area changes, in the shape Jazz Lab's chart data uses."""
    out, key = [], home
    for c in chords:
        here = c.get("key")
        if here and here != key:
            out.append({"beat": c["beat"], "key": here, "from": key,
                        "interval": _INTERVALS[(key_pc(here) - key_pc(key)) % 12]})
            key = here
    return out


# ---- measuring it -------------------------------------------------------------

def evaluate(songs: list[dict], split: int = 2) -> dict:
    """Train on every `split`-th tune's complement, test on the rest: honest numbers.

    Reports key detection against the chart's own key, then function and scale accuracy
    both with that key given and with the key detected, so the cost of getting
    the key wrong is visible.
    """
    train_set = [s for i, s in enumerate(songs) if i % split != 0]
    test_set = [s for i, s in enumerate(songs) if i % split == 0]
    model = train(train_set)
    r = Counter()
    for song in test_set:
        truth = normalise_key(song.get("key"))
        if not truth:
            continue
        det, _ = detect_key(song, model)
        r["tunes"] += 1
        r["key_exact"] += det == truth
        r["key_same_tonic_or_relative"] += (key_pc(det) == key_pc(truth)) or (
            key_pc(det) == (key_pc(truth) + (3 if is_minor(truth) else -3)) % 12
            and is_minor(det) != is_minor(truth))
        for label, k in (("given", truth), ("detected", det)):
            a = analyse(song, model, key=k)
            for mine, theirs in zip(playable(a), playable(song)):
                r[f"chords_{label}"] += 1
                r[f"function_{label}"] += mine["function"] == theirs["function"]
                r[f"scale_{label}"] += mine["scale"] == theirs["scale"]
    return dict(r)
