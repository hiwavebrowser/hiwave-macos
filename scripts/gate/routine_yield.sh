# routine_yield.sh: sourced by routine jobs on the Aftermath serial queue (c2x-periodic, periodic, lb-weekly).
#
#   . "$REPO/scripts/gate/routine_yield.sh"
#   step_one; gate_yield_point; step_two; gate_yield_point; ...
#
# Call gate_yield_point between steps, never inside a timed run (it holds nothing). When the serial runner has
# asked this job to yield ($GATE_QUEUE_DIR/yield, written when a gate or other non-routine job is queued), it writes
# yield.paused and waits until the runner has run those jobs and removed yield (aftermath_runner.sh
# GATE-QUEUE-PRIORITY). Without a runner that asks, it returns at once.
gate_yield_point() {
  local q="${GATE_QUEUE_DIR:-${GATE_STATE_DIR:-$HOME/repos/gate-state}/queue}"
  [ -e "$q/yield" ] || return 0
  echo "[$(date '+%F %T')] yield: paused for queued gate work"
  : > "$q/yield.paused"
  while [ -e "$q/yield" ]; do sleep 5; done
  rm -f "$q/yield.paused"
  echo "[$(date '+%F %T')] yield: resumed"
}
