#!/bin/bash
# rs_pair_batch.sh: a batch's RS-PAIR. The replay pair gates; the live pair is a report (review/gate redesign
# 2026-12-21: a live google.com fluke held batch 265 for an hour and needed a replay to clear).
#
#   rs_pair_batch.sh BASE_BIN CAND_BIN OUT_DIR [STORE]
#
# Run from the batch's candidate checkout, after `rs_pair.py need` said NEEDED. Prints both verdict lines and
# exits as the replay pair (rs_pair_replay.py: 0 GREEN, 1 RED, 2 instrument error); the live pair never sets it.
set -u
[ $# -ge 3 ] || { echo "usage: $0 BASE_BIN CAND_BIN OUT_DIR [STORE]" >&2; exit 2; }
BASE=$1; CAND=$2; O=$3; STORE=${4:-}
for b in "$BASE" "$CAND"; do [ -x "$b" ] || { echo "rs_pair_batch: not executable: $b" >&2; exit 2; }; done
mkdir -p "$O" || exit 2
python3 scripts/gate/rs_pair_replay.py "$O/replay" --base-bin "$BASE" --cand-bin "$CAND" --record-if-missing ${STORE:+--store "$STORE"} \
  > "$O/replay.txt" 2>&1; rrc=$?
[ $rrc = 2 ] && ! tail -1 "$O/replay.txt" | grep -q '^RS-PAIR RED' && echo "RS-PAIR RED: rs_pair_replay.py exit 2 (instrument error)" >> "$O/replay.txt"
for arm in base cand; do
  b=$BASE; [ $arm = cand ] && b=$CAND
  python3 scripts/realsite_board.py --app-budget-arm --capture-bin "$b" --out "$O/rs-$arm" > "$O/rs-$arm.log" 2>&1
  echo "RS-PAIR live $arm rc $? (bin sha1 $(shasum "$b" | cut -c1-8))"
done
python3 scripts/gate/rs_pair.py compare "$O" --base rs-base --cand rs-cand --base-bin "$BASE" --cand-bin "$CAND" \
  --report-only > "$O/compare.txt" 2>&1
echo "REPLAY $(tail -1 "$O/replay.txt")"
echo "LIVE $(tail -1 "$O/compare.txt")"
exit $rrc
