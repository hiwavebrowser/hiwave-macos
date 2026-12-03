#!/bin/bash
# ladybird_build.sh: build the Ladybird comparator from source at its pin (pins.json "comparators.ladybird").
#
#   tools/stress/ladybird_build.sh [--install-deps] [--jobs N]
#
# Comparator only: the source and the build live outside this repository, in $LADYBIRD_SRC (default
# ~/zg-measure/ladybird/src). Nothing of Ladybird is vendored, linked or redistributed by HiWave, so there is
# no THIRD_PARTY_NOTICES entry. macOS only (the stress category's comparator machine is aftermath).
#
# What it does:
#   1. Checks the build tools Ladybird's BuildInstructionsLadybird.md lists for macOS (Homebrew: autoconf
#      autoconf-archive automake ccache cmake libtool make nasm ninja pkg-config). With --install-deps it
#      `brew install`s the missing ones and says which; without it, it stops and names them (exit 3).
#   2. Fetches exactly the pinned commit (a shallow fetch; the history is not needed) and refuses a checkout
#      that is dirty or off the pin.
#   3. Installs the Rust toolchain the pin's rust-toolchain.toml names (rustup, minimal profile).
#   4. Meta/ladybird.py build with the Release preset (vcpkg builds the dependencies: Qt, Skia, ANGLE, ffmpeg,
#      ICU, curl and the rest), then reconfigures with LADYBIRD_ENABLE_UPDATE_CHECK=OFF and rebuilds, so the
#      browser has no update check and no Sparkle: it asks nothing of the network by itself.
#   5. Checks the result (the app's executable exists, the update check is off, no Sparkle.framework in the
#      bundle) and writes $LADYBIRD_SRC/../build-receipt.json: the sha, the compiler, the options and the
#      executable's sha1.
#
# A long job (an hour or more from cold: vcpkg builds Qt, Skia and ANGLE). On aftermath it runs as a daytime
# job through ~/gate-queue, never beside a timed run. It uses the network: git, vcpkg's source downloads,
# rustup and Homebrew. Nothing it fetches enters this repository.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
install_deps=0
jobs=""
while [ $# -gt 0 ]; do
  case "$1" in
    --install-deps) install_deps=1 ;;
    --jobs) jobs=$2; shift ;;
    *) echo "usage: $0 [--install-deps] [--jobs N]" >&2; exit 2 ;;
  esac
  shift
done
[ "$(uname -s)" = Darwin ] || { echo "macOS only" >&2; exit 2; }

src=${LADYBIRD_SRC:-$HOME/zg-measure/ladybird/src}
read -r repo sha < <(python3 -c '
import json, sys
p = json.load(open(sys.argv[1]))["comparators"]["ladybird"]
print(p["repo"], p["sha"])' "$here/pins.json")
echo "ladybird pin $sha from $repo into $src"

# 1. build tools
need="autoconf autoconf-archive automake ccache cmake libtool make nasm ninja pkg-config"
command -v brew >/dev/null || { echo "no Homebrew: the build tools come from it" >&2; exit 3; }
missing=""
for p in $need; do brew list --versions "$p" >/dev/null 2>&1 || missing="$missing $p"; done
if [ -n "$missing" ]; then
  if [ $install_deps = 1 ]; then
    echo "brew install:$missing"
    HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 brew install $missing
  else
    echo "missing build tools:$missing (brew install$missing, or run with --install-deps)" >&2
    exit 3
  fi
fi
export PATH="$(brew --prefix)/bin:$PATH"
for t in cmake ninja nasm pkg-config; do command -v "$t" >/dev/null || { echo "no $t on PATH after the install" >&2; exit 3; }; done

# 2. the pinned commit
mkdir -p "$src"
if [ ! -d "$src/.git" ]; then
  git -C "$src" init -q
  git -C "$src" remote add origin "$repo"
fi
if ! git -C "$src" cat-file -e "$sha^{commit}" 2>/dev/null; then
  git -C "$src" fetch -q --depth 1 origin "$sha"
fi
git -C "$src" checkout -q --detach "$sha"
head=$(git -C "$src" rev-parse HEAD)
[ "$head" = "$sha" ] || { echo "checkout is at $head, not the pin $sha" >&2; exit 1; }
# Build/ and the files ladybird.py writes for itself (Meta/CMake/vcpkg/user-variables.cmake) are ignored by
# the repo's own .gitignore; anything else that differs is not the pin.
if [ -n "$(git -C "$src" status --porcelain)" ]; then
  echo "DIRTY: $src differs from $sha:" >&2; git -C "$src" status --porcelain | head -10 >&2; exit 1
fi

# 3. Rust (the pin builds some crates with cargo)
channel=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$src/rust-toolchain.toml" 2>/dev/null || true)
if [ -n "$channel" ]; then
  command -v rustup >/dev/null || { echo "rust-toolchain.toml wants $channel but there is no rustup" >&2; exit 3; }
  rustup toolchain install "$channel" --profile minimal
fi

# 4. build, then again with the update check off
cd "$src"
j=${jobs:+--jobs $jobs}
BUILD_PRESET=Release python3 Meta/ladybird.py build $j
cmake -S "$src" -B "$src/Build/release" -DLADYBIRD_ENABLE_UPDATE_CHECK=OFF -DLADYBIRD_ENABLE_SPARKLE=OFF
ninja -C "$src/Build/release" ${jobs:+-j $jobs}

# 5. check and receipt
app="$src/Build/release/bin/Ladybird.app"
exe="$app/Contents/MacOS/Ladybird"
[ -x "$exe" ] || { echo "no executable at $exe" >&2; exit 1; }
grep -q '^LADYBIRD_ENABLE_UPDATE_CHECK:BOOL=OFF$' "$src/Build/release/CMakeCache.txt" \
  || { echo "the update check is not off in the build's CMakeCache.txt" >&2; exit 1; }
[ ! -e "$app/Contents/Frameworks/Sparkle.framework" ] || { echo "Sparkle.framework is in the bundle" >&2; exit 1; }
cxx=$(sed -n 's/^CMAKE_CXX_COMPILER:[A-Z]*=//p' "$src/Build/release/CMakeCache.txt")
python3 - "$src" "$sha" "$exe" "$cxx" > "$(dirname "$src")/build-receipt.json" <<'PY'
import datetime, hashlib, json, subprocess, sys
src, sha, exe, cxx = sys.argv[1:5]
h = hashlib.sha1()
with open(exe, "rb") as f:
    for block in iter(lambda: f.read(1 << 20), b""):
        h.update(block)
ver = subprocess.run([cxx, "--version"], capture_output=True, text=True).stdout.splitlines()
print(json.dumps({
    "engine": "ladybird", "sha": sha, "source": src, "preset": "Release",
    "options": {"LADYBIRD_ENABLE_UPDATE_CHECK": "OFF", "LADYBIRD_ENABLE_SPARKLE": "OFF"},
    "compiler": ver[0] if ver else cxx, "executable": exe, "executable_sha1": h.hexdigest(),
    "built": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
}, indent=1))
PY
echo "ok  ladybird $sha  $exe"
cat "$(dirname "$src")/build-receipt.json"
