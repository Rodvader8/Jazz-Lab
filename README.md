# Jazz Lab

Learn jazz tunes by playing them. Read the changes, see the scale over every
chord on a guitar neck or a keyboard, and play along with a band that follows
the form.

Built by Rod Fernandez with Claude Code. https://rodfernandezdesign.com

## What it does

- Every chord shows its symbol, its scale and its function (ii7, V7/IV, ...), and key changes are marked.
- A band (comping, bass, drums) plays any tune at any tempo, in any key, with any section looped.
- Mute a part to play it yourself, choose each part's instrument, and set its level.
- Drills hide the chords or the analysis so you can work them out, then check.
- Substitutions and negative harmony, with an A/B to hear each one.
- Import your own charts: iReal Pro playlists, chord-grid PDFs, MusicXML, MIDI and Guitar Pro files.
- Export the band as audio, as MIDI, or as Guitar Pro tab.

## Install (Linux)

Needs Python 3.10+ with `venv`, Rust 1.85+, and `libasound2-dev` with `pkg-config`.

```bash
./install.sh --desktop
```

Then open **Jazz Lab** from your app grid, or run `./jazz-lab` and go to http://127.0.0.1:8744

## Licence

Apache License 2.0. See `LICENSE` and `NOTICE`.

Jazz Lab is provided as is. Keep your system and Jazz Lab up to date.
