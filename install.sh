#!/usr/bin/env bash
# Set Jazz Lab up on this machine: check what it needs, make a Python
# environment, fetch the audio engine and the instruments from the release
# (or build the engine from source), and check it all hangs together.
# Safe to run again. Add --desktop to also put Jazz Lab in the app grid.
set -uo pipefail
HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
cd "$HERE"

RELEASE="${JAZZ_LAB_RELEASE:-https://github.com/Rodvader8/Jazz-Lab/releases/latest/download}"
ENGINE="player/target/release/jazz-lab-player"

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
command -v curl >/dev/null || fail "curl" "Debian/Ubuntu: sudo apt install curl"
[ "$missing" = 0 ] || { echo; echo "Install the above, then run ./install.sh again."; exit 1; }

echo; echo "Python environment (.venv)"
[ -x .venv/bin/python ] || python3 -m venv .venv || exit 1
.venv/bin/python -m pip install --quiet --upgrade pip
# requirements.lock pins every package to the version tested, with its hash.
.venv/bin/python -m pip install --quiet -r requirements.lock || exit 1
ok "Python packages installed"

# Download a release file and check it against the release's SHA256SUMS.
fetch() {
    local name=$1 dest=$2
    curl -fsSL -o "$dest" "$RELEASE/$name" || return 1
    curl -fsSL -o /tmp/jazz-lab-SHA256SUMS.$$ "$RELEASE/SHA256SUMS" || return 1
    local want; want=$(grep " $name\$" /tmp/jazz-lab-SHA256SUMS.$$ | cut -d' ' -f1)
    rm -f /tmp/jazz-lab-SHA256SUMS.$$
    [ -n "$want" ] && [ "$(sha256sum "$dest" | cut -d' ' -f1)" = "$want" ] || { rm -f "$dest"; return 1; }
}

echo; echo "Audio engine"
build_engine() {
    if ! command -v cargo >/dev/null; then
        fail "Rust, to build the engine on this machine" "Install from https://rustup.rs, then run ./install.sh again"
        return 1
    fi
    if ! (command -v pkg-config >/dev/null && pkg-config --exists alsa); then
        fail "ALSA development files" "Debian/Ubuntu: sudo apt install libasound2-dev pkg-config"
        return 1
    fi
    echo "  building from source (a few minutes, once)"
    (cd player && cargo build --release 2>&1 | tail -n 2)
}
if [ ! -x "$ENGINE" ]; then
    mkdir -p "$(dirname "$ENGINE")"
    if [ "$(uname -m)" = "x86_64" ] && fetch jazz-lab-player-linux-x86_64 "$ENGINE"; then
        chmod +x "$ENGINE"
        # A prebuilt engine needs this machine's libraries to be new enough; if not, build it.
        # An offline render of a missing file answers with a JSON line if the engine starts
        # at all, without touching the sound card (which may not be reachable from here).
        answer=$("$ENGINE" --render /nonexistent.orsn /dev/null 1 2>&1 || true)
        if [[ "$answer" != *'"ok"'* ]]; then
            echo "  the prebuilt engine won't run here; building it instead"
            rm -f "$ENGINE"
        fi
    fi
    [ -x "$ENGINE" ] || build_engine
fi
[ -x "$ENGINE" ] || { echo; echo "The audio engine is not set up yet; see above."; exit 1; }
ok "$ENGINE"

echo; echo "Instruments (about 95 MB, once)"
n=$(find instruments/samples -type f 2>/dev/null | wc -l)
if [ "$n" -eq 0 ]; then
    if fetch jazz-lab-instruments.tar.gz /tmp/jazz-lab-instruments.$$.tar.gz; then
        tar -xzf /tmp/jazz-lab-instruments.$$.tar.gz -C instruments && rm -f /tmp/jazz-lab-instruments.$$.tar.gz
    else
        echo "  could not download the instruments; the app will load but be silent"
    fi
    n=$(find instruments/samples -type f 2>/dev/null | wc -l)
fi
[ "$n" -gt 0 ] && ok "$n samples in instruments/"

n=$(find data/collections -name '*.json' 2>/dev/null | wc -l)
[ "$n" -gt 0 ] && ok "$n tune collection(s) in data/collections/"

echo; echo "Self-test: render a bar of every instrument through the engine"
if .venv/bin/python tools/self_test.py; then ok "every instrument plays"; else echo "  some instruments did not play; see above"; fi

if [ "${1:-}" = "--desktop" ]; then app/install-desktop; fi
echo; echo "Done. Start it with:  ./jazz-lab   (then open http://127.0.0.1:8744)"
