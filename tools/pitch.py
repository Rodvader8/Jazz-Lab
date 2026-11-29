#!/usr/bin/env python3
"""Measure what pitch an instrument's samples really sound.

A folder of WAVs named by note can be named an octave out, and nothing in the
loader notices, because every file still decodes. Two independent measures,
autocorrelation and the lowest strong spectral peak, have to agree on a zone
for it to count. Needs numpy.
"""
from __future__ import annotations

import math
import wave
from pathlib import Path

import numpy as np

import patches as bi

MEASURE_ZONES = (26, 96)          # roots measured; both methods must agree on a zone for it to count

def hz(midi: int) -> float:
    return 440.0 * 2 ** ((midi - 69) / 12)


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


def load_mono(path: Path):
    with wave.open(str(path)) as w:
        sr, ch, sw = w.getframerate(), w.getnchannels(), w.getsampwidth()
        w.setpos(min(int(sr * 0.05), max(0, w.getnframes() - 1)))
        raw = w.readframes(int(sr * 0.8))
    if sw == 2:
        x = np.frombuffer(raw, dtype="<i2").astype(float)
    elif sw == 3:
        b = np.frombuffer(raw[:len(raw) // 3 * 3], dtype=np.uint8).reshape(-1, 3).astype(np.int32)
        x = ((b[:, 0] | (b[:, 1] << 8) | (b[:, 2] << 16)) << 8 >> 8).astype(float)
    else:
        return None, sr
    return x.reshape(-1, ch).mean(1), sr


def measured_offset(patch: dict) -> tuple[float | None, int]:
    """Median semitones the raw samples sit above their labelled roots, counting
    only zones where the autocorrelation and the spectral peak agree."""
    out = []
    for i in range(bi.ZONES):
        if not patch["samples"][i]:
            continue
        root = int(patch["params"][i * bi.ZONE_FIELDS + 2])
        if not MEASURE_ZONES[0] <= root <= MEASURE_ZONES[1]:
            continue
        try:
            x, sr = load_mono(bi.OUT / patch["samples"][i])
            if x is None or len(x) < 4096 or np.abs(x).max() < 50:
                continue
            f = hz(root)
            a, sp = fundamental(x, sr, f), spectral_lowest(x, sr, f)
            if a and sp:
                da, ds = 12 * math.log2(a / f), 12 * math.log2(sp / f)
                if abs(da - ds) <= 0.7:
                    out.append((da + ds) / 2)
        except Exception:
            continue
    return (float(np.median(out)), len(out)) if len(out) >= 2 else (None, len(out))
