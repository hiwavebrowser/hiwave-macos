#!/bin/bash
# Build HiWave.app (release, arm64) and a DMG of it.
#
#   scripts/package/build_app.sh [--out DIR]       default DIR: $CARGO_TARGET_DIR/package (or target/package)
#
# It builds `hiwave-app` in release WITHOUT the `test-hooks` feature, assembles HiWave.app
# (Info.plist, icon, licences, SOURCE), signs it, checks it (scripts/package/bundle.py check) and
# makes HiWave-<version>-arm64.dmg. It never uploads or publishes anything. The version is the
# workspace's Cargo version; the About page also shows the commit (HIWAVE_BUILD_COMMIT).
# It refuses a checkout with uncommitted changes or untracked files: SOURCE names the commit the build
# is from. Any branch builds the same way: check it out clean (a worktree) and run this there.
#
# Signing is ad-hoc unless these are set in the environment (never commit an identity or team id):
#   HIWAVE_SIGN_IDENTITY   a "Developer ID Application: ..." identity in the keychain: signs the app
#                          with the hardened runtime and a timestamp, and the DMG
#   HIWAVE_NOTARY_PROFILE  a `xcrun notarytool store-credentials` profile name: notarizes the DMG and
#                          staples the ticket (needs HIWAVE_SIGN_IDENTITY)
# The hardened runtime has no entitlements today, which is right while nothing JITs. A JIT (the SG
# engine) will need com.apple.security.cs.allow-jit, or Developer ID builds crash where ad-hoc ones run.
# Other knob: HIWAVE_BUNDLE_ID.
set -euo pipefail

# The physical path: the compiler records it (getcwd), and a linked checkout's logical path differs.
REPO=$(cd "$(dirname "$0")/../.." && pwd -P)
LREPO=$(cd "$(dirname "$0")/../.." && pwd)
PY=$(command -v python3)
OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT=$2; shift 2 ;;
    *) echo "usage: $0 [--out DIR]" >&2; exit 2 ;;
  esac
done
TARGET_DIR=${CARGO_TARGET_DIR:-$REPO/target}
mkdir -p "$TARGET_DIR"
TARGET_DIR=$(cd "$TARGET_DIR" && pwd -P)
OUT=${OUT:-$TARGET_DIR/package}

# Untracked files count too (ignored ones, such as target/, do not): SOURCE names the commit.
# First, so it answers the same on any machine (the test runs on Linux CI too).
if [ -n "$(git -C "$REPO" status --porcelain)" ]; then
  echo "the checkout has uncommitted changes or untracked files: build from a commit" >&2; exit 2
fi

[ "$(uname -s)" = Darwin ] || { echo "build_app.sh builds a macOS app: run it on a Mac" >&2; exit 2; }
[ "$(uname -m)" = arm64 ] || { echo "build_app.sh builds for arm64: run it on an Apple silicon Mac" >&2; exit 2; }
if [ -n "${HIWAVE_NOTARY_PROFILE:-}" ] && [ -z "${HIWAVE_SIGN_IDENTITY:-}" ]; then
  echo "HIWAVE_NOTARY_PROFILE needs HIWAVE_SIGN_IDENTITY: an ad-hoc signature cannot be notarized" >&2; exit 2
fi

# An interrupt (Ctrl-C, a lane deadline's SIGTERM) or a failure leaves no mounted DMG, staging folder
# or half-written DMG behind. Each name is set while its step runs and cleared once it is done.
MNT="" STAGE="" ICONSET="" DMG_PARTIAL=""
cleanup() {
  local rc=$?
  if [ -n "$MNT" ]; then
    hdiutil detach -quiet "$MNT" 2>/dev/null || hdiutil detach -quiet -force "$MNT" 2>/dev/null || true
    rmdir "$MNT" 2>/dev/null || true
  fi
  if [ -n "$STAGE" ]; then rm -rf "$STAGE"; fi
  if [ -n "$ICONSET" ]; then rm -rf "$ICONSET" "$OUT/icon-1024.png"; fi
  if [ -n "$DMG_PARTIAL" ]; then rm -f "$DMG_PARTIAL"; fi
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
VERSION=$("$PY" "$REPO/scripts/package/bundle.py" version)
BUILD=$(git -C "$REPO" rev-list --count HEAD)
COMMIT=$(git -C "$REPO" rev-parse HEAD)
export HIWAVE_BUILD_COMMIT=${COMMIT:0:9}
echo "HiWave $VERSION ($BUILD) from $HIWAVE_BUILD_COMMIT"
(cd "$REPO" && "$PY" scripts/third_party_notices.py --check)

# Release, no test-hooks: the shipped build has no test probe (bundle.py check looks for it).
# Panic locations and build-script outputs name files: map home, cargo's home, the checkout and the
# target dir, each as written and as resolved (the last match wins, so the most specific comes last),
# so the binary carries none of the builder's paths. Encoded flags: paths may hold spaces.
CARGO_HOME_DIR=${CARGO_HOME:-$HOME/.cargo}
CARGO_HOME_P=$(cd "$CARGO_HOME_DIR" && pwd -P)
HOME_P=$(cd "$HOME" && pwd -P)
LTARGET=${CARGO_TARGET_DIR:-$LREPO/target}
export CARGO_ENCODED_RUSTFLAGS=""
SEP=$'\x1f'
for map in "$HOME=/home" "$HOME_P=/home" "$CARGO_HOME_DIR=/cargo" "$CARGO_HOME_P=/cargo" \
           "$LREPO=/hiwave" "$REPO=/hiwave" "$LTARGET=/target" "$TARGET_DIR=/target"; do
  CARGO_ENCODED_RUSTFLAGS+="${CARGO_ENCODED_RUSTFLAGS:+$SEP}--remap-path-prefix=$map"
done
(cd "$REPO" && CARGO_TARGET_DIR="$TARGET_DIR" cargo build --release --locked -p hiwave-app --bin hiwave)
BIN="$TARGET_DIR/release/hiwave"
[ "$(lipo -archs "$BIN")" = arm64 ] || { echo "$BIN is not arm64: $(lipo -archs "$BIN")" >&2; exit 1; }
# What the personal-data scans look for, besides user name, host name and home (read at run time).
SCAN_PATHS=(--path "$LREPO" --path "$REPO" --path "$LTARGET" --path "$TARGET_DIR" --path "$CARGO_HOME_DIR")

APP="$OUT/HiWave.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/hiwave"
"$PY" "$REPO/scripts/package/bundle.py" plist "$APP/Contents/Info.plist" "$VERSION" "$BUILD"
plutil -lint "$APP/Contents/Info.plist" >/dev/null
printf 'APPL????' > "$APP/Contents/PkgInfo"

ICONSET="$OUT/HiWave.iconset"
rm -rf "$ICONSET"; mkdir -p "$ICONSET"
"$PY" "$REPO/scripts/package/bundle.py" icon "$OUT/icon-1024.png"
for s in 16 32 128 256 512; do
  sips -z $s $s "$OUT/icon-1024.png" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) "$OUT/icon-1024.png" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns -o "$APP/Contents/Resources/HiWave.icns" "$ICONSET"
rm -rf "$ICONSET" "$OUT/icon-1024.png"; ICONSET=""

for f in LICENSE NOTICE THIRD_PARTY_NOTICES.md COMMERCIAL-LICENSE.md; do cp "$REPO/$f" "$APP/Contents/Resources/"; done
cp -R "$REPO/LICENSES" "$APP/Contents/Resources/LICENSES"
"$PY" "$REPO/scripts/package/bundle.py" source "$APP/Contents/Resources/SOURCE" "$VERSION" "$COMMIT"
"$PY" "$REPO/scripts/package/bundle.py" scan "$APP" "${SCAN_PATHS[@]}"

if [ -n "${HIWAVE_SIGN_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$HIWAVE_SIGN_IDENTITY" "$APP"
else
  codesign --force --sign - "$APP"   # ad-hoc: runs here; elsewhere Gatekeeper asks first (right-click > Open)
fi
codesign --verify --strict --verbose=1 "$APP"
"$PY" "$REPO/scripts/package/bundle.py" check "$APP" "$VERSION"

DMG="$OUT/HiWave-$VERSION-arm64.dmg"
STAGE="$OUT/dmg"
rm -rf "$STAGE" "$DMG"; mkdir -p "$STAGE"
DMG_PARTIAL=$DMG
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -quiet -volname "HiWave $VERSION" -srcfolder "$STAGE" -format UDZO -ov "$DMG"
rm -rf "$STAGE"; STAGE=""
if [ -n "${HIWAVE_SIGN_IDENTITY:-}" ]; then
  codesign --force --timestamp --sign "$HIWAVE_SIGN_IDENTITY" "$DMG"
fi
if [ -n "${HIWAVE_NOTARY_PROFILE:-}" ]; then
  xcrun notarytool submit "$DMG" --keychain-profile "$HIWAVE_NOTARY_PROFILE" --wait
  xcrun stapler staple "$DMG"
fi
hdiutil verify -quiet "$DMG"
MNT=$(mktemp -d "${TMPDIR:-/tmp}/hiwave-dmg.XXXXXX")
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$MNT" "$DMG"
scan_rc=0
"$PY" "$REPO/scripts/package/bundle.py" scan "$DMG" "$MNT" "${SCAN_PATHS[@]}" || scan_rc=$?
hdiutil detach -quiet "$MNT"; rmdir "$MNT"; MNT=""
[ "$scan_rc" = 0 ] || exit "$scan_rc"
DMG_PARTIAL=""
echo "app: $APP"
echo "dmg: $DMG ($(du -h "$DMG" | cut -f1))"
