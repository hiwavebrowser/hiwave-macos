#!/bin/bash
# aftermath_runner.sh: run gate command files dropped into $GATE_QUEUE_DIR, one at a time, as a child of this shell.
#
# Start it in a plain Terminal tab on Aftermath (not tmux): what it runs then inherits Terminal's Screen Recording
# and Accessibility grants and the GUI session, which the real-window stage needs. No network listener: work arrives
# as files, written over SSH.
#
#   queue:  $GATE_QUEUE_DIR/<name>.cmd     a bash script; write it as <name>.cmd.tmp, then mv it to <name>.cmd
#   output: $GATE_QUEUE_DIR/done/<name>.log   the script's stdout and stderr, then "EXIT <code> <time>"
#   after:  the .cmd moves to $GATE_QUEUE_DIR/done/<name>.cmd; the runner's own log is $GATE_QUEUE_DIR/runner.log
#
# GATE-STATE-RELOCATE (owner 2026-12-09: the tool was cluttering the home folder): every path this runner reads or
# writes is under $GATE_QUEUE_DIR (default $GATE_STATE_DIR/queue) and $GATE_ARTIFACT_DIR (default
# $GATE_STATE_DIR/artifacts), with GATE_STATE_DIR defaulting to ~/repos/gate-state. Nothing lands in $HOME itself.
# Jobs inherit the three variables and should put their own run dirs, build targets and scratch files under
# $GATE_ARTIFACT_DIR (e.g. GATE_S=$GATE_ARTIFACT_DIR/run<N>). Overrides must be absolute paths.
# During the switch-over ~/gate-queue is a symlink to $GATE_QUEUE_DIR (kept one week), so old habits still land;
# the runner makes that link on a host that lacks it and warns about jobs stranded in a real ~/gate-queue
# (gate_queue_legacy.sh).
#
# Oldest first (by modification time), every 5 s. Ctrl-C stops it between and during jobs (the job gets the signal).
set -u
export GATE_STATE_DIR="${GATE_STATE_DIR:-$HOME/repos/gate-state}"
export GATE_QUEUE_DIR="${GATE_QUEUE_DIR:-$GATE_STATE_DIR/queue}"
export GATE_ARTIFACT_DIR="${GATE_ARTIFACT_DIR:-$GATE_STATE_DIR/artifacts}"
Q="$GATE_QUEUE_DIR"; D="$Q/done"; L="$Q/runner.log"
mkdir -p "$D" "$GATE_ARTIFACT_DIR" || exit 1
log() { echo "[$(date '+%F %T')] $*" >> "$L"; }
log "runner start pid $$ (tty $([ -t 0 ] && tty || echo none))"
. "$(cd "$(dirname "$0")" && pwd)/gate_queue_legacy.sh" || { log "missing gate_queue_legacy.sh"; exit 1; }
legacy_queue_link
trap 'log "runner stop pid $$"; exit 0' INT TERM HUP   # HUP: a closed terminal (R2 6414741510 on #2056)
while :; do
  legacy_queue_check
  next=$(ls -tr "$Q"/*.cmd 2>/dev/null | head -1)
  if [ -z "$next" ]; then sleep 5; continue; fi
  name=$(basename "$next" .cmd)
  log "run $name"
  echo "[$(date '+%F %T')] START $name" > "$D/$name.log"
  bash "$next" >> "$D/$name.log" 2>&1
  rc=$?
  echo "EXIT $rc $(date '+%F %T')" >> "$D/$name.log"
  mv "$next" "$D/$name.cmd"
  log "done $name rc=$rc"
done
