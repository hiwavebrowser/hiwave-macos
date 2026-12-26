#!/bin/bash
# seed_copy.sh <from> <to> <checkout>: give a build its own copy of an idle target dir, and make it safe for this checkout.
# A copy keeps its file times. Where the checkout is older than the copied build, cargo takes that build's crates for this
# checkout's and builds only the rest: another branch's code in the program, with no word about it (2026-12-24, two lane jobs).
# So after the copy every tracked file of the checkout is touched: cargo builds our own crates again, the registry's stay.
# <to> appears last, when all of that is done: a job that is killed and queued again finds either a safe <to> or none.
# Covered is the given checkout alone: not a second one that builds into the same target, and not sources put there with
# their old times (tar, cp -p). A clone made with --no-checkout has no files yet; its first checkout comes after the copy.
# On the build machine it is gate-state/bin/seed-copy. In a job:
#   [ -d "$T" ] || $HOME/repos/gate-state/bin/seed-copy "$A/x-target" "$T" "$W" || mkdir -p "$T"
# Ends with 0 (<to> is there and safe), 1 (no <to>: missing or changing source, nothing to touch it with), 2 (wrong call).
set -u -o pipefail
[ $# = 3 ] || { echo "usage: seed-copy <from> <to> <checkout>" >&2; exit 2; }
from=$1 to=$2 wt=$3 tmp=$2.copying
no() { echo "seed-copy: $1" >&2; rm -rf "$tmp"; exit "${2:-1}"; }
[ -d "$from" ] || { echo "seed-copy: no $from" >&2; exit 1; }
[ ! -e "$to" ] || { echo "seed-copy: $to is there already" >&2; exit 2; }
top=$(git -C "$wt" rev-parse --show-toplevel 2>/dev/null) && [ "$(cd "$top" && pwd -P)" = "$(cd "$wt" && pwd -P)" ] \
  || { echo "seed-copy: $wt is not the top of a checkout" >&2; exit 2; }
rm -rf "$tmp"   # left by a run that was killed
if [ "$(uname)" = Darwin ]; then c="-cR"; else c="-Rp"; fi
cp $c "$from" "$tmp" 2>/dev/null || no "the copy of $from is not whole (its owner builds or removed it)"
sleep 1
n=$(git -C "$wt" ls-files -z | tr -dc '\0' | wc -c | tr -d ' ') || no "could not list the files of $wt"
[ "$n" = 0 ] || (cd "$wt" && git ls-files -z | xargs -0 touch -c -h) || no "could not touch the files of $wt"   # none: GNU xargs would run a bare touch
[ ! -e "$to" ] || no "$to appeared meanwhile" 2
mv "$tmp" "$to" || no "could not move the copy to $to"
echo "seed $from, $n files of $wt touched"
