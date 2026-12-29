# one_instance.sh: sourced by the lanes runner before it logs its start. one_instance KIND LOG returns when this is the
# only runner of its queue; else it says which one is alive and exits 75. launchd starts the runner again every minute
# (KeepAlive), so a second start must be harmless, and must take over once the first is gone.
#   - the lock is a link $GATE_QUEUE_DIR/<KIND>.lock -> its pid (ln -s is atomic). A crash or a reboot leaves it behind, so
#     it counts only while that pid is a live process of the same script;
#   - a runner started before this file existed has no lock: the last "<KIND> start pid N" in its log names it.
_oi_alive() { [ -n "$1" ] && [ "$1" != "$$" ] && ps -ww -o command= -p "$1" 2>/dev/null | grep -qF "$(basename "$0")"; }
one_instance() {
  local kind=$1 logf=$2 lock="$GATE_QUEUE_DIR/$1.lock" p i
  p=$(sed -n "s/^\[[^]]*\] $kind start pid \([0-9][0-9]*\).*/\1/p" "$logf" 2>/dev/null | tail -1)
  _oi_alive "$p" && { echo "$kind: pid $p already runs this queue; not started" >&2; exit 75; }
  for i in 1 2 3; do
    if ln -s "$$" "$lock" 2>/dev/null; then
      sleep "${ONE_INSTANCE_SETTLE_S:-1}"   # another start that found the same stale lock may have replaced ours
      [ "$(readlink "$lock")" = "$$" ] && return 0
    fi
    p=$(readlink "$lock" 2>/dev/null)
    _oi_alive "$p" && { echo "$kind: pid $p already runs this queue; not started" >&2; exit 75; }
    [ "$p" != "$$" ] && [ "$(readlink "$lock" 2>/dev/null)" = "$p" ] && rm -f "$lock"   # stale
  done
  echo "$kind: could not take $lock; not started" >&2; exit 75
}
one_instance_end() { [ "$(readlink "$GATE_QUEUE_DIR/$1.lock" 2>/dev/null)" = "$$" ] && rm -f "$GATE_QUEUE_DIR/$1.lock"; return 0; }
