#!/bin/bash
# aftermath_lanes.sh: run FUNCTIONAL jobs dropped into $GATE_QUEUE_DIR/lanes side by side on Aftermath (owner 2026-12-04:
# "start the Aftermath lanes now"; the machine sat at ~7% CPU with one job at a time).
#
# The serial runner (aftermath_runner.sh, $GATE_QUEUE_DIR/*.cmd) stays as it is: batch gates, timed runs and the real
# window go there. This runner takes everything that only checks right or wrong and does not time anything:
# crate suites, verify sweeps, replays, WEB-1000 slices, diff-fuzz, WPT testharness runs, board captures.
# A job that measures time must NOT be queued here: it goes to the serial queue and uses gate_timed_begin.
#
#   queue:   $GATE_QUEUE_DIR/lanes/<name>.cmd   a bash script; write it as <name>.cmd.tmp, then mv it to <name>.cmd
#   running: $GATE_QUEUE_DIR/lanes/running/<name>.cmd
#   output:  $GATE_QUEUE_DIR/done/<name>.log   stdout+stderr, then "EXIT <code> <time>"; the .cmd moves to done/ after
#   log:     $GATE_QUEUE_DIR/lanes/lanes.log
#
# GATE-STATE-RELOCATE (owner 2026-12-09: the tool was cluttering the home folder): every path this runner reads or
# writes is under $GATE_QUEUE_DIR (default $GATE_STATE_DIR/queue) and $GATE_ARTIFACT_DIR (default
# $GATE_STATE_DIR/artifacts), with GATE_STATE_DIR defaulting to ~/repos/gate-state. Nothing lands in $HOME itself
# except the transition link ~/gate-queue -> $GATE_QUEUE_DIR (see gate_queue_legacy.sh).
#
# Rules, checked every 5 s before a job starts (a running job is never stopped):
#   - at most AFTERMATH_LANES jobs at once (default 3);
#   - none starts while a timed run holds or waits for the machine (gate.busy / gate.handed in the sharing dir,
#     see gate_busy.sh), or while an exclusive real window holds gate.smoke (smoke.py, SMOKE_WINDOW_EXCLUSIVE=1): the lanes drain;
#   - none starts while the serial runner runs a batch gate (a job named AFTERMATH_LANES_GATE_JOBS, default a-gate*;
#     LANE-YIELDS-TO-GATE 2026-12-18: lane job orc-1 overlapped gate 256's headless step, the load went to 8 and a
#     byte-cap test failed). gate.busy does not cover it: a gate holds it only for its timed stages, not its crate
#     suites. The signal is the serial runner's log: its last "run <name>", with no "done" and no runner start or
#     stop after it, and no EXIT line in done/<name>.log yet; and the runner that logged it still alive: the pid of
#     the last "runner start pid N" is a live aftermath_runner.sh (R2 6414741510 on #2056: a runner killed, hung up
#     or lost to a reboot writes no "runner stop", and after a reboot its pid may be another process's). Each poll
#     reads the log's last 200 lines, not the whole file;
#     ... except what the running gate waits on (GATE-PREREQ-LANE 2026-12-18: a batch gate waits on its own lane
#     check, sgNNN, so holding it stalled both). The gate's job writes the names of the lane jobs it waits on, one bare
#     name per line (whitespace around it is ignored), into $GATE_QUEUE_DIR/lanes/gate-waits/<its job name> (e.g. lanes/gate-waits/a-gate258 holding sg258).
#     Only those jobs start, and only while that gate is the one running; every other lane job still waits;
#   - none but a running smoke's shards starts while a fixed run of the tip gate (a-gate-tip-*, not -idle) waits in the serial queue;
#     ... except one worker build, once a run, when that run has begun and waited LANES_FULL_WAITS_MIN for a job that still runs
#     here (beside_full, owner 2026-12-25). The run does not wait for it as well;
#   - a running smoke's shards go before every other job (next_job);
#   - none starts while less than DISK_BUILD_MIN_GB is free (limits.env; a smoke's shard: DISK_SHARD_MIN_GB): it keeps its
#     place in the queue instead of starting and giving up;
#   - none starts less than LANES_START_GAP_S after the last one, and no full check (smk-pr*, a group's smk-g*) while LANES_FULL_CHECKS_MAX of
#     them run: other jobs go past it then. A running smoke's shards are free of both (limits.env);
#   - no worker job that builds while LANES_BUILDS_MAX of them run (owner 2026-12-24: builds side by side slow the machine down). Every job
#     that is not a full check or a shard counts as one that builds, unless a line of its script starts with "# no-build" and no line calls cargo,
#     rustc or xcodebuild: a build inside another script does not show here. "# no-build" jobs go past the ones that wait;
#   - none starts while a serial job that needs a quiet machine waits or runs (quiet.sh, through gate.smoke);
#   - none starts while the 1-minute load is at or above AFTERMATH_LANES_LOAD (default 12, machine.toml load_max).
# Each job gets LANE_SLOT (1..N) and runs under nice 10; a job that builds should use its own target dir
# (e.g. CARGO_TARGET_DIR=$GATE_ARTIFACT_DIR/lane-target-$LANE_SLOT, cloned from a warm one), not a dir another lane uses.
# A job that runs the whole engine suite runs it in two halves side by side: shared_build.sh `halves`, two_halves.py.
#
# When a job ends the runner trims the target it used (*.o files, old test binaries). The hourly sweep (cleanup.py sweep)
# deletes a target idle for DISK_TARGET_IDLE_MIN that no queued, running or parked job names. To keep one longer:
# echo "2026-12-22T09:00 why" > <target>/KEEP (12 h at most). AFTERMATH_LANES_CLEANUP=0 turns the trim off.
#
# Started by launchd at login and again whenever it ends (install_lanes.sh); a second one refuses to start.
# Stop it with: kill <pid> (from lanes.log); running jobs finish on their own. Each running job has
# running/<name>.pid ("<slot> <pid>"): a restarted runner keeps that slot busy while the job lives, then takes its exit
# code from running/<name>.rc (lane_job.sh). A job the machine's restart ended, a crash or an ordinary one, is queued again, once,
# unless its script has a line "# no-rerun".
set -u
export GATE_STATE_DIR="${GATE_STATE_DIR:-$HOME/repos/gate-state}"
export GATE_QUEUE_DIR="${GATE_QUEUE_DIR:-$GATE_STATE_DIR/queue}"
export GATE_ARTIFACT_DIR="${GATE_ARTIFACT_DIR:-$GATE_STATE_DIR/artifacts}"
export STRESS_SUITES="${STRESS_SUITES:-$GATE_STATE_DIR/stress-suites}"   # tools/stress: no default of its own
Q="$GATE_QUEUE_DIR/lanes"; R="$Q/running"; D="$GATE_QUEUE_DIR/done"; L="$Q/lanes.log"
N=${AFTERMATH_LANES:-3}; LOAD_MAX=${AFTERMATH_LANES_LOAD:-12}
SHARE=${GATE_BUSY_DIR:-/Users/Shared/hiwave-ci}
SERIAL_LOG="$GATE_QUEUE_DIR/runner.log"; GATE_JOBS=${AFTERMATH_LANES_GATE_JOBS:-a-gate*}
GATE_WAITS="$Q/gate-waits"   # <gate job name>: the lane jobs that gate waits on, one name per line
mkdir -p "$R" "$D" "$GATE_ARTIFACT_DIR" || exit 1
log() { echo "[$(date '+%F %T')] $*" >> "$L"; }
# LANE-FD-LIMIT: jobs inherit this runner's open-file limit. A macOS login shell has 256, and the engine's loopback
# tests open more at once: develop ad8d3e8ab's headless engine tests failed 227 times with "Too many open files"
# at 256 and passed 552/552 at 10240 (2026-12-15). AFTERMATH_LANES_NOFILE overrides it.
NOFILE=${AFTERMATH_LANES_NOFILE:-10240}
ulimit -n "$NOFILE" 2>/dev/null || log "could not raise the open-file limit to $NOFILE (it is $(ulimit -n))"
# KEEP-RULES (2026-12-17, approved): lane builds keep no incremental state. Each lane target held 3-13 GB of it, and
# lane jobs rebuild from a cloned warm target rather than edit in place. A job may set its own; AFTERMATH_LANES_INCREMENTAL
# overrides the default.
export CARGO_INCREMENTAL="${AFTERMATH_LANES_INCREMENTAL:-0}"

HERE="$(cd "$(dirname "$0")" && pwd)"
export_limits() {   # the shared limits (limits.env) into every job's environment, read again at every look; a complaint is logged once
  local kv err
  for kv in $(python3 "$HERE/limits.py" 2>"$Q/limits.err"); do export "${kv?}"; done
  err=$(cat "$Q/limits.err" 2>/dev/null)
  [ "$err" = "${LIMITS_SAID:-}" ] || { [ -z "$err" ] || log "$err"; LIMITS_SAID=$err; }
}

guard() {   # job_guard.py: ends a job that holds too much memory, names a silent one; a complaint of its own is logged once
  local line err
  while IFS= read -r line; do log "$line"; done < <(python3 "$HERE/job_guard.py" "$R" "$D" 2>"$Q/guard.err")
  err=$(tail -1 "$Q/guard.err" 2>/dev/null)
  [ "$err" = "${GUARD_SAID:-}" ] || { [ -z "$err" ] || log "guard: $err"; GUARD_SAID=$err; }
}

timed_holds() {   # 0 if a live timed run holds or waits for the machine, or an exclusive smoke window (gate.smoke)
  local m p
  for m in busy handed smoke; do
    p=$(sed -n 's/.* pid \([0-9][0-9]*\)$/\1/p' "$SHARE/gate.$m" 2>/dev/null)
    [ -n "$p" ] && kill -0 "$p" 2>/dev/null && return 0
  done
  return 1
}
SERIAL_PID=""   # the pid of the serial runner's last "runner start", kept between polls
SERIAL_READ_SIZE=""   # runner.log's size when the whole log was last read for its newest start
serial_runner_alive() { [ -n "$1" ] && kill -0 "$1" 2>/dev/null && ps -ww -o command= -p "$1" 2>/dev/null | grep -q 'aftermath_runner\.sh'; }
serial_log_size() { wc -c < "$SERIAL_LOG" 2>/dev/null | tr -d ' '; }
serial_start_pid() {   # the whole log read for its newest "runner start pid N" (into SERIAL_PID), and its size noted
  SERIAL_READ_SIZE=$(serial_log_size)
  SERIAL_PID=$(sed -n 's/^\[[^]]*\] runner start pid \([0-9][0-9]*\).*/\1/p' "$SERIAL_LOG" 2>/dev/null | tail -1)
}
GATE_JOB=""     # set by gate_job_running: the batch gate the serial runner is running
# Called in this shell, never in $(...): a subshell would lose SERIAL_PID and read the whole log every poll
# (delta R2 6414930895 on #2056). The gate's name comes back in GATE_JOB.
gate_job_running() {   # 0 (GATE_JOB = its name) if the serial runner is running a batch gate
  local recent last n p
  GATE_JOB=""
  recent=$(tail -n 200 "$SERIAL_LOG" 2>/dev/null)
  p=$(printf '%s\n' "$recent" | sed -n 's/^\[[^]]*\] runner start pid \([0-9][0-9]*\).*/\1/p' | tail -1)
  if [ -n "$p" ]; then SERIAL_PID=$p
  elif [ -z "$SERIAL_PID" ]; then   # once, when the start is older than the tail: read the whole log for it
    serial_start_pid
  fi
  last=$(printf '%s\n' "$recent" | grep -E '^\[[^]]*\] (run |done |runner start|runner stop)' | tail -1)
  case $last in *"] run "*) n=${last#*] run } ;; *) return 1 ;; esac
  # shellcheck disable=SC2254  # GATE_JOBS is a pattern on purpose
  case $n in $GATE_JOBS) ;; *) return 1 ;; esac
  grep -q '^EXIT ' "$GATE_QUEUE_DIR/done/$n.log" 2>/dev/null && return 1
  # The runner that started it must still be running: a dead pid, or one reused by another process, holds nothing.
  # A cached pid that is dead may be stale: the runner restarted and its new start scrolled out of the tail before
  # this poll (R2 6415070282 on #2056), however long ago the dead pid was first seen (R2 6419897941 on #2061). Only
  # runners write the log, so when it has grown since the whole log was last read, it is read again; a dead runner
  # with nothing after it costs one read in all (the first poll's read counts).
  if ! serial_runner_alive "$SERIAL_PID" && [ "$(serial_log_size)" != "$SERIAL_READ_SIZE" ]; then
    serial_start_pid
  fi
  serial_runner_alive "$SERIAL_PID" || return 1
  GATE_JOB=$n
}
gate_wanted() {   # prints the first queued lane job the running gate ($GATE_JOB) names as one it waits on; 1 if none
  local f="$GATE_WAITS/$GATE_JOB" w
  [ -n "$GATE_JOB" ] && [ -r "$f" ] || return 1
  # A last line with no newline still counts; leading and trailing whitespace (a CRLF's "\r", spaces around the
  # name) is stripped, inner whitespace is kept, so "sg 999" names no job (R2 6420617411 on #2065, R2 6421268322 on
  # #2072, R2 6421945448 on #2074).
  while IFS= read -r w || [ -n "$w" ]; do
    w=${w#"${w%%[![:space:]]*}"}; w=${w%"${w##*[![:space:]]}"}
    case $w in *[[:space:]]*) continue ;; esac
    case $w in ''|*/*|.*) continue ;; esac   # a bare job name only
    [ -e "$Q/$w.cmd" ] && { echo "$Q/$w.cmd"; return 0; }
  done < "$f"
  return 1
}
load_high() {    # 0 if the 1-minute load is at or above LOAD_MAX (compared as a decimal: 11.9 < 12 but 12.0 holds)
  sysctl -n vm.loadavg | awk -v max="$LOAD_MAX" '{ exit !($2 + 0 >= max + 0) }'
}
load1() { sysctl -n vm.loadavg | awk '{print $2}'; }

PID_OF=()    # slot -> pid (indexed: /bin/bash on macOS is 3.2, no -A)
NAME_OF=()   # slot -> job name

ADOPTED=()   # slot -> 1 when the job was started by an earlier runner (no exit code to collect)

finish() {   # slot rc: write the EXIT line, move the .cmd to done/, free the slot
  local s=$1 rc=$2 n=${NAME_OF[$1]}
  rm -f "$R/$n.rc" "$R/$n.cut" "$R/$n.requeued" "$R/$n.quiet" "$R/$n.beside"
  local began; began=$(date -r "$R/$n.pid" +%s 2>/dev/null || date +%s)
  echo "EXIT $rc $(date '+%F %T')" >> "$D/$n.log"
  mv -f "$R/$n.cmd" "$D/$n.cmd"; rm -f "$R/$n.pid"
  log "done $n slot $s rc=$rc"
  # Whatever its result: trim the build folder it used (cleanup.py; its log is $GATE_STATE_DIR/cleanup.log). In the background: the slot is free for the next job at once.
  [ "${AFTERMATH_LANES_CLEANUP:-1}" = 1 ] && nice -n 10 python3 "$HERE/cleanup.py" job "$n" "$began" >/dev/null 2>>"$L" &
  unset "PID_OF[$s]" "NAME_OF[$s]" "ADOPTED[$s]"
}

reap() {
  local s p rc
  for s in "${!PID_OF[@]}"; do
    p=${PID_OF[$s]}
    # An adopted job is over when its exit code is there: its pid may be another process's by now.
    if ! kill -0 "$p" 2>/dev/null || { [ -n "${ADOPTED[$s]:-}" ] && [ -e "$R/${NAME_OF[$s]}.rc" ]; }; then
      # Told to stop just now: if that is a shutdown, this runner is next, and the job stays here for the one after the restart.
      cut_short "${NAME_OF[$s]}" && ! is_shard "${NAME_OF[$s]}" &&
        [ $(($(date +%s) - $(date -r "$R/${NAME_OF[$s]}.rc" +%s))) -lt "${AFTERMATH_LANES_CUT_WAIT_S:-20}" ] && continue
      if [ -n "${ADOPTED[$s]:-}" ]; then rc=$(left_rc "${NAME_OF[$s]}"); else wait "$p"; rc=$?; fi
      finish "$s" "$rc"
    fi
  done
}

left_rc() {   # name: the exit code lane_job.sh left, or "unknown"
  local rc; rc=$(cat "$R/$1.rc" 2>/dev/null)
  case $rc in ''|*[!0-9]*) echo unknown ;; *) echo "$rc" ;; esac
}

cut_short() { [ -e "$R/$1.cut" ] && [ -e "$R/$1.rc" ] && [ "$(left_rc "$1")" != 0 ]; }   # name: it got a SIGTERM and did not end well

boot_s() { sysctl -n kern.boottime | sed -n 's/^{ sec = \([0-9]*\),.*/\1/p'; }

runs_job() { ps -ww -o command= -p "$1" 2>/dev/null | grep -qF "/$2.cmd"; }   # pid name: that pid is that job, whatever the clock says

# May this job run twice? Not a shard (its smoke is gone), not one that was requeued before, not one that says no: a job
# that posts, pushes, tags or deletes outside its own folder puts "# no-rerun" on a line of its own.
may_requeue() { ! is_shard "$1" && [ -e "$R/$1.cmd" ] && [ ! -e "$R/$1.requeued" ] && ! grep -qE '^# no-rerun' "$R/$1.cmd"; }

requeue() {   # name: a job the machine's restart ended runs again from the start, once, in its old place in the queue
  log "requeued $1: the machine restarted while it ran"
  mv -f "$D/$1.log" "$D/$1.before-restart.log" 2>/dev/null
  : > "$R/$1.requeued"
  rm -f "$R/$1.pid" "$R/$1.rc" "$R/$1.cut" "$R/$1.quiet"; mv -f "$R/$1.cmd" "$Q/$1.cmd"
}

adopt() {   # after a restart: keep the slot of a job an earlier runner started, or close it out if it is gone
  local f n s p boot; boot=$(boot_s)
  for f in "$R"/*.pid; do
    [ -e "$f" ] || continue
    n=$(basename "$f" .pid); read -r s p < "$f"
    case "$s$p" in ''|*[!0-9]*) log "bad pid file $f"; continue ;; esac
    if [ -n "$boot" ] && [ "$(date -r "$f" +%s)" -lt "$boot" ] && { [ ! -e "$R/$n.rc" ] || cut_short "$n"; } && ! runs_job "$p" "$n"; then
      # Started before this boot and not alive as itself (kern.boottime moves when the clock is set): the pid means nothing.
      if may_requeue "$n"; then requeue "$n"; continue; fi
      PID_OF[$s]=$p; NAME_OF[$s]=$n; ADOPTED[$s]=1
      if [ -e "$R/$n.rc" ]; then finish "$s" "$(left_rc "$n")"; else finish "$s" "unknown (the machine restarted while it ran)"; fi
      continue
    fi
    PID_OF[$s]=$p; NAME_OF[$s]=$n
    if [ ! -e "$R/$n.rc" ] && kill -0 "$p" 2>/dev/null; then ADOPTED[$s]=1; log "adopted $n slot $s pid $p (started by an earlier runner)"
    elif [ -e "$R/$n.rc" ]; then ADOPTED[$s]=1; finish "$s" "$(left_rc "$n")"
    else ADOPTED[$s]=1; finish "$s" "unknown (the runner stopped while it ran)"; fi
  done
  for f in "$R"/*.cmd; do   # a .cmd with no pid file: started by a runner older than pid files; say so, leave it
    [ -e "$f" ] || continue
    [ -e "$R/$(basename "$f" .cmd).pid" ] || log "orphan $(basename "$f") in running/ (no pid file); left in place"
  done
}

# A running smoke waits for its shards and holds a lane meanwhile: they go before every other job (they are always the
# newest, and waited behind 50 others on 2026-12-22). smoke.py shard_name.
SHARD_RE='^smoke(g[0-9]+[a-z]?|[0-9]+)-[0-9a-f]+-[0-9a-f]+-.+-s[0-9]+$'
is_shard() { [[ $1 =~ $SHARD_RE ]]; }
is_full() { [[ $1 =~ ^smk-(pr[0-9]+|g[0-9]+[a-z]?)- ]]; }   # a full check: its build and suites (smoke_poll.py job_name, group.py); its window is a serial job
full_high() {   # as many full checks run as may
  local n k=0
  for n in ${NAME_OF[@]+"${NAME_OF[@]}"}; do is_full "$n" && k=$((k + 1)); done
  [ "$k" -ge "${LANES_FULL_CHECKS_MAX:-1}" ]
}
builds() {   # file: a worker job that builds, or may
  local n; n=$(basename "$1" .cmd)
  is_shard "$n" && return 1
  is_full "$n" && return 1
  grep -qE '^# no-build([^[:alnum:]_-]|$)' "$1" 2>/dev/null || return 0
  grep -vE '^[[:space:]]*#' "$1" | grep -qE '(^|[^[:alnum:]_.-])(cargo|rustc|xcodebuild)([[:space:]"'"'"',]|$)'
}
builds_running() { local n k=0; for n in ${NAME_OF[@]+"${NAME_OF[@]}"}; do builds "$R/$n.cmd" && k=$((k + 1)); done; echo "$k"; }
BUILDS_MAX=1
builds_max() {   # sets BUILDS_MAX, once a look: LANES_BUILDS_MAX, but one with a full check that runs, waits or is due soon (owner 2026-12-25)
  local n
  BUILDS_MAX=${LANES_BUILDS_MAX:-1}
  [ "$BUILDS_MAX" -gt 1 ] || return 0
  for n in ${NAME_OF[@]+"${NAME_OF[@]}"}; do is_full "$n" && BUILDS_MAX=1; done
  if full_waiting || tip_due >/dev/null || python3 "$HERE/tip.py" soon "${LANES_FULL_SOON_MIN:-20}" 2>/dev/null; then BUILDS_MAX=1; fi
}
builds_high() { [ "$(builds_running)" -ge "$BUILDS_MAX" ]; }   # as many worker jobs that build run as may
shared_of() { sed -nE 's/^[^#]*shared_build\.sh"? +(engine|app).*/\1/p' "$1" 2>/dev/null | head -1; }   # file: the shared build folder it takes
shared_held() {   # file: a running job has that folder until it ends, also when it only measures by now
  local k n; k=$(shared_of "$1")
  [ -n "$k" ] || return 1
  for n in ${NAME_OF[@]+"${NAME_OF[@]}"}; do [ "$(shared_of "$R/$n.cmd")" = "$k" ] && return 0; done
  return 1
}
full_waiting() { local f; for f in "$Q"/*.cmd; do is_full "$(basename "$f" .cmd)" && return 0; done; return 1; }
worker_waiting() { local f; for f in "$Q"/*.cmd; do [ -e "$f" ] && ! is_full "$(basename "$f" .cmd)" && return 0; done; return 1; }
all_wait() {   # why no waiting job may start, when none may
  local why=""
  full_waiting && full_high && why="${LANES_FULL_CHECKS_MAX:-1} full checks run"
  worker_waiting && builds_high && why="$why${why:+, }$BUILDS_MAX worker builds run"
  echo "${why:-no waiting job may run beside those that run}"
}
mark_full() {   # gate.full names the full check that runs: CI starts one job at a time meanwhile (ci_job_started.sh)
  local s now="" f="$SHARE/gate.full"
  for s in $(seq 1 "$N"); do
    [ -n "${PID_OF[$s]:-}" ] && is_full "${NAME_OF[$s]:-}" && { now="${NAME_OF[$s]} pid ${PID_OF[$s]}"; break; }
  done
  [ -d "$SHARE" ] && [ "$now" != "$(cat "$f" 2>/dev/null)" ] || return 0
  if [ -n "$now" ]; then echo "$now" > "$f.tmp" 2>/dev/null && mv "$f.tmp" "$f"; else rm -f "$f"; fi
}
tip_due() {   # a fixed run of the tip gate waits in the serial queue: its name (one between the slots, -idle, waits for the lanes instead)
  local f
  [ -n "$SERIAL_PID" ] || serial_start_pid
  serial_runner_alive "$SERIAL_PID" || return 1   # nobody would start it
  for f in "$GATE_QUEUE_DIR"/a-gate-tip-*.cmd; do
    case $f in *-idle.cmd) continue ;; esac
    [ -e "$f" ] && { basename "$f" .cmd; return 0; }
  done
  return 1
}
beside_full() {   # the oldest worker build that may start beside a tip run that has waited so long (GATE_JOB: call gate_job_running first)
  local f n t k last="$D/$GATE_JOB.log"
  [[ $GATE_JOB == a-gate-tip-* ]] && [ "${LANES_BUILDS_MAX:-1}" -gt 1 ] || return 1
  [ "$(cat "$Q/gate-beside" 2>/dev/null)" != "$GATE_JOB" ] || return 1   # it had its one
  [[ $(tail -1 "$last" 2>/dev/null) == *"] waits for "* ]] || return 1
  t=$(sed -n 's/^\[\([^]]*\)\] START .*/\1/p' "$last" | head -1)
  t=$(date -j -f '%F %T' "$t" +%s 2>/dev/null) || return 1
  [ $(($(date +%s) - t)) -ge $((${LANES_FULL_WAITS_MIN:-30} * 60)) ] || return 1
  k=$(builds_running)
  for n in ${NAME_OF[@]+"${NAME_OF[@]}"}; do is_full "$n" && k=$((k + 1)); done
  [ "$k" -le 1 ] || return 1
  while IFS= read -r f; do
    [ -n "$f" ] && builds "$f" && ! shared_held "$f" && { echo "$f"; return 0; }
  done < <(ls -tr "$Q"/*.cmd 2>/dev/null)
  return 1
}
just_started() {   # the last job (shards apart) started a moment ago; a file, so a restarted runner knows it too
  local t; t=$(date -r "$Q/last-start" +%s 2>/dev/null) || return 1
  [ $(($(date +%s) - t)) -lt "${LANES_START_GAP_S:-90}" ]
}
next_job() {   # the oldest queued shard, else the oldest job that may run beside what runs
  local f first="" full="" build=""
  { full_high || [ "$(builds_running)" -gt 1 ]; } && full=1   # it starts beside one build, not two
  builds_high && build=1
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    is_shard "$(basename "$f" .cmd)" && { echo "$f"; return 0; }
    [ -z "$first" ] || continue
    [ -n "$full" ] && is_full "$(basename "$f" .cmd)" && continue
    [ -n "$build" ] && builds "$f" && continue
    shared_held "$f" && continue
    first=$f
  done < <(ls -tr "$Q"/*.cmd 2>/dev/null)
  [ -n "$first" ] && echo "$first"
}
disk_low() {   # name: says why when less is free than the job needs. A shard only runs what its smoke has built.
  local need=${DISK_BUILD_MIN_GB:-150} free
  is_shard "$1" && need=${DISK_SHARD_MIN_GB:-130}
  free=$(df -k "$GATE_STATE_DIR" 2>/dev/null | awk 'END { print int($4 / 1048576) }')
  [ -n "$free" ] && [ "$free" -lt "$need" ] && echo "disk $free GB free < $need"
}

free_slot() { local s; for s in $(seq 1 "$N"); do [ -z "${PID_OF[$s]:-}" ] && { echo "$s"; return 0; }; done; return 1; }

. "$HERE/one_instance.sh" || { log "missing one_instance.sh"; exit 1; }
one_instance lanes "$L"
# before the start is logged: a stop that comes while the runner still looks around is an orderly one too
trap 'log "lanes stop pid $$ (running jobs left to finish: ${NAME_OF[*]:-none})"; one_instance_end lanes; exit 0' INT TERM
log "lanes start pid $$ slots $N load_max $LOAD_MAX nofile $(ulimit -n)"
. "$(cd "$(dirname "$0")" && pwd)/gate_queue_legacy.sh" || { log "missing gate_queue_legacy.sh"; exit 1; }
legacy_queue_link
adopt
said=""
while :; do
  legacy_queue_check
  reap
  export_limits
  guard
  mark_full
  builds_max
  next=$(next_job) beside=""
  [ -z "$next" ] && gate_job_running && { next=$(gate_wanted) || next=$(beside_full); }   # only builds wait, more than may run
  [ -z "$next" ] && ls "$Q"/*.cmd >/dev/null 2>&1 && why=$(all_wait) && [ -n "$why" ] && [ "$why" != "$said" ] && { log "holding: $why"; said=$why; }
  if [ -n "$next" ] && slot=$(free_slot); then
    why=""
    timed_holds && why="a timed run or a job that needs a quiet machine holds or waits for it"
    if [ -z "$why" ] && gate_job_running; then
      if wanted=$(gate_wanted); then
        next=$wanted; log "gate job $GATE_JOB waits on lane job $(basename "$next" .cmd): starting it"
      else
        # a tip run begins with waiting for the full check that runs, and that one for its shards
        [[ $GATE_JOB == a-gate-tip-* ]] && is_shard "$(basename "$next" .cmd)" || {
          if beside=$(beside_full); then next=$beside; else why="gate job $GATE_JOB is running"; fi; }
      fi
    fi
    [ -z "$why" ] && [ -z "$GATE_JOB" ] && ! is_shard "$(basename "$next" .cmd)" && due=$(tip_due) && why="$due is due"
    [ -z "$why" ] && ! is_shard "$(basename "$next" .cmd)" && just_started && why="the last job started less than ${LANES_START_GAP_S:-90} s ago"
    [ -z "$why" ] && load_high && why="load $(load1) >= $LOAD_MAX"
    [ -z "$why" ] && why=$(disk_low "$(basename "$next" .cmd)")
    if [ -n "$why" ]; then
      [ "$why" != "$said" ] && { log "holding: $why"; said=$why; }
    else
      said=""
      name=$(basename "$next" .cmd)
      mv "$next" "$R/$name.cmd" || { sleep 5; continue; }
      echo "[$(date '+%F %T')] START $name (lane slot $slot)" > "$D/$name.log"
      rm -f "$R/$name.rc" "$R/$name.cut"
      LANE_SLOT=$slot nice -n 10 bash "$HERE/lane_job.sh" "$R/$name.cmd" >> "$D/$name.log" 2>&1 &
      PID_OF[$slot]=$!; NAME_OF[$slot]=$name
      echo "$slot $!" > "$R/$name.pid"
      is_shard "$name" || : > "$Q/last-start"
      log "run $name slot $slot pid $!"
      [ -z "$beside" ] || { echo "$GATE_JOB" > "$Q/gate-beside"; echo "$GATE_JOB" > "$R/$name.beside"
        log "$name starts beside $GATE_JOB, which has waited ${LANES_FULL_WAITS_MIN:-30} min"; }
      continue
    fi
  fi
  sleep 5
done
