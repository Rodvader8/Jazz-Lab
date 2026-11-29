#!/usr/bin/env python3
"""Does each instrument sound the note it is asked for?

Renders single notes through the real engine, offline, and measures which
frequency they actually carry. A sample is played at its own root key, so the
frequency to expect is just the root's MIDI note: 440 Hz at 69.

Written because the Rhodes and Hammond patches sounded an octave above their
written notes for weeks: the sample library names its files an octave below
the C4 = 60 convention the patches use. Nothing in the loader notices, since
every file decodes fine - only measuring the sound does.

Needs the player built (cargo build --release in player/) and numpy. Plays
nothing aloud.
Run:  python3 tools/check_instrument_pitch.py [--keep DIR]
Exit code 1 if any instrument is off.
"""
from __future__ import annotations

import argparse
import json
import math
import sys
import tempfile
import wave
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import check_voicing_recovery as cvr  # noqa: E402  (its project() and render())

ZONE_FIELDS = 6
JUDGED = (36, 96)      # zones outside this range are reported, not judged


def zone_roots(patch: dict) -> list[int]:
    return [int(patch["params"][i * ZONE_FIELDS + 2])
            for i in range(16) if patch["samples"][i]]


def hz(midi: int) -> float:
    return 440.0 * 2 ** ((midi - 69) / 12)


def read_mono(path: Path):
    import numpy as np
    with wave.open(str(path)) as w:
        sr, ch, sw = w.getframerate(), w.getnchannels(), w.getsampwidth()
        raw = w.readframes(w.getnframes())
    if sw == 2:
        vals = np.frombuffer(raw, dtype="<i2").astype(float)
    elif sw == 3:
        b = np.frombuffer(raw, dtype=np.uint8).reshape(-1, 3).astype(np.int32)
        vals = ((b[:, 0] | (b[:, 1] << 8) | (b[:, 2] << 16)) << 8 >> 8).astype(float)
    else:
        raise SystemExit(f"unexpected WAV sample width {sw}")
    return vals[::ch], sr


def fundamental(x, sr: int, near: float) -> float | None:
    """The note's pitch, by autocorrelation.

    Picking the strongest frequency fails on low notes, where overtones
    outweigh the fundamental, so this asks instead what the waveform repeats
    at. Among the lags where it repeats nearly as well as it ever does, the
    shortest is the period: a lag of twice the period repeats as well, which
    is why the first good one is taken rather than the best.
    """
    import numpy as np
    x = x - x.mean()
    n = len(x)
    spec = np.fft.rfft(x * np.hanning(n), 2 * n)
    r = np.fft.irfft(np.abs(spec) ** 2)[:n]
    r = r / r[0]
    lo, hi = int(sr / (near * 4.5)), min(int(sr / (near / 4.5)), n // 2)
    window = r[lo:hi]
    if len(window) < 3:
        return None
    good = np.where((window >= 0.85 * window.max())
                    & (window >= np.roll(window, 1)) & (window >= np.roll(window, -1)))[0]
    return sr / (lo + int(good[0])) if len(good) else None


def spectral_lowest(x, sr: int, near: float) -> float | None:
    """The lowest strong spectral peak near the expected pitch. Independent of the
    autocorrelation: it fails differently (on a weak fundamental) and wins on
    near-sine sub-basses, where autocorrelation has little to lock onto."""
    import numpy as np
    n = 1 << 16
    seg = x[:n] * np.hanning(min(len(x), n))
    sp = np.abs(np.fft.rfft(seg, n))
    fr = np.fft.rfftfreq(n, 1 / sr)
    m = (fr > near / 3) & (fr < near * 3.2)
    s, f = sp[m], fr[m]
    if not len(s) or s.max() <= 0:
        return None
    thr = 0.2 * s.max()
    for i in range(2, len(s) - 2):
        if s[i] >= thr and s[i] > s[i - 1] and s[i] >= s[i + 1] and s[i] > s[i - 2] and s[i] >= s[i + 2]:
            return float(f[i])
    return None


def measure(wav: Path, expect_midi: int) -> tuple[bool, str]:
    x, sr = read_mono(wav)
    onset = cvr.ONSET_BEATS * 60 / cvr.TEMPO
    # Take a steady slice a little after the attack. A very percussive sound
    # (a synth pluck) is gone by then, so fall back to just after the onset.
    for after, length in ((0.15, 0.6), (0.03, 0.2)):
        start = int(sr * (onset + after))
        seg = x[start:start + int(sr * length)]
        if len(seg) and abs(seg).max() >= 50:
            break
    else:
        return False, "silent"
    f = hz(expect_midi)
    got = fundamental(seg, sr, f)
    if got is None:
        return False, f"no pitch found (expected {f:.1f} Hz)"
    semis = 12 * math.log2(got / f)
    # Each method has a blind spot (autocorrelation can lock a subharmonic of a
    # rough tone, the spectral peak an overtone of a near-sine), so a note is
    # wrong only if both say so.
    sp = spectral_lowest(seg, sr, f)
    other = 12 * math.log2(sp / f) if sp else None
    ok = abs(semis) < 0.5 or (other is not None and abs(other) < 0.5)
    shown = semis if abs(semis) < 0.5 or other is None or abs(other) >= 0.5 else other
    return ok, f"{shown:+.2f} semitones ({got:.1f} Hz, expected {f:.1f})"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--keep", type=Path, help="keep the rendered WAVs here")
    args = ap.parse_args()
    work = args.keep or Path(tempfile.mkdtemp(prefix="jl-pitch-"))
    work.mkdir(parents=True, exist_ok=True)

    bad = 0
    for path in sorted((ROOT / "instruments" / "multi_sampler").glob("*.orpt")):
        patch = json.loads(path.read_text())
        if patch.get("category") in ("Drum Kits", "Chord Stabs"):
            continue                   # unpitched, or a chord with no single pitch to measure
        roots = zone_roots(patch)
        picks = sorted({roots[0], roots[len(roots) // 2], roots[-1]})
        results = []
        for midi in picks:
            orsn, wav = work / f"{path.stem}_{midi}.orsn", work / f"{path.stem}_{midi}.wav"
            hit = {"keys": [midi], "length": 2.0, "velocity": 0.8}
            orsn.write_text(json.dumps(cvr.project(hit, path.stem)))
            cvr.render(orsn, wav)
            ok, said = measure(wav, midi)
            results.append((midi, ok, said))
        # Zones outside 36-96 are shown but not judged: below that the lowest
        # strings lock onto an overtone, and above it the period is a handful of
        # samples, so this detector gives false alarms there (checked by hand on
        # the raw samples, 2026-10-06). Middle zones are where music happens.
        good = all(ok for m, ok, _ in results if JUDGED[0] <= m <= JUDGED[1])
        bad += not good
        print(f"  {'ok ' if good else 'OFF'}  {path.stem:<28} "
              + "  ".join(f"{m}:{s.split(' semitones')[0]}" + ("" if JUDGED[0] <= m <= JUDGED[1] or ok else "?")
                          for m, ok, s in results))
    print(f"\n  {'every instrument sounds its written pitch' if not bad else f'{bad} instrument(s) off'}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
