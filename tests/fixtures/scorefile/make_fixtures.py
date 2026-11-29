"""Regenerate the score-file fixtures (needs pyguitarpro; the results are committed).

    python3 tests/fixtures/scorefile/make_fixtures.py     (needs music21)

A ii-V-I in C, four bars of 4/4 with a bass line and a piano voicing per bar:
    Dm7 | G7 | Cmaj7 | Cmaj7
changes.mid, changes_named.gp5 (chord names on the first beats), changes_plain.gp5 (the notes only).
changes.musicxml is written by hand (chord symbols, a repeat and two endings).
"""
import struct
import sys
from pathlib import Path

import guitarpro as gp

OUT = Path(__file__).parent
BARS = [  # (name, bass, voicing)
    ("Dm7", 38, [53, 57, 60, 64]),
    ("G7", 43, [53, 59, 62, 65]),
    ("Cmaj7", 36, [52, 55, 59, 64]),
    ("Cmaj7", 36, [52, 55, 59, 64]),
]


def var(n: int) -> bytes:
    out = [n & 0x7F]
    n >>= 7
    while n:
        out.append((n & 0x7F) | 0x80)
        n >>= 7
    return bytes(reversed(out))


def midi() -> None:
    tpq = 480
    ev = [(0, b"\xff\x51\x03" + (500000).to_bytes(3, "big")), (0, b"\xff\x58\x04\x04\x02\x18\x08"),
          (0, b"\xff\x59\x02\x00\x00")]
    notes = []
    for i, (_, bass, voicing) in enumerate(BARS):
        t = i * 4 * tpq
        notes += [(t, t + 4 * tpq - 10, bass)] + [(t, t + 4 * tpq - 10, p) for p in voicing]
    for a, b, p in notes:
        ev += [(a, bytes([0x90, p, 80])), (b, bytes([0x80, p, 0]))]
    ev.sort(key=lambda e: e[0])
    body, last = b"", 0
    for t, data in ev:
        body += var(t - last) + data
        last = t
    body += var(0) + b"\xff\x2f\x00"
    (OUT / "changes.mid").write_bytes(b"MThd" + struct.pack(">IHHH", 6, 0, 1, tpq) + b"MTrk" + struct.pack(">I", len(body)) + body)


def gp5(named: bool) -> None:
    song = gp.Song()
    song.title, song.artist, song.tempo = "Changes", "Test", 120
    song.measureHeaders = []
    start = 960
    for i in range(4):
        h = gp.MeasureHeader()
        h.number, h.start = i + 1, start
        h.timeSignature = gp.TimeSignature(numerator=4, denominator=gp.Duration(value=4))
        song.measureHeaders.append(h)
        start += 3840
    song.tracks = []
    for n, (name, tuning) in enumerate([("Piano", [64, 59, 55, 50, 45, 40]), ("Bass", [43, 38, 33, 28])]):
        tr = gp.Track(song, n + 1)
        tr.name = name
        tr.strings = [gp.GuitarString(i + 1, v) for i, v in enumerate(tuning)]
        tr.channel = gp.MidiChannel(channel=n, effectChannel=n, instrument=0)
        tr.measures = []
        for i, h in enumerate(song.measureHeaders):
            m = gp.Measure(tr, h)
            m.voices = [gp.Voice(m), gp.Voice(m)]
            for v in m.voices:
                v.beats = []
            b = gp.Beat(m.voices[0])
            b.duration = gp.Duration(value=1)
            b.status = gp.BeatStatus.normal          # the default (empty) collapses the beats
            b.start = h.start
            pitches = BARS[i][2] if name == "Piano" else [BARS[i][1]]
            used = set()
            for p in sorted(pitches, reverse=True):          # one note per string, highest note on the highest free string
                s = next(j for j, open_ in enumerate(tr.strings) if open_.value <= p and j not in used)
                used.add(s)
                nt = gp.Note(b)
                nt.string, nt.value, nt.type = s + 1, p - tr.strings[s].value, gp.NoteType.normal
                nt.velocity = 80
                nt.effect = gp.NoteEffect()
                b.notes.append(nt)
            if named and name == "Piano":
                ch = gp.Chord(length=6)          # a plain open-shape chord, name set by us
                ch.name, ch.firstFret, ch.newFormat, ch.strings = BARS[i][0], 1, True, [3, 3, 3, 3, 5, 3]
                ch.root = ch.bass = gp.PitchClass(7)
                ch.type, ch.extension = gp.ChordType.minorSeventh, gp.ChordExtension.none
                ch.fifth = ch.ninth = ch.eleventh = ch.tonality = gp.ChordAlteration.perfect
                ch.omissions, ch.fingerings = [False] * 7, []
                ch.barres, ch.sharp, ch.show, ch.add = [gp.Barre(fret=3, start=1, end=6)], True, None, False
                b.effect.chord = ch
            m.voices[0].beats.append(b)
            r = gp.Beat(m.voices[1])                 # voice 2 is always present in GP5: a whole rest
            r.duration, r.status = gp.Duration(value=1), gp.BeatStatus.rest
            m.voices[1].beats.append(r)
            tr.measures.append(m)
        song.tracks.append(tr)
    gp.write(song, str(OUT / ("changes_named.gp5" if named else "changes_plain.gp5")))


if __name__ == "__main__":
    midi()
    gp5(True)
    gp5(False)
    print("wrote", sorted(p.name for p in OUT.iterdir()))
