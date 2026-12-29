#!/bin/bash
# landing_bench.sh: the benchmark set for one develop landing (TEST-CADENCE, 2026-12-17). Report-only.
#
#   landing_bench.sh LANDING CAPTURE_BIN OUT_DIR SERIES STATE CHROME_REF
#
# LANDING      the landing's id (develop sha or batch number), written into the trend series
# CAPTURE_BIN  that landing's parity-capture (the gate's banked binary for its tree)
# OUT_DIR      where the run records go (one sub-folder per run)
# SERIES       the trend series (JSONL, tools/stress/trend.py); STATE its state file
# CHROME_REF   today's census2x Chrome reference result (run.py --suite census2x --engine chrome)
#
# Runs, one at a time, from a develop checkout: census2x quick (scored vs CHROME_REF), census2x --counters (the
# work-counter pass on fixed inputs, kept beside the scores), Speedometer headless x3 and MotionMark headless x1.
# Each scored run is added to SERIES, then `trend.py check` prints one report line per suite and a TREND line
# when several landings in a row got worse or the rolling median is falling (the caller posts TREND lines).
#
# The owner's rule (2026-12-17): a single landing's or PR's dip never holds anything and never triggers a rerun; these
# numbers are report-only. The caller wraps this in gate_busy.sh's timed-run rules (quiet machine, CI checked);
# a run set aside there is simply missing from the series. Always exits 0 unless the arguments are wrong.
set -u
[ $# = 6 ] || { echo "usage: $0 LANDING CAPTURE_BIN OUT_DIR SERIES STATE CHROME_REF" >&2; exit 2; }
L=$1; BIN=$2; O=$3; SERIES=$4; STATE=$5; REF=$6
[ -x "$BIN" ] || { echo "landing_bench: not executable: $BIN" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$O" || exit 2
one() {   # one run.py run into its own folder; adds its record to the series
  local tag=$1; shift
  local d="$O/$tag"; mkdir -p "$d"
  python3 "$HERE/run.py" --engine hiwave-headless --binary "$BIN" --label "landing-$L" --out "$d" "$@" > "$d/run.log" 2>&1
  echo "landing $L $tag rc $?"
  for r in "$d"/*.json; do
    [ -f "$r" ] && python3 "$HERE/trend.py" add-record "$SERIES" "$r" --landing "$L" --when "$(date -u +%FT%TZ)"
  done
}
one c2x --suite census2x --quick --chrome-ref "$REF"
d="$O/c2x-counters"; mkdir -p "$d"
python3 "$HERE/run.py" --suite census2x --engine hiwave-headless --binary "$BIN" --counters --label "landing-$L" \
    --out "$d" > "$d/run.log" 2>&1; echo "landing $L c2x-counters rc $? (counters kept in $d, not scored)"
for i in 1 2 3; do one "sp$i" --suite speedometer; done
one mm --suite motionmark
python3 "$HERE/trend.py" check "$SERIES" --state "$STATE"
exit 0
