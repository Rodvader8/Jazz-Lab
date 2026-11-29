#!/usr/bin/env python3
"""Import a MusicXML, MIDI or Guitar Pro (3-5) file into Jazz Lab.

Chord symbols in the file are used as written. A file without any (most MIDI files, most
tabs) has its chords worked out from the notes, which is a good guess on a rhythm section
and a poor one on a single melody line: check the result. See tools/check_chord_inference.py
for how good the guess is. Guitar Pro needs pyguitarpro.

    python3 tools/import_score.py song.musicxml
    python3 tools/import_score.py tab.gp5 --infer      # ignore the file's chord names, use the notes
    python3 tools/import_score.py song.mid --dry-run   # read and report only
    python3 tools/import_score.py song.mid --build     # also make the .orsn
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))
sys.path.insert(0, str(ROOT / "tools"))
from jazzlab import ireal, scorefile  # noqa: E402

OUT = ROOT / "data" / "imported"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("source", type=Path)
    ap.add_argument("--infer", action="store_true", help="work chords out from the notes even if the file names some")
    ap.add_argument("--out", type=Path, default=OUT, help=f"where to write (default {OUT})")
    ap.add_argument("--dry-run", action="store_true", help="report only, write nothing")
    ap.add_argument("--build", action="store_true", help="also build a playable project in projects/")
    args = ap.parse_args()
    try:
        song = scorefile.read_file(args.source, force_infer=args.infer)
    except (scorefile.ScoreError, OSError) as err:
        print(f"could not read {args.source}: {err}", file=sys.stderr)
        return 1
    print(ireal.summary(song))
    if args.dry_run:
        return 0
    print(f"wrote {ireal.save_songs([song], args.out)[0]}")
    if args.build:
        import json
        import build_project
        target = build_project.OUT_DIR / f"{ireal.safe_name(song['title'])}_ireal.orsn"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(json.dumps(build_project.build(song, song["tempo"]), indent=1))
        print(f"built {target}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
