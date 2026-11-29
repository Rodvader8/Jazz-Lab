#!/usr/bin/env python3
"""How good is `scorefile.infer_chords`? Measured on Guitar Pro files that carry chord names.

Those names are ground truth: the inference is run on the notes alone (names
ignored) and compared, at the beat each name sits on, with the chord it found.
Scored on the root, and on the chord's family (major, dominant, minor, half-
diminished/diminished, other), because Jazz Lab voices 21 qualities and a "m9" read as
"m7" is the right chord for it.

    python3 tools/check_chord_inference.py --dir DIR [--verbose]

Needs pyguitarpro. The files are only read.
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))
from jazzlab import scorefile as S  # noqa: E402



def family(symbol: str) -> str:
    m = re.match(r"[A-G][#b]?(.*)", symbol.split("/")[0])
    q = m.group(1) if m else ""
    if q.startswith(("h", "o")):
        return "dim"
    if q.startswith("-"):
        return "min"
    if q.startswith("^"):
        return "maj"
    if re.match(r"^(7|9|11|13)", q) or q.startswith("sus"):
        return "dom"
    if q.startswith("+"):
        return "aug"
    return "maj"                       # a bare triad or a 6


def root_pc(symbol: str) -> int:
    m = re.match(r"([A-G])([#b]?)", symbol)
    return S._root_pc(m.group(1), m.group(2))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dir", type=Path, required=True, help="a folder of score files to check")
    ap.add_argument("--min-chords", type=int, default=8, help="only files with at least this many named chords")
    ap.add_argument("--verbose", action="store_true")
    args = ap.parse_args()
    files = sorted(p for p in args.dir.rglob("*") if p.suffix.lower() in (".gp3", ".gp4", ".gp5"))
    if not files:
        print(f"no Guitar Pro 3-5 files under {args.dir}", file=sys.stderr)
        return 1
    tot = root_ok = fam_ok = both_ok = used = 0
    for f in files:
        try:
            sc = S.read_score(f)
        except S.ScoreError:
            continue
        if len(sc.chords) < args.min_chords or not sc.notes:
            continue
        found = S.infer_chords(sc)
        if not found:
            continue
        n = r = fa = 0
        for t, truth in sc.chords:
            got = next((c for tt, c in reversed(found) if tt <= t + 1e-6), found[0][1])
            n += 1
            r += root_pc(got) == root_pc(truth)
            fa += family(got) == family(truth)
            both_ok += root_pc(got) == root_pc(truth) and family(got) == family(truth)
            if args.verbose and root_pc(got) != root_pc(truth):
                print(f"    {f.stem[:30]:30} {truth:10} -> {got}")
        used += 1
        tot += n; root_ok += r; fam_ok += fa
        print(f"  {f.stem[:44]:44} {n:3d} chords  root {100 * r / n:5.1f}%  family {100 * fa / n:5.1f}%")
    if not tot:
        print("no file had enough named chords")
        return 1
    print(f"\n{used} files, {tot} named chords: root {100 * root_ok / tot:.1f}%, family {100 * fam_ok / tot:.1f}%, "
          f"both {100 * both_ok / tot:.1f}%")
    return 0


if __name__ == "__main__":
    sys.exit(main())
