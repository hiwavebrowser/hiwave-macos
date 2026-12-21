# routine_yield.sh: sourced by routine jobs; call gate_yield_point between steps (aftermath_runner.sh GATE-QUEUE-PRIORITY).
# A gate.busy / gate.handed this job holds is released for the pause and taken again after, or the jobs run in the
# pause would wait on it forever; held by its parent (which this shell cannot release), the job does not pause.
gate_yield_point() {
  local q="${GATE_QUEUE_DIR:-${GATE_STATE_DIR:-$HOME/repos/gate-state}/queue}" share="${GATE_BUSY_DIR:-/Users/Shared/hiwave-ci}"
  local m held="" what=""
  [ -e "$q/yield" ] || return 0
  for m in busy handed; do
    grep -q " pid $PPID\$" "$share/gate.$m" 2>/dev/null && { echo "[$(date '+%F %T')] yield: refused, the parent holds gate.$m"; return 0; }
    grep -q " pid $$\$" "$share/gate.$m" 2>/dev/null && held=1
  done
  if [ -n "$held" ]; then
    if ! type gate_busy_end >/dev/null 2>&1 || ! type gate_busy >/dev/null 2>&1; then
      echo "[$(date '+%F %T')] yield: refused, this job holds gate.busy and gate_busy.sh is not sourced"; return 0
    fi
    what=${GATE_BUSY_WHAT:-routine}
    gate_busy_end; unset GATE_BUSY_HELD
    echo "[$(date '+%F %T')] yield: released gate.busy ($what) for the pause"
  fi
  echo "[$(date '+%F %T')] yield: paused for queued gate work"
  : > "$q/yield.paused"
  while [ -e "$q/yield" ]; do sleep 5; done
  rm -f "$q/yield.paused"
  echo "[$(date '+%F %T')] yield: resumed"
  [ -n "$held" ] && gate_busy "$what"
  return 0
}
