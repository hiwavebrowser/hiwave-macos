#!/bin/bash
# chrome.sh [switches] [URL]: start the pinned test Chrome. Use this, never the binary itself.
#
# Without --use-mock-keychain and --password-store=basic Chrome asks macOS for its password store, and a dialog about
# "confidential information in your keychain" stands on the owner's screen (2026-12-24). Both are always passed here, with a
# new empty profile that is deleted when Chrome ends. (Playwright passes both itself, unless ignoreDefaultArgs is true.)
#
#   chrome.sh --headless=new http://127.0.0.1:PORT/page.html & CP=$!     (the page tells your server what it found; then: kill $CP)
#
# Chrome does not end by itself, and the pinned 148 prints nothing for --dump-dom: always give it a time limit.
# The binary is $PARITY_CHROME_PATH, or the pinned Chrome 148. Output and exit code are Chrome's. Stop it with TERM, INT or ALRM,
# which go on to Chrome; a KILL of this script would leave Chrome running.
# Exit 64: a switch this script sets itself. Exit 66: no such binary, or the Chrome a person uses.
set -u
C=${PARITY_CHROME_PATH:-$HOME/Repos/hiwave/hiwave-macos/.browsers/chrome/mac_arm-148.0.7778.216/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing}
for a in "$@"; do
  case $a in
    --use-mock-keychain|--password-store=basic) ;;
    --user-data-dir*|--password-store*|--use-mock-keychain*) echo "chrome.sh: $a is not for the caller: the profile is always new, the password store always a mock" >&2; exit 64 ;;
  esac
done
case $C in /Applications/*|"$HOME"/Applications/*) echo "chrome.sh: $C is the Chrome a person uses" >&2; exit 66 ;; esac
[ -x "$C" ] || { echo "chrome.sh: no Chrome at $C (PARITY_CHROME_PATH names another)" >&2; exit 66; }
profile=$(mktemp -d "${TMPDIR:-/tmp}/chrome-profile.XXXXXX") || exit 1
pid=""
trap '[ -z "$pid" ] || kill -TERM "$pid" 2>/dev/null' TERM INT HUP ALRM
"$C" --user-data-dir="$profile" --use-mock-keychain --password-store=basic --no-first-run --no-default-browser-check \
  --disable-background-networking --disable-component-update --disable-sync --disable-breakpad "$@" <&0 &
pid=$!
wait "$pid"; rc=$?
while kill -0 "$pid" 2>/dev/null; do wait "$pid"; rc=$?; done   # a trapped signal ends `wait` early
rm -rf "$profile" 2>/dev/null || { sleep 1; rm -rf "$profile"; }   # a helper process may still write for a moment
exit "$rc"
