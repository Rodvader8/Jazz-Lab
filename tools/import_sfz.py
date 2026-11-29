#!/usr/bin/env python3
"""Build a Multi Sampler patch from an SFZ instrument.

SFZ is the plain-text format most free sample sets ship in: each <region> names
a sample, the keys it covers, the note it was recorded at and the velocities it
answers. The engine's Multi Sampler holds 16 zones, so this takes one velocity
layer (the one that answers `--velocity`), keeps up to 16 sample points across
the keyboard, and uses a region's round-robin takes as the zone's alternates.

FLAC samples are converted to 16-bit WAV with ffmpeg, because the engine reads
WAV. Every sample is decoded before the patch is written.

    python3 tools/import_sfz.py SET.sfz --name "Electric Piano" --category Keys \\
        --description "1977 stage piano" [--velocity 80] [--source-name jrhodes3d]
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import patches as P  # noqa: E402

NOTE = {"c": 0, "d": 2, "e": 4, "f": 5, "g": 7, "a": 9, "b": 11}
_TOKEN = re.compile(r"<(\w+)>|(\w+)=")


def key_number(value: str) -> int:
    """SFZ keys are numbers or names ("F1", "Bb3", "c#4"); C4 is 60."""
    value = value.strip()
    if value.lstrip("-").isdigit():
        return int(value)
    m = re.fullmatch(r"([A-Ga-g])([#b]?)(-?\d+)", value)
    if not m:
        raise ValueError(f"not a key: {value!r}")
    pc = NOTE[m.group(1).lower()] + {"#": 1, "b": -1, "": 0}[m.group(2)]
    return pc + (int(m.group(3)) + 1) * 12


def parse(path: Path) -> list[dict]:
    """Every <region>, with the opcodes it inherits from <global>, <master> and <group>."""
    text = "\n".join(line.split("//", 1)[0] for line in path.read_text(errors="replace").splitlines())
    levels = {"global": {}, "master": {}, "group": {}}
    control: dict[str, str] = {}
    regions: list[dict] = []
    current: dict[str, str] | None = None
    header = None
    pos = 0
    tokens = list(_TOKEN.finditer(text))
    for i, m in enumerate(tokens):
        end = tokens[i + 1].start() if i + 1 < len(tokens) else len(text)
        if m.group(1):
            header = m.group(1).lower()
            if header == "region":
                current = {}
                regions.append(current)
            else:
                current = None
                if header in levels:
                    levels[header] = {}
                    if header == "global":
                        levels["master"], levels["group"] = {}, {}
                    if header == "master":
                        levels["group"] = {}
            continue
        opcode, value = m.group(2), text[m.end():end].strip()
        if opcode == "sample":                    # sample paths may hold spaces
            value = value.split("\n")[0].strip()
        else:
            value = value.split()[0] if value.split() else ""
        if header == "region" and current is not None:
            current[opcode] = value
            current["_inherited"] = {**levels["global"], **levels["master"], **levels["group"]}
        elif header == "control":
            control[opcode] = value
        elif header in levels:
            levels[header][opcode] = value
        pos = end
    out = []
    base = path.parent / control.get("default_path", "")
    for r in regions:
        merged = {**r.pop("_inherited", {}), **r}
        if "sample" not in merged:
            continue
        sample = (base / merged["sample"].replace("\\", "/")).resolve()
        center = merged.get("pitch_keycenter", merged.get("key"))
        if center is None:
            continue
        out.append({
            "sample": sample,
            "root": key_number(center),
            "lokey": key_number(merged.get("lokey", merged.get("key", "0"))),
            "hikey": key_number(merged.get("hikey", merged.get("key", "127"))),
            "lovel": int(merged.get("lovel", 1)),
            "hivel": int(merged.get("hivel", 127)),
            # Round robins are numbered by seq_position, or ordered by their random range.
            "seq": int(merged["seq_position"]) if "seq_position" in merged
                   else round(float(merged.get("lorand", 0)) * 100) + 1,
        })
    return out


def layer(regions: list[dict], velocity: int) -> dict[int, list[Path]]:
    """Root note -> samples (first take, then round robins) for one velocity."""
    hits = [r for r in regions if r["lovel"] <= velocity <= r["hivel"]]
    # Crossfaded layers overlap, so two layers can answer the same velocity: keep,
    # for each root and take, the layer whose range is centred nearest to it.
    best: dict[tuple[int, int], dict] = {}
    for r in hits:
        k = (r["root"], r["seq"])
        off = abs((r["lovel"] + r["hivel"]) / 2 - velocity)
        if k not in best or off < abs((best[k]["lovel"] + best[k]["hivel"]) / 2 - velocity):
            best[k] = r
    by_root: dict[int, list[tuple[int, Path]]] = {}
    for (root, seq), r in best.items():
        by_root.setdefault(root, []).append((seq, r["sample"]))
    return {root: [p for _, p in sorted(takes)] for root, takes in sorted(by_root.items())}


def as_wav(sample: Path, staging: Path, source: Path) -> Path:
    """The sample as a 16-bit WAV under `staging`, keeping its path inside `source`."""
    rel = sample.relative_to(source)
    if sample.suffix.lower() == ".wav" and not P.wav_problem(sample):
        dest = staging / rel
        if not dest.exists():
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(sample, dest)
        return dest
    dest = (staging / rel).with_suffix(".wav")
    if not dest.exists():
        dest.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-i", str(sample),
                        "-c:a", "pcm_s16le", str(dest)], check=True)
    return dest


def build(sfz: Path, name: str, category: str, description: str, velocity: int,
          source_name: str, staging: Path, exclude: str = "", gain: float = 1.0) -> dict:
    regions = parse(sfz)
    if exclude:                    # e.g. a bass set's string-noise samples
        regions = [r for r in regions if not re.search(exclude, r["sample"].name)]
    mapping = layer(regions, velocity)
    if len(mapping) < 2:
        raise SystemExit(f"{sfz.name}: only {len(mapping)} sample point(s) at velocity {velocity}")
    used = [p for takes in mapping.values() for p in takes]
    source = Path(os.path.commonpath([str(sfz.parent.resolve()), *map(str, used)]))
    roots = P.thin(sorted(mapping), P.ZONES)
    first = {root: as_wav(mapping[root][0], staging, source) for root in roots}
    patch = P.build(name, category, description, first)
    for i in range(len(roots)):                # zone gain: sets level against the other instruments
        patch["params"][i * P.ZONE_FIELDS + 5] = gain
    # Round-robin takes become the zone's two alternates.
    for i, root in enumerate(roots):
        for alt, take in enumerate(mapping[root][1:3], start=1):
            patch["samples"][P.ZONES + i * 2 + alt - 1] = str(as_wav(take, staging, source))
    dest_root = P.SAMPLES / source_name
    patch["samples"] = [None if s is None else
                        _bundle(Path(s), staging, dest_root) for s in patch["samples"]]
    problems = P.verify(patch)
    if problems:
        raise SystemExit(f"{name}: " + "; ".join(problems[:4]))
    return patch


def _bundle(path: Path, staging: Path, dest_root: Path) -> str:
    dest = dest_root / path.relative_to(staging)
    if not dest.exists() or dest.stat().st_size != path.stat().st_size:
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, dest)
    return dest.relative_to(P.OUT).as_posix()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("sfz", type=Path)
    ap.add_argument("--name", required=True)
    ap.add_argument("--category", required=True)
    ap.add_argument("--description", default="")
    ap.add_argument("--velocity", type=int, default=80, help="which velocity layer to take")
    ap.add_argument("--source-name", required=True, help="folder name under instruments/samples/")
    ap.add_argument("--exclude", default="", help="regex of sample names to leave out")
    ap.add_argument("--gain", type=float, default=1.0, help="zone gain, to sit level with the other instruments")
    ap.add_argument("--staging", type=Path, default=Path("/tmp/jazz-lab-sfz-staging"))
    args = ap.parse_args()
    patch = build(args.sfz, args.name, args.category, args.description, args.velocity,
                  args.source_name, args.staging / args.source_name, args.exclude, args.gain)
    P.PRESETS.mkdir(parents=True, exist_ok=True)
    out = P.PRESETS / f"{args.name}.orpt"
    out.write_text(json.dumps(patch, indent=1))
    zones = sum(1 for s in patch["samples"][:P.ZONES] if s)
    alts = sum(1 for s in patch["samples"][P.ZONES:] if s)
    print(f"{args.name}: {zones} zones, {alts} round-robin takes, every sample decoded -> {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
