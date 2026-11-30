# Jazz Lab

Learn jazz tunes by playing them. Read the changes, see the scale over every
chord on a guitar neck or a keyboard, and play along with a band that follows
the form.

Built by Rod Fernandez with Claude Code. https://rodfernandezdesign.com

## What it does

- Every chord shows its symbol, its scale and its function (ii7, V7/IV, ...), and key changes are marked.
- A band plays any tune at any tempo, in any key, with any section looped, in one of five styles:
  - **Modern Comp**: sparse, displaced comping, the root left to the bass
  - **Bright Trio**: busier hard-bop piano-trio comping
  - **Organ Trio**: close organ chords over a walking left hand
  - **Bossa Nova**: nylon guitar, the bass on the thumb, the chords in the bossa figure
  - **Samba**: the partido alto, felt in half, with surdo, tamborim and agogo (tambourine or hi-hat)
- Mute a part to play it yourself, choose each part's instrument, and set its level.
- Drills hide the chords or the analysis so you can work them out, then check.
- Hard-bop substitutions (sus ii-Vs, upper-structure triads, side-slipped ii-Vs, Coltrane changes and more) and negative harmony, with an A/B to hear each one.
- Starter tunes to begin with: blues, minor blues, rhythm changes, a ballad form, ii-V-I drills in every key, a turnaround, a modal vamp and a bossa form.
- Import your own charts: iReal Pro playlists, chord-grid PDFs, MusicXML, MIDI and Guitar Pro files. Every chart gets its key areas, functions and scales worked out.
- Export the band as audio, as MIDI, or as Guitar Pro tab.

## Install (Linux)

Needs Python 3.10+ with `venv`, and `curl`.

```bash
git clone https://github.com/Rodvader8/Jazz-Lab.git
cd Jazz-Lab
./install.sh --desktop
```

The installer downloads the audio engine and the instruments (about 95 MB)
from the latest release, checks them, and runs a self-test. Then open
**Jazz Lab** from your app grid, or run `./jazz-lab` and go to
http://127.0.0.1:8744

If the prebuilt engine won't run on your system, the installer builds it from
source instead, which needs Rust (https://rustup.rs) and
`libasound2-dev pkg-config`.

## Get more tunes

iReal Pro's free playlists work straight away: Jazz 1460, Brazilian 220 and
more at https://www.irealpro.com/main-playlists. Open a playlist, copy its
link, and paste it into **Import**.

## Sounds

Every instrument is built from a free-licence sample library. The installer
downloads them from the release, and `NOTICE` has the full credits.

| Instrument | Library | Licence |
|---|---|---|
| Grand Piano | [Salamander Grand Piano V3](https://freepats.zenvoid.org/Piano/acoustic-grand-piano.html), Alexander Holm | CC BY 3.0 |
| Electric Piano | [jRhodes3d](https://github.com/sfzinstruments/jlearman.jRhodes3d), Jeff Learman | CC BY 4.0 |
| Organ | [Drawbar Organ Emulation](https://freepats.zenvoid.org/Organ/electric-organ.html), FreePats | CC0 |
| Upright Bass | [Meatbass](https://github.com/sfzinstruments/karoryfer.meatbass), Karoryfer | CC0 |
| Electric Bass | [FingerBassYR](https://freepats.zenvoid.org/ElectricGuitar/clean-electric-bass.html), Andrea Biasior, FreePats | CC0 |
| Nylon Guitar | [Spanish Classical Guitar](https://freepats.zenvoid.org/Guitar/acoustic-guitar.html), FreePats | CC0 |
| Brushes Kit | [Swirly Drums](https://github.com/sfzinstruments/karoryfer.swirly-drums), Karoryfer | CC0 |
| Sticks Kit | [Virtuosity Drums](https://github.com/sfzinstruments/virtuosity_drums), Versilian Studios and Karoryfer | CC0 |
| Latin Percussion | [VCSL](https://github.com/sgossner/VCSL), Versilian Studios, plus Swirly Drums | CC0 |

## Your own instruments

Point **Import** at a folder of WAV files whose names end in their note
(`Piano C4.wav`), or turn an SFZ instrument into one with
`tools/import_sfz.py`.

## Licence

Apache License 2.0. See `LICENSE`, and `NOTICE` for the credits, including the
instrument samples.

Jazz Lab is provided as is. Keep your system and Jazz Lab up to date.
