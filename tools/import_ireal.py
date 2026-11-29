#!/usr/bin/env python3
"""Import iReal Pro charts into Jazz Lab.

Takes an irealb:// or irealbook:// link, or a file holding them (an exported
playlist .html, a .txt, anything with the links in it). Prints what it read,
song by song, and writes each tune to data/imported/ in the same shape as
the Library's own charts. Nothing is dropped quietly: problems are printed and kept
in each song's "import_report".

    python3 tools/import_ireal.py playlist.html
    python3 tools/import_ireal.py 'irealb://...' --build      # also make the .orsn
    python3 tools/import_ireal.py playlist.html --dry-run      # read and report only
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))
sys.path.insert(0, str(ROOT / "tools"))
from jazzlab import ireal  # noqa: E402

OUT = ROOT / "data" / "imported"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("source", help="an iReal link, or a file containing links")
    ap.add_argument("--out", type=Path, default=OUT, help=f"where to write (default {OUT})")
    ap.add_argument("--dry-run", action="store_true", help="report only, write nothing")
    ap.add_argument("--build", action="store_true",
                    help="also build each tune into a playable project in projects/")
    ap.add_argument("--quiet", action="store_true", help="totals only, no per-song lines")
    args = ap.parse_args()

    src = args.source
    path = Path(src)
    if not src.startswith("irealb") and path.exists():
        text = path.read_text(encoding="utf-8", errors="replace")
    else:
        text = src
    result = ireal.read_charts(text)

    for song in result["songs"]:
        if not args.quiet:
            print(ireal.summary(song))
    for fail in result["failed"]:
        print(f"FAILED {fail['title']!r}: {fail['error']}")

    songs = result["songs"]
    with_problems = [s for s in songs if s["import_report"]["problems"]]
    names = ", ".join(result["playlists"]) or "no playlist name"
    print(f"\n{len(songs)} read ({names}), {len(result['failed'])} could not be read, "
          f"{len(with_problems)} read with problems")

    if args.dry_run or not songs:
        return 0 if songs else 1
    written = ireal.save_songs(songs, args.out)
    print(f"wrote {len(written)} file(s) to {args.out}")

    if args.build:
        import json
        import build_project
        built = 0
        for song in songs:
            target = build_project.OUT_DIR / f"{ireal.safe_name(song['title'])}_ireal.orsn"
            project = build_project.build(song, song["tempo"])
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(json.dumps(project, indent=1))
            built += 1
        print(f"built {built} project(s) in {build_project.OUT_DIR}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
