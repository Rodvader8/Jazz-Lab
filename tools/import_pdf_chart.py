#!/usr/bin/env python3
"""Import a chord-grid chart (a PDF with a text layer, or a text file) into Jazz Lab.

The chart must write its bars out: | Dm7 | G7 | Cmaj7 | ... A scan, a handwritten
page, or a scanned fake-book page whose barlines are drawn rather than typed has no
such text and is refused with a reason. Reading a PDF needs pdftotext
(sudo apt install poppler-utils).

    python3 tools/import_pdf_chart.py chart.pdf              # read, report, write to data/imported/
    python3 tools/import_pdf_chart.py chart.txt --dry-run    # read and report only
    python3 tools/import_pdf_chart.py chart.pdf --build      # also make the .orsn
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))
sys.path.insert(0, str(ROOT / "tools"))
from jazzlab import ireal, pdfchart  # noqa: E402

OUT = ROOT / "data" / "imported"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("source", type=Path, help="a PDF, or a text file holding the chart")
    ap.add_argument("--out", type=Path, default=OUT, help=f"where to write (default {OUT})")
    ap.add_argument("--dry-run", action="store_true", help="report only, write nothing")
    ap.add_argument("--build", action="store_true", help="also build a playable project in projects/")
    args = ap.parse_args()
    try:
        if args.source.suffix.lower() == ".pdf":
            song = pdfchart.read_pdf(args.source)
        else:
            song = pdfchart.parse_text(args.source.read_text(encoding="utf-8", errors="replace"), str(args.source))
    except (pdfchart.ChartError, OSError) as err:
        print(f"could not read {args.source}: {err}", file=sys.stderr)
        return 1
    print(ireal.summary(song))
    if args.dry_run:
        return 0
    written = ireal.save_songs([song], args.out)
    print(f"wrote {written[0]}")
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
