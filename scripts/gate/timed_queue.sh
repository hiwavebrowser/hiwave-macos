#!/bin/bash
# timed_queue.sh: where a timed job goes when it could not measure (gate_busy.sh gate_timed_begin, docs/GATES.md "Timed runs").
#     timed_queue.sh again <its .cmd> <its exit code>   last line of a timed job's .cmd: exit 75 (not quiet in time) goes to the
#                                           end of the serial queue, the third time to queue/after-tip; 76 (made way for
#                                           a waiting job that is not timed) goes to the end and is not counted; anything else: nothing
#     timed_queue.sh after-tip              the tip gate's last step, while it still holds the lanes: the waiting timed jobs
#                                           (queue/after-tip, then c2x-* in the queue), one by one, 20 min at most in all
set -u
Q=${GATE_QUEUE_DIR:-${GATE_STATE_DIR:-$HOME/repos/gate-state}/queue}
say() { echo "[$(date '+%F %T')] timed queue: $*"; }
base() { basename "$1" .cmd | sed -E 's/\.t[0-9]+-[0-9]+$//'; }
tries() { basename "$1" .cmd | sed -nE 's/.*\.t([0-9]+)-[0-9]+$/\1/p'; }
put() {   # from to: a copy with a fresh date, whole at once; the runner moves the original to done/ itself
  cp "$1" "$2.tmp" && touch "$2.tmp" && mv -f "$2.tmp" "$2"
}
again() {   # cmd rc
  local n t; n=$(base "$1"); t=$(tries "$1"); t=${t:-0}
  case $2 in 75) t=$((t + 1)) ;; 76) ;; *) return 0 ;; esac
  if [ "$t" -ge "${TIMED_TRIES:-3}" ]; then
    mkdir -p "$Q/after-tip" && put "$1" "$Q/after-tip/$n.cmd" && say "$n: not run $t times, waits for the next tip gate"
  else
    put "$1" "$Q/$n.t$t-$(date +%s).cmd" && say "$n: back to the end of the queue ($t of ${TIMED_TRIES:-3} tries used)"
  fi
}
after_tip() {   # a job stays in after-tip/ until it has ended by itself: one that is stopped, or whose machine is, is still there
  local f n rc stop="" serial=" " end=$(( $(date +%s) + ${TIMED_AFTER_TIP_S:-1200} ))
  trap 'stop=1' TERM INT HUP   # the signal goes to the whole group (tip.py STEP): the job that runs gets it too
  export GATE_TIMED_AFTER_TIP=$end
  mkdir -p "$Q/after-tip"
  for f in "$Q"/c2x-*.cmd; do   # out of the serial runner's sight first
    [ -e "$f" ] && mv -f "$f" "$Q/after-tip/$(base "$f").cmd" && serial="$serial$(basename "$f") "
  done
  for f in $(ls -tr "$Q/after-tip" | grep '\.cmd$'); do
    n=${f%.cmd}; f="$Q/after-tip/$f"
    [ -z "$stop" ] && [ "$(date +%s)" -lt "$end" ] || { say "$n: no time left, it keeps its place"; continue; }
    say "$n: runs now"
    TIMED_NO_REQUEUE=1 bash "$f" > "$Q/done/$n.after-tip.log" 2>&1; rc=$?
    if [ -n "$stop" ] || [ "$rc" = 75 ] || [ "$rc" = 76 ] || [ "$rc" -ge 128 ]; then say "$n: rc=$rc, not run: waits for the next tip gate"
    else mv -f "$f" "$Q/done/$n.cmd"; say "$n: rc=$rc"; fi
  done
  for f in $serial; do   # it had its place in the serial queue (mv keeps the date it is sorted by), and has not run
    n=$(base "$f"); [ -e "$Q/after-tip/$n.cmd" ] && mv "$Q/after-tip/$n.cmd" "$Q/$f" && say "$n: back in the serial queue"
  done
  return 0
}
case ${1:-} in
  again) [ $# = 3 ] && [ -f "$2" ] || { echo "usage: timed_queue.sh again CMD RC" >&2; exit 2; }
         [ -n "${TIMED_NO_REQUEUE:-}" ] || again "$2" "$3"
         exit "$3" ;;
  after-tip) after_tip ;;
  *) sed -n '2,8p' "$0" >&2; exit 2 ;;
esac
