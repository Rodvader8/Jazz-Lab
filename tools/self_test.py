#!/usr/bin/env python3
"""Render one note of every instrument through the audio engine, offline.

Proves the engine runs on this machine and every instrument's samples load and
make sound. Plays nothing aloud. Exit code 1 if anything fails.

    python3 tools/self_test.py
"""
from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import wave
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import build_project as B  # noqa: E402

PLAYER = ROOT / "player" / "target" / "release" / "jazz-lab-player"


def one_note(patch_file: Path, tmp: Path) -> str | None:
    """None if the instrument plays, else what went wrong."""
    patch = json.loads(patch_file.read_text())
    drum = patch["kind"] == "DrumSampler"
    song = {"title": "self test", "key": "C", "bars": 1, "meter": "4/4", "chords": [
        {"beat": 0, "beats": 4, "symbol": "C", "root": "C", "quality": "", "bass": None, "scale": "Ionian",
         "function": "I", "key": "C"}]}
    project = B.build(song, 120)
    slot = 2 if drum else 0
    device = project["rack"]["devices"][slot]
    device["params"], device["samples"] = patch["params"], patch["samples"]
    for i, track in enumerate(project["song"]["tracks"]):
        track["clips"][0]["notes"] = ([{"key": 36 if drum else 60, "start": 0, "length": 1, "velocity": 0.8}]
                                      if i == slot else [])
    path, wav = tmp / "t.orsn", tmp / "t.wav"
    path.write_text(json.dumps(project))
    run = subprocess.run([str(PLAYER), "--render", str(path), str(wav), "1"], cwd=ROOT / "instruments",
                         capture_output=True, text=True)
    if not wav.exists():
        return (run.stdout + run.stderr).strip()[-200:] or "no audio written"
    with wave.open(str(wav)) as w:
        frames = w.readframes(w.getnframes())
    return None if any(frames) else "silent"


def main() -> int:
    if not PLAYER.exists():
        print("  the audio engine is not there yet: run ./install.sh")
        return 1
    bad = 0
    with tempfile.TemporaryDirectory() as tmp:
        for patch_file in sorted((ROOT / "instruments").glob("*/*.orpt")):
            problem = one_note(patch_file, Path(tmp))
            if problem:
                bad += 1
                print(f"  FAILED   {patch_file.stem}: {problem}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
