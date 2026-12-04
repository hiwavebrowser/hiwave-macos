#!/bin/bash
# run.sh <parity-capture> <outdir> [extra args]: the probe at top level and in an iframe, hiwave-headless argv.
set -u
B=$(cd "$(dirname "$1")" && pwd)/$(basename "$1"); O=$2; shift 2
H=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$O"; rm -f "$O/stamps.jsonl"
PORT=$((20000 + RANDOM % 20000))
python3 "$H/server.py" $PORT "$O/stamps.jsonl" & SRV=$!
sleep 0.5
cd "$O"
for page in page.html framed.html; do
  HIWAVE_NESTED_CONTEXTS=1 timeout 120 "$B" --url "http://127.0.0.1:$PORT/$page" --width 1280 --height 800 --live-ms 12000 --timeout-ms 60000 \
    --post-load-live --animations --script-budget-ms 15000 --interrupt-scripts "$@" > "$O/${page%.html}.log" 2>&1
  echo "$page exit $?"
done
kill $SRV
python3 "$H/analyze.py" "$O/stamps.jsonl"
