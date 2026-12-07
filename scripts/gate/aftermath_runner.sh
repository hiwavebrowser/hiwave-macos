#!/bin/bash
# aftermath_runner.sh: run gate command files dropped into ~/gate-queue, one at a time, as a child of this shell.
#
# Start it in a plain Terminal tab on Aftermath (not tmux): what it runs then inherits Terminal's Screen Recording
# and Accessibility grants and the GUI session, which the real-window stage needs. No network listener: work arrives
# as files, written over SSH.
#
#   queue:  ~/gate-queue/<name>.cmd     a bash script; write it as <name>.cmd.tmp, then mv it to <name>.cmd
#   output: ~/gate-queue/done/<name>.log   the script's stdout and stderr, then "EXIT <code> <time>"
#   after:  the .cmd moves to ~/gate-queue/done/<name>.cmd; the runner's own log is ~/gate-queue/runner.log
#
# Oldest first (by modification time), every 5 s. Ctrl-C stops it between and during jobs (the job gets the signal).
set -u
Q="$HOME/gate-queue"; D="$Q/done"; L="$Q/runner.log"
mkdir -p "$D"
log() { echo "[$(date '+%F %T')] $*" >> "$L"; }
log "runner start pid $$ (tty $([ -t 0 ] && tty || echo none))"
trap 'log "runner stop pid $$"; exit 0' INT TERM
while :; do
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
