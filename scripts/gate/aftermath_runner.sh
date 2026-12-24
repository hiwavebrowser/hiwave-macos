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
# GATE-QUEUE-PRIORITY (batch 265 waited 1 h behind a c2x-periodic job): routine jobs yield to gate jobs, within an
# age cap so they cannot starve; rules in docs/GATES.md (Serial queue priority).
set -u
export GATE_STATE_DIR="${GATE_STATE_DIR:-$HOME/repos/gate-state}"
export GATE_QUEUE_DIR="${GATE_QUEUE_DIR:-$GATE_STATE_DIR/queue}"
export GATE_ARTIFACT_DIR="${GATE_ARTIFACT_DIR:-$GATE_STATE_DIR/artifacts}"
export STRESS_SUITES="${STRESS_SUITES:-$GATE_STATE_DIR/stress-suites}"   # tools/stress: no default of its own
Q="$GATE_QUEUE_DIR"; D="$Q/done"; L="$Q/runner.log"
mkdir -p "$D" "$GATE_ARTIFACT_DIR" || exit 1
log() { echo "[$(date '+%F %T')] $*" >> "$L"; }
log "runner start pid $$ (tty $([ -t 0 ] && tty || echo none))"
. "$(cd "$(dirname "$0")" && pwd)/gate_queue_legacy.sh" || { log "missing gate_queue_legacy.sh"; exit 1; }
legacy_queue_link
ROUTINE=${AFTERMATH_RUNNER_ROUTINE:-c2x-periodic-[0-9]* c2x-dev-[0-9a-f]* periodic-20[0-9][0-9]-* lb-weekly-20[0-9][0-9]-*}
ROUTINE_MAX_AGE_S=$(( ${AFTERMATH_RUNNER_ROUTINE_MAX_AGE_H:-4} * 3600 ))   # older: it runs as a gate job would
PAUSE_MAX=${AFTERMATH_RUNNER_PAUSE_MAX:-3}   # jobs run per pause before the routine job gets the machine back
is_routine() {   # name: 0 when it matches a ROUTINE pattern
  local p rc=1
  set -f   # the patterns must not expand against files in the cwd
  for p in $ROUTINE; do
    # shellcheck disable=SC2254  # the patterns are globs on purpose
    case $1 in $p) rc=0; break ;; esac
  done
  set +f
  return $rc
}
# date -r <file> reads the mtime in BSD and GNU date alike (GNU `stat -f %m` is a filesystem query, not the mtime)
age_s() { echo $(( $(date +%s) - $(date -r "$1" +%s 2>/dev/null || date +%s) )); }
urgent() {   # path: a non-routine job, or a routine one queued longer than the age cap
  is_routine "$(basename "$1" .cmd)" || return 0
  [ "$(age_s "$1")" -ge "$ROUTINE_MAX_AGE_S" ]
}
next_job() {   # [priority [EXCLUDE]]: the oldest urgent .cmd only (never EXCLUDE); else that, or the oldest routine one
  local f first=""
  while IFS= read -r f; do
    [ -n "$f" ] && [ "$f" != "${2:-}" ] || continue
    urgent "$f" && { echo "$f"; return 0; }
    [ -n "$first" ] || first=$f
  done < <(ls -tr "$Q"/*.cmd 2>/dev/null)
  [ "${1:-}" = priority ] && return 1
  [ -n "$first" ] && echo "$first"
}
HERE="$(cd "$(dirname "$0")" && pwd)"
refused() {   # path name: 0 when the job would start Chrome without the keychain switches (chrome_rule.py says so in its log); a check that fails itself refuses nothing
  python3 "$HERE/chrome_rule.py" "$1" >> "$D/$2.log" 2>/dev/null
  [ $? = 3 ]
}
run_job() {   # path: run it in the foreground, as the runner always has
  local next=$1 name rc
  name=$(basename "$next" .cmd)
  log "run $name"
  echo "[$(date '+%F %T')] START $name" > "$D/$name.log"
  if refused "$next" "$name"; then rc=3; else bash "$next" >> "$D/$name.log" 2>&1; rc=$?; fi
  echo "EXIT $rc $(date '+%F %T')" >> "$D/$name.log"
  mv "$next" "$D/$name.cmd"
  log "done $name rc=$rc"
}
run_routine() {   # path: run it in its own process group and let queued jobs in at its yield points
  local next=$1 name rc pid p n
  name=$(basename "$next" .cmd)
  rm -f "$Q/yield" "$Q/yield.paused"
  log "run $name"
  echo "[$(date '+%F %T')] START $name" > "$D/$name.log"
  set -m; bash "$next" >> "$D/$name.log" 2>&1 & pid=$!; set +m   # -m: its own group, so a stop reaches its children
  ROUTINE_PID=$pid
  while kill -0 "$pid" 2>/dev/null; do
    if p=$(next_job priority "$next"); then
      [ -e "$Q/yield" ] || { echo "$name $pid" > "$Q/yield"; log "routine $name asked to yield to $(basename "$p" .cmd)"; }
      if [ -e "$Q/yield.paused" ]; then
        log "routine $name paused"
        n=0
        while [ "$n" -lt "$PAUSE_MAX" ] && p=$(next_job priority "$next"); do run_job "$p"; n=$((n + 1)); done
        rm -f "$Q/yield"; log "routine $name resumes"
        while [ -e "$Q/yield.paused" ] && kill -0 "$pid" 2>/dev/null; do sleep 1; done
        sleep "${AFTERMATH_RUNNER_RESUME_S:-60}"   # the routine job's next step gets the machine before another yield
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
stop() {   # the routine job's whole process group (its pid is the group id), then the runner
  log "runner stop pid $$"
  [ -n "$ROUTINE_PID" ] && kill -TERM -- "-$ROUTINE_PID" 2>/dev/null
  rm -f "$Q/yield"; exit 0
}
trap stop INT TERM HUP   # HUP: a closed terminal (R2 6414741510 on #2056)
while :; do
  legacy_queue_check
  next=$(next_job)
  if [ -z "$next" ]; then sleep 5; continue; fi
  # the runner's own routine jobs start no Chrome by hand; the poller has looked at them too
  if urgent "$next"; then run_job "$next"; else run_routine "$next"; fi
done
