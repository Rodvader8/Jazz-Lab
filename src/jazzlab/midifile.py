"""A project's notes as a Standard MIDI File: one track per part, exactly as played.

Written by hand rather than through a library - the format needs about forty
lines, and the app's environment stays as it is. Timing is the project's own,
not rounded to a grid: a style's parts carry a real player's timing,
and lining it up is the notation program's job (MuseScore's MIDI import can).
"""
from __future__ import annotations

import struct
from pathlib import Path

PPQ = 480                    # ticks per quarter note

# The built-in comping writes drums in the Jazz Kit's pad order (36 kick, 37
# snare, 38 brush snare, 39 pedal hat, 40 closed hat, 41 ride, 42 ride bell,
# 43 brush ride). General MIDI numbers, so any program shows the right drum.
JAZZ_KIT_TO_GM = {36: 36, 37: 38, 38: 38, 39: 44, 40: 42, 41: 51, 42: 53, 43: 51}

DRUM_CHANNEL = 9             # channel 10, counted from 1
GUITAR = 26                  # General MIDI's jazz guitar


def program(name: str, patch: str) -> int:
    """The General MIDI sound nearest the part, so it sounds right on opening."""
    both = f"{name} {patch}".lower()
    for word, number in (("rhodes", 4), ("electric piano", 4), ("organ", 16), ("vibe", 11),
                         ("guitar", 26), ("string", 48), ("electric bass", 33), ("bass", 32)):
        if word in both:
            return number
    return 0                 # acoustic grand piano


def _vlq(n: int) -> bytes:
    out = [n & 0x7F]
    n >>= 7
    while n:
        out.append(0x80 | (n & 0x7F))
        n >>= 7
    return bytes(reversed(out))


def _chunk(events: list[tuple[int, int, bytes]]) -> bytes:
    """(tick, order, message) -> an MTrk chunk. Note-offs sort before note-ons
    on the same tick, so a repeated note is cut and struck again, not merged."""
    body, now = b"", 0
    for tick, _, msg in sorted(events, key=lambda e: (e[0], e[1])):
        body += _vlq(tick - now) + msg
        now = tick
    body += b"\x00\xff\x2f\x00"
    return b"MTrk" + struct.pack(">I", len(body)) + body


def _text(kind: int, text: str) -> bytes:
    raw = text.encode("utf-8")
    return bytes([0xFF, kind]) + _vlq(len(raw)) + raw


def for_notation(beats: float) -> float:
    """A time in beats, lined up the way a chart writes it: swing read back to
    straight eighths (the swung upbeat, two thirds into the beat, becomes the
    written "and"), then put on the nearest eighth. A player's timing, a few
    ticks either side of the beat, becomes the note it means."""
    beat = int(beats // 1)
    within = beats - beat
    straight = within * 0.75 if within <= 2 / 3 else 0.5 + (within - 2 / 3) * 1.5
    return beat + round(straight * 2) / 2


def write(project: dict, path: Path, tempo: float, title: str = "", notation: bool = False) -> list[dict]:
    """Write `project` to `path`. Returns one {name, channel, notes} per part.

    With `notation`, every start and end is lined up by for_notation(), so a
    notation program shows eighths and quarters rather than the player's
    timing to the 32nd, and the comping is marked as guitar so it lands on one
    staff, ready for tab. It plays back straight unless a Swing marking is added."""
    place = for_notation if notation else (lambda b: b)
    devices = {d["id"]: d for d in project["rack"]["devices"]}
    num, den = project.get("time_sig_num", 4), project.get("time_sig_denom", 4)
    conductor = [
        (0, 0, _text(0x03, title or "Jazz Lab")),
        (0, 0, b"\xff\x51\x03" + int(round(60_000_000 / tempo)).to_bytes(3, "big")),
        (0, 0, b"\xff\x58\x04" + bytes([num, max(0, den.bit_length() - 1), 24, 8])),
    ]
    chunks, parts, channel = [_chunk(conductor)], [], 0
    for track in project["song"]["tracks"]:
        device = devices.get(track["device"], {})
        name = (device.get("custom_name") or device.get("patch_name") or "Part").split(" (")[0]
        patch = device.get("patch_name") or ""
        drums = device.get("kind") == "DrumSampler" or name.lower().startswith("drum")
        remap = JAZZ_KIT_TO_GM if device.get("kind") == "DrumSampler" and patch == "Jazz Kit" else {}
        if drums:
            ch = DRUM_CHANNEL
        else:
            ch = channel
            channel += 1 + (channel + 1 == DRUM_CHANNEL)
        events = [(0, 0, _text(0x03, name))]
        if not drums:
            sound = program(name, patch)
            if notation and sound in (0, 4):
                # The comping as jazz guitar: a notation program then puts every
                # note on one guitar staff, ready for tab, instead of splitting
                # it over a piano's two staves.
                sound = GUITAR
            events.append((0, 0, bytes([0xC0 | ch, sound])))
        by_key: dict[int, list[list[int]]] = {}
        for clip in track["clips"]:
            for n in clip["notes"]:
                key = remap.get(n["key"], n["key"])
                if not 0 <= key <= 127:
                    continue
                start = clip.get("start", 0) + n["start"]
                on = round(place(start) * PPQ)
                off = round(place(start + n["length"]) * PPQ)
                if notation:
                    off = max(off, on + PPQ // 2)         # nothing shorter than an eighth
                off = max(on + 1, off)
                vel = max(1, min(127, round(n["velocity"] * 127)))
                by_key.setdefault(key, []).append([on, off, vel])
        if notation and not drums:
            # A tab track holds one rhythm per chord: every note of a chord
            # ends together, at its longest note or the next chord, whichever
            # comes first. Notes of one chord ending at different times, or
            # still ringing under the next, made TuxGuitar fill the bar with
            # 64th rests. The notes themselves are left as played.
            onsets = sorted({n[0] for notes in by_key.values() for n in notes})
            longest: dict[int, int] = {}
            for notes in by_key.values():
                for on, off, _ in notes:
                    longest[on] = max(longest.get(on, 0), off)
            after = dict(zip(onsets, onsets[1:]))
            for notes in by_key.values():
                for n in notes:
                    n[1] = min(longest[n[0]], after.get(n[0], longest[n[0]]))
        count = 0
        for key, notes in by_key.items():
            notes.sort()
            # One key, one channel: a note struck again while it still rings
            # ends where the new one starts. Left overlapping, the first
            # note-off would silence both and a notation import mis-reads them.
            kept = []
            for note in notes:
                if kept and kept[-1][0] == note[0]:
                    kept[-1][1] = max(kept[-1][1], note[1])    # the same note twice: once
                    continue
                if kept and kept[-1][1] > note[0]:
                    kept[-1][1] = note[0]
                kept.append(note)
            for on, off, vel in kept:
                events.append((on, 2, bytes([0x90 | ch, key, vel])))
                events.append((off, 1, bytes([0x80 | ch, key, 0])))
            count += len(kept)
        chunks.append(_chunk(events))
        parts.append({"name": name, "channel": ch + 1, "notes": count})
    header = b"MThd" + struct.pack(">IHHH", 6, 1, len(chunks), PPQ)
    Path(path).write_bytes(header + b"".join(chunks))
    return parts
