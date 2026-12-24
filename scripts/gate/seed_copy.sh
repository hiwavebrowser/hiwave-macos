#!/bin/bash
# seed-copy <from> <to> <checkout>: give a build its own copy of an idle target dir, and make it safe for this checkout.
# A copy keeps its file times. Where the checkout is older than the copied build, cargo takes that build's crates for this
# checkout's and builds only the rest: another branch's code in the program, with no word about it (2026-12-24, cssv-5, cssv-6).
# So after the copy every tracked file of the checkout is touched: cargo builds our own crates again, the registry's stay.
# Nothing is touched before the copy is whole. A failed copy leaves no <to> and ends with 1.
# In a job:  [ -d "$T" ] || $HOME/repos/gate-state/bin/seed-copy "$A/x-target" "$T" "$W" || mkdir -p "$T"
set -u
[ $# = 3 ] || { echo "usage: seed-copy <from> <to> <checkout>" >&2; exit 2; }
from=$1 to=$2 wt=$3
[ -d "$from" ] || { echo "seed-copy: no $from" >&2; exit 1; }
[ ! -e "$to" ] || { echo "seed-copy: $to is there already" >&2; exit 2; }
git -C "$wt" rev-parse --git-dir >/dev/null 2>&1 || { echo "seed-copy: $wt is no checkout" >&2; exit 2; }
if [ "$(uname)" = Darwin ]; then c="-cR"; else c="-Rp"; fi
cp $c "$from" "$to.copying.$$" 2>/dev/null || { rm -rf "$to.copying.$$"; echo "seed-copy: the copy of $from is not whole (its owner builds or removed it)" >&2; exit 1; }
mv -n "$to.copying.$$" "$to"
sleep 1
(cd "$wt" && git ls-files -z | xargs -0 touch -c -h) || { rm -rf "$to"; echo "seed-copy: could not touch $wt; no copy" >&2; exit 1; }
echo "seed $from, $(git -C "$wt" ls-files | wc -l | tr -d ' ') files of $wt touched"
