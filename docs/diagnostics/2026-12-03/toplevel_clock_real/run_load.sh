#!/bin/bash
# run_load.sh <parity-capture> <outdir> <name> [extra args]: load.html at top level and in an iframe, hiwave-headless argv.
set -u
B=$(cd "$(dirname "$1")" && pwd)/$(basename "$1"); O=$2; N=$3; shift 3
H=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$O"; rm -f "$O/stamps.jsonl"
PORT=$((20000 + RANDOM % 20000))
python3 "$H/server.py" $PORT "$O/stamps.jsonl" & SRV=$!
sleep 0.5
cd "$O"
for page in load.html framed_load.html; do
  HIWAVE_NESTED_CONTEXTS=1 timeout 120 "$B" --url "http://127.0.0.1:$PORT/$page" --width 1280 --height 800 --live-ms 8000 --timeout-ms 60000 \
    --post-load-live --animations --script-budget-ms 15000 --interrupt-scripts "$@" > "$O/${page%.html}.log" 2>&1
done
kill $SRV 2>/dev/null; wait $SRV 2>/dev/null
python3 "$H/analyze_load.py" "$O/stamps.jsonl" | sed "s/^/$N /"
