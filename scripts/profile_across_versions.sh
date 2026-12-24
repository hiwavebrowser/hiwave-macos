#!/bin/bash
# One saved-cookies file through an earlier HiWave and this one, up and back down: nothing is lost.
#   scripts/profile_across_versions.sh <checkout of the earlier version> [check|check-without-bad] [dir for the earlier version's file]
# `check-without-bad`: this version leaves out cookies whose name breaks its own rule (`__Host-` and the like).
# Writes its test into the earlier checkout. Each version has a target of its own: in a shared one Cargo can take
# one checkout's build for the other's.
set -euo pipefail
new=$(cd "$(dirname "$0")/.." && pwd); old=$(cd "$1" && pwd); kept=${2:-check}; save=${3:-}
dir=$(mktemp -d); test=crates/hiwave-profile/tests/across_versions.rs
mkdir -p "$old/crates/hiwave-profile/tests"
# The earlier jar has no `SiteAccess`.
sed -e 's/, SiteAccess::SameSite)/)/' -e 's/, SiteAccess}/}/' "$new/$test" > "$old/$test"
step() { # <checkout> <step> <value>
  echo "== $(basename "$1") $2 $3"
  local target=${CARGO_TARGET_DIR:-$1/target}; [ "$1" = "$new" ] || target=$1/target
  (cd "$1" && CARGO_TARGET_DIR=$target ACROSS_DIR=$dir ACROSS_STEP=$2 ACROSS_VALUE=$3 cargo test -q -p hiwave-profile --test across_versions -- --ignored --exact one_step)
}
step "$old" set 1
step "$old" check 1       # the earlier version keeps every name: this is really it
[ -z "$save" ] || cp "$dir"/cookies.sqlite* "$save/"
step "$new" "$kept" 1
step "$new" set 2
step "$old" "$kept" 2     # back down: what the new one wrote
step "$old" set 3
step "$new" "$kept" 3     # and up again
echo "PASS: up, down and up again"
