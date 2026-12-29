#!/bin/bash
# rs_pair_nightly.sh: the live real-site pair, develop vs the previous nightly's develop (TEST-CADENCE, 2026-12-17).
#
#   rs_pair_nightly.sh BASE_BIN CAND_BIN OUT_DIR
#
# Run from a develop checkout (the board's sites and tools come from it) by the 02:00 nightly, after the build.
# BASE_BIN is the previous nightly's parity-capture, CAND_BIN tonight's. Batches skip the pair unless
# `rs_pair.py need` says otherwise; this run covers every batch that landed since the last nightly, so a loss here
# names a landing range to bisect with the banked per-batch binaries (bank/batch<N>/parity-capture).
# Prints the compare's last line (RS-PAIR GREEN|RED: lost [...]); exit as rs_pair.py compare (0 GREEN, 1 RED, 2 error).
set -u
[ $# = 3 ] || { echo "usage: $0 BASE_BIN CAND_BIN OUT_DIR" >&2; exit 2; }
BASE=$1; CAND=$2; O=$3
for b in "$BASE" "$CAND"; do [ -x "$b" ] || { echo "rs_pair_nightly: not executable: $b" >&2; exit 2; }; done
mkdir -p "$O" || exit 2
for arm in base cand; do
  b=$BASE; [ $arm = cand ] && b=$CAND
  python3 scripts/realsite_board.py --app-budget-arm --capture-bin "$b" --out "$O/rs-$arm" > "$O/rs-$arm.log" 2>&1
  echo "RS-PAIR nightly $arm rc $? (bin sha1 $(shasum "$b" | cut -c1-8))"
done
python3 scripts/gate/rs_pair.py compare "$O" --base rs-base --cand rs-cand > "$O/compare.txt" 2>&1; prc=$?
[ $prc = 2 ] && echo "RS-PAIR RED: rs_pair.py exit 2 (instrument error)" >> "$O/compare.txt"
echo "NIGHTLY $(tail -1 "$O/compare.txt")"
exit $prc
