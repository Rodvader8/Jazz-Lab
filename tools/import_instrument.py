#!/usr/bin/env python3
"""Turn a folder of note-named WAVs into a Multi Sampler patch.

Bring your own instruments: point this at any folder whose files end in the note
they play ("Strat_E2.wav", "Piano C#4.wav") and it writes
instruments/multi_sampler/User <name>.orpt, with the samples copied under
instruments/samples/user/<name>/ so the patch stays usable if the folder moves.

It reuses what builds the library's own patches: build_instruments.py does the
zone tiling, the 16-zone thinning and the WAV-header check, and when numpy is
available build_library.py's two-method pitch measurement corrects a folder
whose names sit an octave (or any whole number of semitones) off what it sounds.
Without numpy the patch is still built, from the names alone, and says so.

  python3 tools/import_instrument.py FOLDER [--name NAME] [--no-measure]

The pitch check needs numpy, which the app's environment has:
  .venv/bin/python tools/import_instrument.py FOLDER
"""
from __future__ import annotations

import argparse
import contextlib
import io
import json
import re
import shutil
import sys
import wave
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import patches as bi  # noqa: E402

MIN_FILES = 2                 # pitch can only be cross-checked with two zones
PREFIX = "User "              # gitignored: a user's instruments are not the repo's


class InstrumentError(ValueError):
    """The folder cannot become an instrument; the message says why, for the user."""


def patch_name(name: str) -> str:
    clean = re.sub(r"[^A-Za-z0-9._() &+-]", "", re.sub(r"[\\/]", " ", name)).strip(" .")
    clean = re.sub(r"\s+", " ", clean)
    if not clean:
        raise InstrumentError("give the instrument a name using letters or numbers")
    return clean if clean.startswith(PREFIX) else PREFIX + clean


def bundle(patch: dict, folder: Path, dest: Path) -> None:
    """Copy each sample under `dest`, keeping its path inside `folder`, and point
    the patch at the copy (relative to instruments/). A header the engine's reader
    rejects but Python's accepts is rewritten with a standard one, as bi.bundle does."""
    out: list[str | None] = []
    for path in patch["samples"]:
        if path is None:
            out.append(None)
            continue
        src = Path(path)
        target = dest / src.relative_to(folder)
        target.parent.mkdir(parents=True, exist_ok=True)
        if bi.wav_problem(src):
            with wave.open(str(src)) as r, wave.open(str(target), "wb") as w:
                w.setparams(r.getparams())
                w.writeframes(r.readframes(r.getnframes()))
        else:
            shutil.copy2(src, target)
        out.append(target.relative_to(bi.OUT).as_posix())
    patch["samples"] = out


def correct_pitch(patch: dict) -> tuple[str, int]:
    """Measure what the samples sound like against their names and relabel the
    roots to match. Returns (what happened, semitones shifted)."""
    try:
        import pitch as bl  # needs numpy
    except ImportError:
        return "not checked: numpy is not installed", 0
    off, _n = bl.measured_offset(patch)
    if off is None:
        return "not checked: could not measure the pitch", 0
    octaves = round(off / 12)
    if abs(off - 12 * octaves) <= 0.8:
        if not octaves:
            return "checked: sounds the notes its names say", 0
        bi.shift_pitch(patch, 12 * octaves)
        return f"names were {octaves} octave(s) off: shifted {12 * octaves:+d}", 12 * octaves
    fix = round(off)
    bi.shift_pitch(patch, fix)
    left = off - fix
    note = f"samples sit {off:+.2f} semitones from their names: shifted {fix:+d}"
    return (note + f", still {left:+.2f} out" if abs(left) > 0.35 else note), fix


def import_folder(folder: str | Path, name: str | None = None, measure: bool = True) -> dict:
    folder = Path(folder).expanduser().resolve()
    if not folder.is_dir():
        raise InstrumentError(f"not a folder: {folder}")
    pname = patch_name(name or folder.name)
    skipped = io.StringIO()
    with contextlib.redirect_stdout(skipped):
        mapping = bi.roots_in(folder)
    left_out = [ln.strip() for ln in skipped.getvalue().splitlines() if ln.strip()]
    if len(mapping) < MIN_FILES:
        raise InstrumentError(
            f"found {len(mapping)} WAV(s) whose names end in a note (like Strat_E2.wav); need at least {MIN_FILES}."
            + (f" Left out: {'; '.join(left_out[:3])}" if left_out else ""))

    patch = bi.build(pname, "Imported", f"Imported from {folder.name}.", mapping)
    slug = pname[len(PREFIX):]
    bundle(patch, folder, bi.SAMPLES / "user" / slug)
    problems = bi.verify(patch)
    if problems:
        shutil.rmtree(bi.SAMPLES / "user" / slug, ignore_errors=True)
        raise InstrumentError(f"the engine can't read this sample: {problems[0]}")
    pitch, shift = correct_pitch(patch) if measure else ("not checked: skipped", 0)
    bi.PRESETS.mkdir(parents=True, exist_ok=True)
    path = bi.PRESETS / f"{pname}.orpt"
    path.write_text(json.dumps(patch, indent=1))
    return {"name": pname, "path": str(path), "zones": sum(1 for s in patch["samples"] if s),
            "files": len(mapping), "left_out": left_out, "pitch": pitch, "shift": shift}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("folder", type=Path)
    ap.add_argument("--name", help="instrument name (default: the folder's name)")
    ap.add_argument("--no-measure", action="store_true", help="trust the file names; skip the pitch check")
    args = ap.parse_args()
    try:
        r = import_folder(args.folder, args.name, measure=not args.no_measure)
    except InstrumentError as err:
        print(err, file=sys.stderr)
        return 1
    thinned = f" (thinned from {r['files']} files; a patch holds 16)" if r["files"] > r["zones"] else ""
    print(f"built {r['name']}: {r['zones']} zones{thinned}\n  pitch {r['pitch']}\n  {r['path']}")
    for line in r["left_out"]:
        print(f"  left out: {line}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
