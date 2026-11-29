#!/usr/bin/env python3
"""Build the Drum Sampler kits from the free-licence sample sets.

A kit has eight channels, played by MIDI notes 36-43, and each channel holds a
sample plus two round-robin takes. The jazz kits share one note map, so a style
can swap brushes for sticks without rewriting its drum part:

    36 kick  37 snare  38 brush snare / cross-stick  39 hat pedal
    40 hat closed  41 ride  42 ride bell  43 brush ride / crash

The Latin Percussion kit has its own map (see LATIN below).

    python3 tools/build_kits.py --source ~/Projects/jazz-lab-sounds-src

The source folder holds each set as downloaded (05-swirly-drums,
06-virtuosity-drums, 09-vcsl-percussion). FLAC is converted to 16-bit WAV.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import import_sfz as S  # noqa: E402
import patches as P  # noqa: E402

SWIRLY = "05-swirly-drums/Samples"
VIRT = "06-virtuosity-drums/Samples/room"
VCSL = "09-vcsl-percussion"

# label, sample globs (first match is the main take, the next two are round robins),
# level, decay (seconds), choke. Only the hats choke each other. Levels are set so
# each sound sits where a jazz balance wants it, measured against each other.
BRUSHES = [
    ("Kick",          [f"{VIRT}/kick/room_kick_snoff_vl3_*"],                 6.50, 0.9, False),
    ("Snare",         [f"{SWIRLY}/snare_main/snare_hit_vl6_rr*_top.wav"],    7.70, 1.2, False),
    ("Brush Snare",   [f"{SWIRLY}/snare_stir/stir_dl2_rr*.wav"],             2.80, 2.0, False),
    ("Hi-hat Pedal",  [f"{SWIRLY}/hat_foot/hh_foot_vl4_rr*.wav"],            0.85, 0.35, True),
    ("Hi-hat Closed", [f"{SWIRLY}/hat_closed/hh_closed_vl6_rr*.wav"],        2.90, 0.40, True),
    ("Ride",          [f"{SWIRLY}/ride/ride_vl8_rr*.wav"],                   2.50, 5.0, False),
    ("Ride Bell",     [f"{SWIRLY}/ride/ride_vl12_rr*.wav"],                  2.70, 5.0, False),
    ("Brush Ride",    [f"{SWIRLY}/ride/ride_vl5_rr*.wav"],                   3.20, 3.0, False),
]
STICKS = [
    ("Kick",          [f"{VIRT}/kick/room_kick_snoff_vl3_*"],                 6.50, 0.9, False),
    ("Snare",         [f"{VIRT}/snare/room_snare_center_vl24.*", f"{VIRT}/snare/room_snare_center_vl25.*",
                       f"{VIRT}/snare/room_snare_center_vl26.*"],             2.60, 1.2, False),
    ("Cross-stick",   [f"{VIRT}/snare/room_snare_crossstick_vl10.*"],          4.70, 0.8, False),
    ("Hi-hat Pedal",  [f"{VIRT}/hh/room_hh_pedal_vl2_*"],                     2.80, 0.35, True),
    ("Hi-hat Closed", [f"{VIRT}/hh/room_hh_closed_vl3_*"],                    4.40, 0.40, True),
    ("Ride",          [f"{VIRT}/ride/room_ride_ride_vl2_*"],                  2.20, 5.0, False),
    ("Ride Bell",     [f"{VIRT}/ride/room_ride_bell_vl2_*"],                  3.70, 5.0, False),
    ("Crash",         [f"{VIRT}/crash/room_crash_crash_vl2_*"],               1.00, 5.0, False),
]
# 36 surdo  37 cross-stick  38 pandeiro  39 agogo high  40 agogo low
# 41 shaker  42 cabasa  43 tamborim
LATIN = [
    ("Surdo",         [f"{VCSL}/**/BDrumNew_hit_v3_rr*_Sum.wav"],            2.60, 1.5, False),
    ("Cross-stick",   [f"{VCSL}/**/Snare4_Xstick_v2_rr*_Mid.wav"],           5.40, 0.8, False),
    ("Pandeiro",      [f"{VCSL}/**/Tamb1_Hit_v2_rr*_Mid.wav", f"{VCSL}/**/Tamb1_Hit_v1_rr*_Mid.wav"], 1.60, 0.8, False),
    ("Agogo High",    [f"{VCSL}/**/Agogo_High_v2_rr*_Mid.wav"],              3.60, 1.0, False),
    ("Agogo Low",     [f"{VCSL}/**/Agogo_Low_v2_rr*_Mid.wav"],               1.40, 1.0, False),
    ("Shaker",        [f"{VCSL}/**/Mid_ShakerHighFaster_Up_rr*.wav",
                       f"{VCSL}/**/Mid_ShakerHighFaster_Down_rr*.wav"],      2.20, 0.5, False),
    ("Cabasa",        [f"{VCSL}/**/Cabasa1_Hit_rr*_Mid.wav"],                1.90, 0.5, False),
    ("Tamborim",      [f"{SWIRLY}/tom_vhi/tom_vhi_vl6_rr*.wav", f"{SWIRLY}/tom_vhi/*.wav"], 2.60, 0.6, False),
]
KITS = [
    ("Brushes Kit", BRUSHES, "Jazz kit played with brushes. Swirly Drums by Karoryfer and a Virtuosity Drums kick (both CC0)."),
    ("Sticks Kit", STICKS, "Jazz kit played with sticks. Virtuosity Drums by Versilian Studios and Karoryfer (CC0)."),
    ("Latin Percussion", LATIN, "Surdo, cross-stick, pandeiro, agogo, shaker, cabasa and tamborim stand-ins. "
                                "VCSL (CC0) and Swirly Drums (CC0)."),
]


def takes(source: Path, globs: list[str]) -> list[Path]:
    found: list[Path] = []
    for pattern in globs:
        for p in sorted(source.glob(pattern)):
            if p not in found:
                found.append(p)
    return found[:3]


def build_kit(name: str, spec: list, description: str, source: Path, staging: Path) -> list[str]:
    params = [0.0] * (P.KIT_CHANNELS * P.KIT_STEPS)    # empty pattern, played by MIDI
    samples: list[str | None] = [None] * P.KIT_SLOTS
    lines = []
    for ch, (label, globs, level, decay, choke) in enumerate(spec):
        params += [level, 0.0, decay, 1.0 if choke else 0.0]
        found = takes(source, globs)
        if not found:
            raise SystemExit(f"{name} / {label}: nothing matches {globs}")
        for alt, path in enumerate(found):
            wav = S.as_wav(path, staging, source)
            samples[P.channel_slot(ch, alt)] = S._bundle(wav, staging, P.SAMPLES / "kits")
        lines.append(f"  note {36 + ch}  {label:<14} {found[0].name} (+{len(found) - 1} takes)")
    params += [0.0, float(P.KIT_STEPS)]               # resolution 1/16, 32 steps
    assert len(params) == P.KIT_PARAMS
    labels = ", ".join(label.lower() for label, *_ in spec)
    patch = {"version": 1, "kind": "DrumSampler", "name": name, "category": "Drums",
             "description": f"{description} Notes 36-43: {labels}.",
             "params": params, "samples": samples}
    problems = P.verify(patch)
    if problems:
        raise SystemExit(f"{name}: " + "; ".join(problems[:4]))
    P.KIT_PRESETS.mkdir(parents=True, exist_ok=True)
    (P.KIT_PRESETS / f"{name}.orpt").write_text(json.dumps(patch, indent=1))
    kit = {"version": 1, "kind": "DrumSampler", "params_offset": P.KIT_PARAMS_OFFSET,
           "params": params[P.KIT_PARAMS_OFFSET:P.KIT_PARAMS_OFFSET + P.KIT_CHANNELS * 4],
           "samples": samples}
    (P.KIT_PRESETS / f"{name}.orkit").write_text(json.dumps(kit, indent=1))
    return lines


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--source", type=Path, required=True)
    ap.add_argument("--staging", type=Path, default=Path("/tmp/jazz-lab-kit-staging"))
    args = ap.parse_args()
    source = args.source.expanduser().resolve()
    for name, spec, description in KITS:
        lines = build_kit(name, spec, description, source, args.staging)
        print(f"{name}: every sample decoded")
        print("\n".join(lines))
    return 0


if __name__ == "__main__":
    sys.exit(main())
