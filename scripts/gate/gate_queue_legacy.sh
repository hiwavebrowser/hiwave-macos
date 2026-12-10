# gate_queue_legacy.sh: sourced by aftermath_runner.sh and aftermath_lanes.sh (needs $GATE_QUEUE_DIR and log()).
#
# GATE-STATE-RELOCATE transition. The queue used to be ~/gate-queue; it is now $GATE_QUEUE_DIR. Writers outside
# the repo (agents over SSH, seat watchers, Aftermath's home scripts) still name ~/gate-queue, so:
#   - legacy_queue_link (once, at start): while the transition lasts (until GATE_LEGACY_LINK_UNTIL, default
#     2026-12-16), if ~/gate-queue is absent, make it a symlink to $GATE_QUEUE_DIR. A fresh runner host then
#     catches old-style writers too. After that date the runner stops creating it.
#   - legacy_queue_check (at start and on every pass): if ~/gate-queue is a real directory (not a link) holding
#     *.cmd files, no runner will ever run them: log a WARNING (once per change in what is stranded), also on stderr.
#     A link pointing somewhere other than $GATE_QUEUE_DIR is warned about once at start.
# GATE_LEGACY_QUEUE_LINK names the old path (default $HOME/gate-queue); set it empty to turn both off.
LEGACY_Q=${GATE_LEGACY_QUEUE_LINK-$HOME/gate-queue}
LEGACY_UNTIL=${GATE_LEGACY_LINK_UNTIL:-2026-12-16}
LEGACY_SAID=""

legacy_queue_link() {
  [ -n "$LEGACY_Q" ] || return 0
  if [ -L "$LEGACY_Q" ]; then
    local t; t=$(cd "$LEGACY_Q" 2>/dev/null && pwd -P)
    [ "$t" = "$(cd "$GATE_QUEUE_DIR" && pwd -P)" ] ||
      { log "WARNING: $LEGACY_Q is a link to ${t:-a missing dir}, not to $GATE_QUEUE_DIR; jobs written there will not run"
        echo "WARNING: $LEGACY_Q does not point at $GATE_QUEUE_DIR" >&2; }
  elif [ ! -e "$LEGACY_Q" ] && [[ "$(date +%F)" < "$LEGACY_UNTIL" ]]; then
    ln -s "$GATE_QUEUE_DIR" "$LEGACY_Q" 2>/dev/null && log "made transition link $LEGACY_Q -> $GATE_QUEUE_DIR (until $LEGACY_UNTIL)"
  fi
  return 0
}

legacy_queue_check() {
  [ -n "$LEGACY_Q" ] && [ -d "$LEGACY_Q" ] && [ ! -L "$LEGACY_Q" ] || { LEGACY_SAID=""; return 0; }
  local stranded; stranded=$(cd "$LEGACY_Q" && ls -1 ./*.cmd ./lanes/*.cmd 2>/dev/null | sed 's|^\./||' | tr '\n' ' ')
  [ "$stranded" = "$LEGACY_SAID" ] && return 0
  LEGACY_SAID=$stranded
  [ -n "$stranded" ] || return 0
  log "WARNING: $LEGACY_Q is a real directory, not a link to $GATE_QUEUE_DIR; these jobs will never run: $stranded"
  echo "WARNING: stranded jobs in $LEGACY_Q: $stranded" >&2
  return 0
}
