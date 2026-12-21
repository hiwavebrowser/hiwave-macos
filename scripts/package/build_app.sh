#!/bin/bash
# Build HiWave.app (release, arm64) and a DMG of it.
#
#   scripts/package/build_app.sh [--out DIR]       default DIR: $CARGO_TARGET_DIR/package (or target/package)
#
# It builds `hiwave-app` in release WITHOUT the `test-hooks` feature, assembles HiWave.app
# (Info.plist, icon, licences), signs it, checks it (scripts/package/bundle.py check) and makes
# HiWave-<version>-arm64.dmg. It never uploads or publishes anything.
#
# Signing is ad-hoc unless these are set in the environment (never commit an identity or team id):
#   HIWAVE_SIGN_IDENTITY   a "Developer ID Application: ..." identity in the keychain: signs the app
#                          with the hardened runtime and a timestamp, and the DMG
#   HIWAVE_NOTARY_PROFILE  a `xcrun notarytool store-credentials` profile name: notarizes the DMG and
#                          staples the ticket (needs HIWAVE_SIGN_IDENTITY)
# Other knobs: HIWAVE_VERSION (default: the newest release in CHANGELOG.md), HIWAVE_BUNDLE_ID.
set -euo pipefail

REPO=$(cd "$(dirname "$0")/../.." && pwd)
PY=$(command -v python3)
OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT=$2; shift 2 ;;
    *) echo "usage: $0 [--out DIR]" >&2; exit 2 ;;
  esac
done
TARGET_DIR=${CARGO_TARGET_DIR:-$REPO/target}
OUT=${OUT:-$TARGET_DIR/package}

[ "$(uname -s)" = Darwin ] || { echo "build_app.sh builds a macOS app: run it on a Mac" >&2; exit 2; }
[ "$(uname -m)" = arm64 ] || { echo "build_app.sh builds for arm64: run it on an Apple silicon Mac" >&2; exit 2; }
if [ -n "${HIWAVE_NOTARY_PROFILE:-}" ] && [ -z "${HIWAVE_SIGN_IDENTITY:-}" ]; then
  echo "HIWAVE_NOTARY_PROFILE needs HIWAVE_SIGN_IDENTITY: an ad-hoc signature cannot be notarized" >&2; exit 2
fi

VERSION=$("$PY" "$REPO/scripts/package/bundle.py" version)
BUILD=$(git -C "$REPO" rev-list --count HEAD)
echo "HiWave $VERSION ($BUILD) from $(git -C "$REPO" rev-parse --short HEAD)"

# Release, no test-hooks: the shipped build has no test probe (bundle.py check looks for it).
# Panic locations name source files: map the checkout and cargo's home so the shipped binary does
# not carry the builder's paths (user name included). Encoded flags: paths may hold spaces.
CARGO_HOME_DIR=${CARGO_HOME:-$HOME/.cargo}
export CARGO_ENCODED_RUSTFLAGS
CARGO_ENCODED_RUSTFLAGS=$(printf '%s\x1f%s' "--remap-path-prefix=$REPO=/hiwave" "--remap-path-prefix=$CARGO_HOME_DIR=/cargo")
(cd "$REPO" && cargo build --release --locked -p hiwave-app --bin hiwave)
BIN="$TARGET_DIR/release/hiwave"
[ "$(lipo -archs "$BIN")" = arm64 ] || { echo "$BIN is not arm64: $(lipo -archs "$BIN")" >&2; exit 1; }
if strings "$BIN" | grep -qF -e "$REPO/" -e "$HOME/"; then
  echo "$BIN still names a local path:" >&2
  strings "$BIN" | grep -oF -e "$REPO/" -e "$HOME/" | sort | uniq -c >&2
  exit 1
fi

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
rm -rf "$ICONSET" "$OUT/icon-1024.png"

for f in LICENSE NOTICE THIRD_PARTY_NOTICES.md COMMERCIAL-LICENSE.md; do cp "$REPO/$f" "$APP/Contents/Resources/"; done
cp -R "$REPO/LICENSES" "$APP/Contents/Resources/LICENSES"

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
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -quiet -volname "HiWave $VERSION" -srcfolder "$STAGE" -format UDZO -ov "$DMG"
rm -rf "$STAGE"
if [ -n "${HIWAVE_SIGN_IDENTITY:-}" ]; then
  codesign --force --timestamp --sign "$HIWAVE_SIGN_IDENTITY" "$DMG"
fi
if [ -n "${HIWAVE_NOTARY_PROFILE:-}" ]; then
  xcrun notarytool submit "$DMG" --keychain-profile "$HIWAVE_NOTARY_PROFILE" --wait
  xcrun stapler staple "$DMG"
fi
hdiutil verify -quiet "$DMG"
echo "app: $APP"
echo "dmg: $DMG ($(du -h "$DMG" | cut -f1))"
