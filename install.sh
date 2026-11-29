#!/usr/bin/env bash
# Set Jazz Lab up on this machine: check what it needs, make a Python
# environment, build the audio engine, and check it all hangs together.
# Safe to run again. Add --desktop to also put Jazz Lab in the app grid.
set -uo pipefail
HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
cd "$HERE"

fail() { echo "  MISSING  $1"; shift; for l in "$@"; do echo "           $l"; done; missing=1; }
ok()   { echo "  ok       $1"; }
missing=0

echo "Checking what Jazz Lab needs"
if command -v python3 >/dev/null && python3 -c 'import sys; sys.exit(sys.version_info < (3, 10))'; then
    ok "python3 $(python3 -c 'import sys; print("%d.%d" % sys.version_info[:2])')"
else
    fail "python3 3.10 or newer" "Debian/Ubuntu: sudo apt install python3"
fi
python3 -c 'import venv, ensurepip' 2>/dev/null \
    || fail "python3-venv" "Debian/Ubuntu: sudo apt install python3-venv"
if command -v cargo >/dev/null; then
    ok "cargo ($(rustc --version | cut -d' ' -f2))"
else
    fail "Rust (cargo 1.85 or newer)" "Install from https://rustup.rs"
fi
if command -v pkg-config >/dev/null && pkg-config --exists alsa; then
    ok "ALSA development files"
else
    fail "ALSA development files (the audio engine builds against them)" \
         "Debian/Ubuntu: sudo apt install libasound2-dev pkg-config"
fi
[ "$missing" = 0 ] || { echo; echo "Install the above, then run ./install.sh again."; exit 1; }

echo; echo "Python environment (.venv)"
[ -x .venv/bin/python ] || python3 -m venv .venv || exit 1
.venv/bin/python -m pip install --quiet --upgrade pip
.venv/bin/python -m pip install --quiet -r requirements.txt || exit 1
ok "fastapi and uvicorn installed"

echo; echo "Audio engine (a few minutes the first time)"
(cd player && cargo build --release 2>&1 | tail -n 2) || exit 1
[ -x player/target/release/jazz-lab-player ] || { echo "  the engine did not build"; exit 1; }
ok "player/target/release/jazz-lab-player"

echo; echo "Instruments and data"
n=$(find instruments/samples -type f 2>/dev/null | wc -l)
if [ "$n" -gt 0 ]; then ok "$n samples in instruments/"
else echo "  NONE     no samples in instruments/ - the app will load but be silent"; fi
n=$(find data/collections -name '*.json' 2>/dev/null | wc -l)
if [ "$n" -gt 0 ]; then ok "$n tune collection(s) in data/collections/"
else echo "  NONE     no tunes in data/collections/ - import some to get started"; fi

echo; echo "Self-test: every instrument through the engine's own decoder"
(cd player && cargo test --release 2>&1 | grep -E "^test result: .* [1-9][0-9]* passed|FAILED|panicked") || true

if [ "${1:-}" = "--desktop" ]; then app/install-desktop; fi
echo; echo "Done. Start it with:  ./jazz-lab   (then open http://127.0.0.1:8744)"
