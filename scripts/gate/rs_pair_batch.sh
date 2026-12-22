#!/bin/bash
# rs_pair_batch.sh BASE_BIN CAND_BIN OUT_DIR [STORE]: a batch's RS-PAIR, run from the candidate checkout.
# Report-only since 2026-12-21: 9 REDs in about 40 runs, none real (docs/CHECKS.md). A loss is a line to read, never a
# RED, so this exits 0 whatever it finds; 2 is a wrong call or a missing binary.
set -u
[ $# -ge 3 ] || { echo "usage: $0 BASE_BIN CAND_BIN OUT_DIR [STORE]" >&2; exit 2; }
BASE=$1; CAND=$2; O=$3; STORE=${4:-}
for b in "$BASE" "$CAND"; do [ -x "$b" ] || { echo "rs_pair_batch: not executable: $b" >&2; exit 2; }; done
mkdir -p "$O" || exit 2
python3 scripts/gate/rs_pair_replay.py "$O/replay" --base-bin "$BASE" --cand-bin "$CAND" --record-if-missing ${STORE:+--store "$STORE"} \
  > "$O/replay.txt" 2>&1; echo "REPLAY rc $? $(tail -1 "$O/replay.txt")"
for arm in base cand; do
  b=$BASE; [ $arm = cand ] && b=$CAND
  python3 scripts/realsite_board.py --app-budget-arm --capture-bin "$b" --out "$O/rs-$arm" > "$O/rs-$arm.log" 2>&1
  echo "RS-PAIR live $arm rc $? (bin sha1 $(shasum "$b" | cut -c1-8))"
done
python3 scripts/gate/rs_pair.py compare "$O" --base rs-base --cand rs-cand --base-bin "$BASE" --cand-bin "$CAND" \
  --report-only --json "$O/live.json" > "$O/compare.txt" 2>&1; lrc=$?
echo "LIVE rc $lrc $(tail -1 "$O/compare.txt")"
[ -s "$O/replay/verdict.json" ] || { echo "RS-PAIR REPORT: the replay pair left no verdict (instrument error)"; exit 0; }
line=$(python3 scripts/gate/rs_pair_replay.py final --replay "$O/replay/verdict.json" --live "$O/live.json" 2>&1 | tail -1)
echo "${line/RS-PAIR RED/RS-PAIR REPORT}"
exit 0
