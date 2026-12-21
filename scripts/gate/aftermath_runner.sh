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
#
# GATE-QUEUE-PRIORITY (review/gate redesign, 2026-12-21: batch 265 waited 1 h behind a c2x-periodic job): a ROUTINE
# job (name matching AFTERMATH_RUNNER_ROUTINE, default "c2x-* periodic-* lb-weekly-*") starts only when no other job
# is queued, so gate jobs go first. A routine job runs in the background; when another job is queued meanwhile the
# runner writes $GATE_QUEUE_DIR/yield, and a routine job that calls gate_yield_point (routine_yield.sh) between its
# steps writes yield.paused and waits. The runner then runs every queued non-routine job and removes yield; the
# routine job carries on. A routine job with no yield points simply finishes first, as before.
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
ROUTINE=${AFTERMATH_RUNNER_ROUTINE:-c2x-* periodic-* lb-weekly-*}
is_routine() {   # name: 0 when it matches a ROUTINE pattern
  local p
  for p in $ROUTINE; do
    # shellcheck disable=SC2254  # the patterns are globs on purpose
    case $1 in $p) return 0 ;; esac
  done
  return 1
}
next_job() {   # arg "priority": the oldest non-routine .cmd only; else that, or the oldest routine one
  local f first=""
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    is_routine "$(basename "$f" .cmd)" || { echo "$f"; return 0; }
    [ -n "$first" ] || first=$f
  done < <(ls -tr "$Q"/*.cmd 2>/dev/null)
  [ "${1:-}" = priority ] && return 1
  [ -n "$first" ] && echo "$first"
}
run_job() {   # path: run it in the foreground, as the runner always has
  local next=$1 name rc
  name=$(basename "$next" .cmd)
  log "run $name"
  echo "[$(date '+%F %T')] START $name" > "$D/$name.log"
  bash "$next" >> "$D/$name.log" 2>&1
  rc=$?
  echo "EXIT $rc $(date '+%F %T')" >> "$D/$name.log"
  mv "$next" "$D/$name.cmd"
  log "done $name rc=$rc"
}
run_routine() {   # path: run it in the background and let queued jobs in at its yield points
  local next=$1 name rc pid p
  name=$(basename "$next" .cmd)
  rm -f "$Q/yield" "$Q/yield.paused"
  log "run $name"
  echo "[$(date '+%F %T')] START $name" > "$D/$name.log"
  bash "$next" >> "$D/$name.log" 2>&1 &
  pid=$!; ROUTINE_PID=$pid
  while kill -0 "$pid" 2>/dev/null; do
    if p=$(next_job priority); then
      [ -e "$Q/yield" ] || { echo "$name $pid" > "$Q/yield"; log "routine $name asked to yield to $(basename "$p" .cmd)"; }
      if [ -e "$Q/yield.paused" ]; then
        log "routine $name paused"
        while p=$(next_job priority); do run_job "$p"; done
        rm -f "$Q/yield"; log "routine $name resumes"
        while [ -e "$Q/yield.paused" ] && kill -0 "$pid" 2>/dev/null; do sleep 1; done
      fi
    fi
    sleep 5
  done
  wait "$pid"; rc=$?; ROUTINE_PID=""
  rm -f "$Q/yield" "$Q/yield.paused"
  echo "EXIT $rc $(date '+%F %T')" >> "$D/$name.log"
  mv "$next" "$D/$name.cmd"
  log "done $name rc=$rc"
}
ROUTINE_PID=""
trap 'log "runner stop pid $$"; [ -n "$ROUTINE_PID" ] && kill "$ROUTINE_PID" 2>/dev/null; rm -f "$Q/yield"; exit 0' INT TERM HUP   # HUP: a closed terminal (R2 6414741510 on #2056)
while :; do
  legacy_queue_check
  next=$(next_job)
  if [ -z "$next" ]; then sleep 5; continue; fi
  if is_routine "$(basename "$next" .cmd)"; then run_routine "$next"; else run_job "$next"; fi
done
