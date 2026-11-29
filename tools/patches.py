#!/usr/bin/env python3
"""Build Pengo Multi Sampler and Drum Sampler patches from note-named WAV files.

A multisample folder whose filenames end in their root note ("Organ-A1.wav",
"Bass Bb3.wav") maps itself, so the zones are derived rather than hand-placed.

Two constraints from the engine shape everything here:

  * multi_sampler.rs has ZONES = 16, a hard cap. Raising it would re-slot the
    global ADSR block and silently corrupt every existing patch, so instruments
    with more sample points get thinned instead.
  * rack_ui.rs::list_presets uses read_dir, not a recursive walk, so patches
    must sit directly in presets/multi_sampler/ to appear in the browser.
    Grouping comes from the "category" field, not from folders.

A hand-written patch is a claim, not a fact, so every sample referenced is
decoded before the file is written.

Sample paths in a patch are relative to instruments/, which is the player's
working directory, so the folder can move to another machine and still play.
"""
from __future__ import annotations

import json
import re
import shutil
import struct
import sys
import wave
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "instruments"
PRESETS = OUT / "multi_sampler"
KIT_PRESETS = OUT / "drum_sampler"
SAMPLES = OUT / "samples"

def shift_pitch(patch: dict, semitones: int) -> None:
    """Re-label every zone's root, and the key range around it, by `semitones`.

    The outer zones keep stretching to the ends of the keyboard, as tile() makes
    them, so no note is left silent by the move.
    """
    for i in range(ZONES):
        if patch["samples"][i] is None:
            continue
        lo, hi, root = (i * ZONE_FIELDS + k for k in range(3))
        patch["params"][root] += semitones
        if patch["params"][lo] != 0:
            patch["params"][lo] += semitones
        if patch["params"][hi] != 127:
            patch["params"][hi] += semitones

ZONES = 16                     # multi_sampler.rs::ZONES
SLOTS = ZONES * 3              # zone primaries, then two round-robin alternates
ZONE_FIELDS = 6                # key_lo, key_hi, root, vel_lo, vel_hi, gain

# [cutoff, res, attack, decay, sustain, release, level], from a working
# electric-piano patch.
GLOBALS = [16000.0, 0.05, 0.002, 0.3, 1.0, 0.6, 0.8]


# Release has to follow the instrument, not one house default.
#
# A Rhodes sample decays on its own, so by the time a chord ends the note is
# already faint and a long tail is inaudible. An organ sample is a constant
# tone that only stops when the envelope stops it, so the same 0.6s tail leaves
# the previous chord ringing at full volume under the next one - which sounds
# exactly like a stuck key. A real organ stops the instant the key lifts.
RELEASE = {
    "Organ": 0.04,                          # organ: off is off
    "Saxophone": 0.16,
    "Bb Trumpet": 0.16,
    "Flugel Horn": 0.16,
}
# Wind attacks are not instant the way a struck or plucked note is.
ATTACK = {"Saxophone": 0.012, "Bb Trumpet": 0.010, "Flugel Horn": 0.012,
          "Organ": 0.004}

SEMITONE = {"C": 0, "C#": 1, "Db": 1, "D": 2, "D#": 3, "Eb": 3, "E": 4,
            "F": 5, "F#": 6, "Gb": 6, "G": 7, "G#": 8, "Ab": 8, "A": 9,
            "A#": 10, "Bb": 10, "B": 11}

# The note is always the tail of the stem, which avoids matching stray letters
# and digits earlier in a name like "Organ2-" or "Med ".
ROOT_RE = re.compile(r"([A-Ga-g][#b]?)(-?\d+)$")

# --- Drum Sampler -----------------------------------------------------------
#
# drum_sampler.rs: CHANNELS = 8, STEPS = 32, params 290 long
#   0..255    step grid (ch*32 + step) - left empty, the drums are played from
#             the sequencer rather than the device's own pattern
#   256..287  per channel: level, pitch semitones, decay seconds, choke
#   288       resolution, 289 pattern length
# Sample slots: channel primaries at 0..7, alternates via channel_slot().
#
# TRIGGER_NOTE_BASE = 36, so channel n is played by MIDI note 36+n. The order
# below therefore *is* the note map, and anything generating drum MIDI has to
# follow it. It is not General MIDI and cannot be: GM puts the ride at 51,
# outside the eight notes this device answers to.
KIT_CHANNELS = 8
KIT_STEPS = 32
KIT_PARAMS = KIT_CHANNELS * KIT_STEPS + KIT_CHANNELS * 4 + 2      # 290
KIT_SLOTS = KIT_CHANNELS * 3                                       # 24
KIT_PARAMS_OFFSET = KIT_CHANNELS * KIT_STEPS                       # 256

def midi_of(note: str, octave: int) -> int:
    """Pengo's convention, from sampler.rs::note_name: C4 = 60, so C1 = 24."""
    return (octave + 1) * 12 + SEMITONE[note]


def roots_in(folder: Path) -> dict[int, Path]:
    """Every WAV under `folder`, keyed by the MIDI note its filename ends in."""
    found: dict[int, Path] = {}
    for wav in sorted(p for p in folder.rglob("*") if p.suffix.lower() == ".wav"):
        m = ROOT_RE.search(wav.stem.strip())
        if not m:
            print(f"    skipped, no root note in name: {wav.name}")
            continue
        note = m.group(1)
        note = note[0].upper() + note[1:].replace("B", "b")
        key = midi_of(note, int(m.group(2)))
        if key in found:
            print(f"    skipped, {wav.name} duplicates root {key}")
            continue
        found[key] = wav
    return found


def thin(keys: list[int], limit: int) -> list[int]:
    """Drop sample points evenly, keeping both extremes.

    Thinning beats truncating: a bass that loses its top octave is worse than
    one sampled every few semitones, because the missing notes simply cannot be
    played while a slightly stretched sample still can.
    """
    if len(keys) <= limit:
        return keys
    span = len(keys) - 1
    return [keys[round(i * span / (limit - 1))] for i in range(limit)]


def tile(roots: list[int]) -> list[tuple[int, int]]:
    """Key ranges that cover the keyboard with no gaps and no overlaps.

    Each boundary falls midway between neighbouring roots; the outer zones
    stretch to the ends so no note is left silent.
    """
    ranges = []
    for i, r in enumerate(roots):
        lo = 0 if i == 0 else roots[i - 1] + (r - roots[i - 1]) // 2 + 1
        hi = 127 if i == len(roots) - 1 else r + (roots[i + 1] - r) // 2
        ranges.append((lo, hi))
    return ranges


def build(name: str, category: str, description: str,
          mapping: dict[int, Path]) -> dict:
    roots = thin(sorted(mapping), ZONES)
    params: list[float] = []
    for root, (lo, hi) in zip(roots, tile(roots)):
        params += [float(lo), float(hi), float(root), 1.0, 127.0, 1.0]
    params += [0.0] * ((ZONES - len(roots)) * ZONE_FIELDS)
    globals_ = list(GLOBALS)
    globals_[2] = ATTACK.get(name, globals_[2])
    globals_[5] = RELEASE.get(name, globals_[5])
    params += globals_
    assert len(params) == ZONES * ZONE_FIELDS + len(GLOBALS) == 103

    samples: list[str | None] = [None] * SLOTS
    for i, root in enumerate(roots):
        samples[i] = str(mapping[root])          # zone primaries occupy 0..15

    return {
        "version": 1,
        "kind": "MultiSampler",
        "name": name,
        "category": category,
        "description": description,
        "params": params,
        "samples": samples,
    }


# Sizes symphonia's PCM reader accepts for a `fmt ` chunk: 16 plain, 18 with a
# zero cbSize, 40 for WAVE_FORMAT_EXTENSIBLE. Part of this library is written
# with a 20-byte fmt chunk, which Python's `wave` module happily opens and
# Pengo then refuses with "malformed fmt_pcm chunk". Checking only that Python
# can read a file is therefore a false pass, which is how a whole unusable bass
# got mapped on the first run.
VALID_FMT_SIZES = {16, 18, 40}


def wav_problem(path: Path) -> str | None:
    """Why Pengo would reject this file, or None if it is clean."""
    try:
        raw = path.read_bytes()
    except FileNotFoundError:
        return "missing"
    if raw[:4] != b"RIFF" or raw[8:12] != b"WAVE":
        return "not a RIFF/WAVE file"

    i, seen = 12, {}
    while i + 8 <= len(raw):
        cid = raw[i:i + 4]
        size = struct.unpack("<I", raw[i + 4:i + 8])[0]
        seen[cid] = size
        if cid == b"fmt " and size not in VALID_FMT_SIZES:
            return f"fmt chunk is {size} bytes, which Pengo will not parse"
        i += 8 + size + (size & 1)

    if b"fmt " not in seen:
        return "no fmt chunk"
    if seen.get(b"data", 0) == 0:
        return "no audio data"
    try:
        with wave.open(str(path)) as w:
            if w.getnframes() == 0:
                return "decodes to zero frames"
    except (wave.Error, EOFError) as exc:
        return f"will not decode: {exc}"
    return None


def verify(patch: dict) -> list[str]:
    """Check every referenced sample. Existence is not the same as playable."""
    problems = []
    for slot, path in enumerate(patch["samples"]):
        if path is None:
            continue
        problem = wav_problem(OUT / path)
        if problem:
            problems.append(f"zone {slot}: {problem} - {Path(path).name}")
    return problems


def note_name(key: int) -> str:
    names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"]
    return f"{names[key % 12]}{key // 12 - 1}"


def channel_slot(channel: int, alt: int) -> int:
    """drum_sampler.rs::channel_slot - primaries first, then two alternates each."""
    return channel if alt == 0 else KIT_CHANNELS + channel * 2 + alt - 1


def bundle(paths: list[str | None], source: Path) -> list[str | None]:
    """Copy each sample into instruments/samples/ and return its relative path.

    The source folder's own layout is kept below samples/, so a path can be
    traced back to where it came from.
    """
    out: list[str | None] = []
    for path in paths:
        if path is None:
            out.append(None)
            continue
        src = Path(path)
        dest = SAMPLES / src.relative_to(source)
        if wav_problem(src):
            # A header the engine's reader rejects but Python's reads fine (a
            # 20-byte fmt chunk): write the same audio back with a standard one.
            if not dest.exists():
                dest.parent.mkdir(parents=True, exist_ok=True)
                with wave.open(str(src)) as r, wave.open(str(dest), "wb") as w:
                    w.setparams(r.getparams())
                    w.writeframes(r.readframes(r.getnframes()))
        elif not dest.exists() or dest.stat().st_size != src.stat().st_size:
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dest)
        out.append(dest.relative_to(OUT).as_posix())
    return out
