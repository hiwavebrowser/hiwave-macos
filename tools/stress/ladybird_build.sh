#!/bin/bash
# ladybird_build.sh: build the Ladybird comparator from source at its pin (pins.json "comparators.ladybird").
#
#   tools/stress/ladybird_build.sh [--install-deps] [--jobs N]
#
# Comparator only: the source and the build live outside this repository, in $LADYBIRD_SRC (default
# ~/zg-measure/ladybird/src). Nothing of Ladybird is vendored, linked or redistributed by HiWave, so there is
# no THIRD_PARTY_NOTICES entry. macOS only (the stress category's comparator machine is aftermath).
#
# It leaves the machine's own toolchain as it was (aftermath also runs the gate's builds):
#   - Disk: logged before and after; it does not start with less than MIN_FREE_GB (default 210) free, so the
#     machine stays above 150 GB with the build's ~40-60 GB on disk.
#   - Homebrew: only formulae that are missing are installed (HOMEBREW_NO_AUTO_UPDATE, NO_INSTALL_UPGRADE,
#     NO_INSTALLED_DEPENDENTS_CHECK), after a dry run; if the dry run would upgrade anything already installed
#     it stops (exit 5) and names it. The formulae the install added are then unlinked, so nothing new appears
#     in $(brew --prefix)/bin for other builds (a cmake or pkg-config on the gate's PATH could change how a
#     -sys crate builds); this script puts their opt/<formula>/bin on its own PATH instead. The autotools stay
#     linked (autoconf, autoconf-archive, automake, libtool): their scripts find their own Perl modules and
#     macros under $(brew --prefix)/share, so vcpkg's autoreconf fails without the link ("Can't locate
#     Automake/Config.pm"), and nothing in the gate's builds runs them.
#   - Rust: the pin's toolchain is installed beside the others and selected for this build only
#     (RUSTUP_TOOLCHAIN); never `rustup default` or `override`. The default is logged before and after and the
#     script fails if it moved.
#
# What it does:
#   1. Checks the build tools Ladybird's BuildInstructionsLadybird.md lists for macOS (Homebrew: autoconf
#      autoconf-archive automake ccache cmake libtool make nasm ninja pkg-config). With --install-deps it
#      installs the missing ones as above and says which; without it, it stops and names them (exit 3).
#   2. Fetches exactly the pinned commit (a shallow fetch; the history is not needed) and refuses a checkout
#      that is dirty or off the pin.
#   3. Installs the Rust toolchain the pin's rust-toolchain.toml names (rustup, minimal profile), for this
#      build only.
#   4. Meta/ladybird.py build with the Release preset (vcpkg builds the dependencies: Skia, ANGLE, ffmpeg, ICU,
#      curl and the rest), with LADYBIRD_ENABLE_UPDATE_CHECK and LADYBIRD_ENABLE_SPARKLE off from the start:
#      ladybird.py has no way to pass CMake options, and its dependency step picks vcpkg features from the build
#      directory's CMakeCache.txt, so the script seeds that cache with both OFF before the first configure. The
#      browser then has no update check and no Sparkle (it asks nothing of the network by itself), and vcpkg does
#      not build the Sparkle port, the one dependency that needs full Xcode (its portfile stops without it).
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
min_free=${MIN_FREE_GB:-210}
free_gb() { df -g "$1" | awk 'NR==2 {print $4}'; }
mkdir -p "$(dirname "$src")"
echo "disk before: $(free_gb "$(dirname "$src")") GB free"
[ "$(free_gb "$(dirname "$src")")" -ge "$min_free" ] || { echo "less than $min_free GB free: not building" >&2; exit 4; }
read -r repo sha < <(python3 -c '
import json, sys
p = json.load(open(sys.argv[1]))["comparators"]["ladybird"]
print(p["repo"], p["sha"])' "$here/pins.json")
echo "ladybird pin $sha from $repo into $src"

# 1. build tools
need="autoconf autoconf-archive automake ccache cmake libtool make nasm ninja pkgconf"
command -v brew >/dev/null || { echo "no Homebrew: the build tools come from it" >&2; exit 3; }
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_UPGRADE=1 HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK=1
export HOMEBREW_NO_INSTALL_CLEANUP=1 HOMEBREW_NO_ANALYTICS=1 HOMEBREW_NO_ENV_HINTS=1
autotools="autoconf autoconf-archive automake libtool"
missing=""
for p in $need; do brew list --versions "$p" >/dev/null 2>&1 || missing="$missing $p"; done
if [ -n "$missing" ]; then
  if [ $install_deps = 1 ]; then
    plan=$(brew install --dry-run $missing 2>&1) || { echo "$plan" >&2; echo "brew install --dry-run failed" >&2; exit 5; }
    echo "$plan" | grep -E '^==> Would (install|upgrade)|^[a-z0-9@+._-]+ +[0-9]' || true
    if echo "$plan" | grep -qi 'upgrad'; then
      echo "STOP: installing$missing would upgrade a formula already on this machine:" >&2
      echo "$plan" | grep -i -A20 'upgrad' >&2
      exit 5
    fi
    before=$(brew list --formula -1 | sort)
    echo "brew install:$missing"
    brew install $missing
    added=$(comm -13 <(echo "$before") <(brew list --formula -1 | sort))
    echo "added formulae: $(echo $added)"
    # Nothing new in $(brew --prefix)/bin, lib or share for anyone else but the autotools: this build uses
    # the others' opt/ paths.
    for f in $added; do
      case " $autotools " in *" $f "*) ;; *) brew unlink "$f" >/dev/null 2>&1 || true ;; esac
    done
    echo "$added" > "$(dirname "$src")/brew-added.txt"
  else
    echo "missing build tools:$missing (or run with --install-deps)" >&2
    exit 3
  fi
fi
# An earlier run of this script unlinked the autotools it added; they need their link (see above). Only the
# ones it added (brew-added.txt) are touched.
for f in $autotools; do
  if grep -qx "$f" "$(dirname "$src")/brew-added.txt" 2>/dev/null && [ ! -e "$(brew --prefix)/var/homebrew/linked/$f" ]; then
    echo "brew link $f (added by this script, unlinked by an earlier run)"
    brew link "$f" >/dev/null
  fi
done
opt=$(brew --prefix)/opt
for f in $need m4; do [ -d "$opt/$f/bin" ] && PATH="$opt/$f/bin:$PATH"; done
export PATH
aclocal_path=""
for f in autoconf-archive libtool pkgconf automake autoconf; do
  [ -d "$opt/$f/share/aclocal" ] && aclocal_path="${aclocal_path:+$aclocal_path:}$opt/$f/share/aclocal"
done
export ACLOCAL_PATH="$aclocal_path${ACLOCAL_PATH:+:$ACLOCAL_PATH}"
for t in cmake ninja nasm pkg-config autoconf automake glibtoolize; do
  command -v "$t" >/dev/null || { echo "no $t on this build's PATH" >&2; exit 3; }
done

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

# 3. Rust (the pin builds some crates with cargo), for this build only
channel=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$src/rust-toolchain.toml" 2>/dev/null || true)
if [ -n "$channel" ]; then
  command -v rustup >/dev/null || { echo "rust-toolchain.toml wants $channel but there is no rustup" >&2; exit 3; }
  default_before=$(rustup default 2>&1)
  echo "rustup default before: $default_before"
  rustup toolchain install "$channel" --profile minimal --no-self-update
  export RUSTUP_TOOLCHAIN="$channel"
  default_after=$(env -u RUSTUP_TOOLCHAIN rustup default 2>&1)
  echo "rustup default after:  $default_after"
  [ "$default_before" = "$default_after" ] || { echo "STOP: the rustup default moved" >&2; exit 5; }
fi

# 4. build, with the update check and Sparkle off from the first configure
cd "$src"
cache="$src/Build/release/CMakeCache.txt"
mkdir -p "$src/Build/release"
touch "$cache"
for opt in LADYBIRD_ENABLE_UPDATE_CHECK LADYBIRD_ENABLE_SPARKLE; do
  if grep -q "^$opt:" "$cache"; then
    sed -i '' "s/^$opt:.*/$opt:BOOL=OFF/" "$cache"
  else
    echo "$opt:BOOL=OFF" >> "$cache"
  fi
done
j=${jobs:+--jobs $jobs}
BUILD_PRESET=Release python3 Meta/ladybird.py build $j

# 5. check and receipt
app="$src/Build/release/bin/Ladybird.app"
exe="$app/Contents/MacOS/Ladybird"
[ -x "$exe" ] || { echo "no executable at $exe" >&2; exit 1; }
for opt in LADYBIRD_ENABLE_UPDATE_CHECK LADYBIRD_ENABLE_SPARKLE; do
  grep -q "^$opt:BOOL=OFF$" "$cache" || { echo "$opt is not off in the build's CMakeCache.txt" >&2; exit 1; }
done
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
echo "disk after: $(free_gb "$src") GB free"
[ -z "${default_before:-}" ] || echo "rustup default at the end: $(env -u RUSTUP_TOOLCHAIN rustup default 2>&1) (was $default_before)"
echo "ok  ladybird $sha  $exe"
cat "$(dirname "$src")/build-receipt.json"
