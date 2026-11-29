# Engine

A copy of the audio engine from Rod Fernandez's Pengo DAW (the library half),
taken from commit `bf4e3ae`. Part of Jazz Lab, under the Apache License 2.0 (see
`LICENSE` at the top of the repo). The vendored `vendor/vst3-host` keeps its own
MIT licence.

It's a copy on purpose, so Jazz Lab builds and runs without Pengo installed.
It doesn't follow Pengo: a fix made in one has to be carried to the other by
hand.

Changes from that commit:

- `src/main.rs` (the DAW window) and its Orbitron font are left out. The
  library never opens a window; `jazz-lab-player` drives it headless.
