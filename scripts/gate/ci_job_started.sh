#!/bin/bash
# GitHub Actions runner hook (ACTIONS_RUNNER_HOOK_JOB_STARTED) for every Aftermath CI runner (actions-runner, -2, -3, -4).
# A timed measurement on this machine holds /Users/Shared/hiwave-ci/gate.busy ("<what> since <time> pid <pid>"). This
# hook waits while it is held by a live process (locks/ci.waiting.*), and the job starts when gate_timed_end takes it
# down. It does not wait on gate.handed: that is a timed run waiting for CI to finish, so waiting on it would deadlock.
# MEASURE-VS-CI (2026-12-16): runners 2-4 had no hook, and CI jobs ran over five MotionMark runs in the 02:00 nightly.
# CI-HOOK-STARVE (2026-12-17): a timed run on gate.handed was starved by CI jobs arriving one after another. Once
# gate.handed has stood CI_STARVE_MIN (20) minutes, naming a live process, new CI jobs wait too. Such a job marks
# itself locks/ci.yield.* (not ci.waiting.*, not ci.busy.*): the gate's quiet check counts ci.waiting.* and ci.busy.*
# as CI, so either would hold the timed run back on the job that is making way for it. It keeps ci.yield.* while the
# timed run then holds gate.busy, and starts when neither marker holds it. No deadlock: the timed run is already
# waiting only for quiet, and a yielding job holds nothing the gate looks at.
# ONE-CI-JOB (owner 2026-12-24): while a full check runs (gate.full, kept by aftermath_lanes.sh), one CI job runs at a time. The
# others wait as locks/ci.yield.*, CI_TURN_S (10 min) at most, then they go ahead; a job that runs is never stopped.
# Failsafe: after CI_WAIT_CAP_S (45 min) the job starts anyway; the timed run's watch sees the job and sets that run
# aside as contaminated. Every wait is logged to locks/waits.log (one line when it starts, one when it ends).
# In the repo as scripts/gate/ci_job_started.sh; deployed on aftermath as /Users/Shared/hiwave-ci/job-started.sh.
D=${CI_HOOK_DIR:-/Users/Shared/hiwave-ci}
CAP=${CI_WAIT_CAP_S:-2700}; POLL=${CI_WAIT_POLL_S:-5}; STARVE=${CI_STARVE_MIN:-20}; TURN=${CI_TURN_S:-600}
K="${GITHUB_RUN_ID:-0}.${GITHUB_JOB:-job}.$$"
W="$D/locks/ci.waiting.$K"
Y="$D/locks/ci.yield.$K"
B="$D/locks/ci.busy.${GITHUB_RUN_ID:-0}.${GITHUB_JOB:-job}"
LOG="$D/locks/waits.log"
RUNNER=$(basename "${RUNNER_ROOT:-$(pwd)}")
stamp() { echo "$(date '+%F %T') run ${GITHUB_RUN_ID:-?} job ${GITHUB_JOB:-?}"; }
note() { echo "$(date '+%F %T') $RUNNER run ${GITHUB_RUN_ID:-?} job ${GITHUB_JOB:-?}: $*" >> "$LOG" 2>/dev/null; }
live() {   # 0 when marker $1 names a live process (ps, not kill -0: the runner account may not signal the gate's)
  local p
  p=$(sed -n 's/.* pid \([0-9][0-9]*\)$/\1/p' "$1" 2>/dev/null)
  [ -n "$p" ] && ps -p "$p" >/dev/null 2>&1
}
held() { live "$D/gate.busy" || live "$D/gate.smoke"; }   # gate.smoke: an exclusive real window (smoke.py, SMOKE_WINDOW_EXCLUSIVE=1)
shell_pid() {   # 0 when pid $1 runs a shell: a timed run's holder is the bash job that called gate_timed_begin, so a
  local c          # pid reused after a reboot or a long time by something else does not make CI wait (R2 should-fix 3)
  c=$(ps -o comm= -p "$1" 2>/dev/null) || return 1
  c=${c##*/}; c=${c#-}
  case "$c" in bash|sh|zsh|dash) return 0 ;; esac
  return 1
}
age_s() {     # seconds since file $1 was last written (date -r <file> works in BSD and GNU date)
  local m; m=$(date -r "$1" +%s 2>/dev/null) || return 1
  echo $(( $(date +%s) - m ))
}
etime_s() {   # seconds process $1 has run, from ps etime ([[dd-]hh:]mm:ss)
  local e d=0 h=0 m s a b c
  e=$(ps -o etime= -p "$1" 2>/dev/null | tr -d ' ') && [ -n "$e" ] || return 1
  case "$e" in *-*) d=${e%%-*}; e=${e#*-} ;; esac
  IFS=: read -r a b c <<< "$e"
  if [ -n "$c" ]; then h=$a; m=$b; s=$c; else m=$a; s=$b; fi
  echo $(( 10#$d * 86400 + 10#$h * 3600 + 10#$m * 60 + 10#$s ))
}
starved() {   # 0 when a timed run has waited on gate.handed for STARVE minutes or more (its mtime is when it began),
  local p age et   # and the process it names is that run: a shell (should-fix 3) that started before the marker was
  age=$(age_s "$D/gate.handed") || return 1   # written, not a pid reused since (R2 6396948391)
  [ "$age" -ge $(( STARVE * 60 )) ] || return 1
  p=$(sed -n 's/.* pid \([0-9][0-9]*\)$/\1/p' "$D/gate.handed" 2>/dev/null)
  [ -n "$p" ] && shell_pid "$p" || return 1
  et=$(etime_s "$p") || return 1
  [ $(( et + 1 )) -ge "$age" ]   # 1 s for the two clocks' rounding
}
# starved first: a run in its settle (gate.busy up) that has also waited 20+ min must see ci.yield.*, not ci.waiting.*,
# or it backs off for one more settle (R1 6412787729 nit).
blocked() { if starved; then why=yield; elif held; then why=busy; elif crowded; then why=turn; else return 1; fi; }
turn0=""; turn_over=""
crowded() {   # a full check runs and so does another CI job
  local b k
  [ -z "$turn_over" ] && live "$D/gate.full" || return 1
  for b in $(find "$D/locks" -name 'ci.busy.*' -mmin -180 2>/dev/null); do   # an older one is of a job that never said it ended
    k=${b##*/ci.busy.}
    [ "$b" = "$B" ] || compgen -G "$D/locks/ci.waiting.$k.*" >/dev/null || compgen -G "$D/locks/ci.yield.$k.*" >/dev/null || { beside=${k#*.}; return 0; }
  done
  return 1
}
# Claim, then look again: the gate side takes the machine only when no ci.busy.* is unmatched by a ci.waiting.* (or a
# ci.yield.*), so claiming before the last check closes the gap between "gate.busy gone" and "CI marked busy". The
# claim is made only when the way looks clear, so a waiting job does not flash ci.busy.* on every poll. Its own
# ci.waiting.* and ci.yield.* come down before the last check: beside one of them its ci.busy.* counts for nobody.
t0=$(date +%s); waited=""; yielded=""
while :; do
  if ! blocked; then
    stamp > "$B" 2>/dev/null
    rm -f "$W" "$Y"
    blocked || break
    rm -f "$B"
  fi
  if [ "$why" = turn ]; then
    [ -n "$turn0" ] || { turn0=$(date +%s); note "waits for CI job $beside: a full check runs ($(sed 's/ pid [0-9]*$//' "$D/gate.full" 2>/dev/null))"; echo "waiting for another CI job on this machine to end, $((TURN / 60)) min at most"; }
    if [ $(( $(date +%s) - turn0 )) -ge "$TURN" ]; then
      turn_over=1; note "goes ahead beside CI job $beside after $(( $(date +%s) - turn0 )) s"
      continue
    fi
    waited=1; yielded=1   # not counted as CI: a timed run may begin meanwhile
  fi
  # A job that has yielded once stays a yielder (ci.yield.*): ci.waiting.* in the settle sends the timed run back.
  # Switching to yielding takes its ci.waiting.* down, or the gate's quiet check would count it (R2 6396645373).
  if [ "$why" = yield ] && [ -z "$yielded" ]; then yielded=1; rm -f "$W"; fi
  if [ -n "$yielded" ]; then stamp > "$Y" 2>/dev/null; else stamp > "$W" 2>/dev/null; fi
  if [ -n "$waited" ] && [ "$why" = yield ] && [ -z "${said_yield:-}" ]; then
    said_yield=1; note "now yields to a timed run waiting $STARVE+ min for quiet (was waiting on gate.busy)"
  fi
  if [ -z "$waited" ]; then
    waited=1; [ "$why" = yield ] && said_yield=1
    if [ "$why" = yield ]; then
      what=$(sed 's/ pid [0-9]*$//' "$D/gate.handed" 2>/dev/null | head -1)
      note "yields to a timed run waiting $STARVE+ min for quiet: $what"; echo "making way for a timed run that has waited $STARVE+ min ($what)"
    else
      what=$(cat "$D/gate.busy" "$D/gate.smoke" 2>/dev/null | sed 's/ pid [0-9]*$//' | head -1)
      note "waits for a timed run: $what"; echo "waiting for a timed run on this machine to end ($what)"
    fi
  fi
  if [ $(( $(date +%s) - t0 )) -ge "$CAP" ]; then
    stamp > "$B" 2>/dev/null
    note "FORCED after $(( $(date +%s) - t0 )) s: the timed run is still going; starting anyway (it will be set aside as contaminated)"
    echo "a timed run still holds the machine after $CAP s; starting anyway"
    break
  fi
  sleep "$POLL"
  [ "$why" != turn ] || sleep "0.$((RANDOM % 10))"   # two that wait do not look in the same moment for ever
done
rm -f "$W" "$Y"
[ -n "$waited" ] && note "started after waiting $(( $(date +%s) - t0 )) s"
exit 0
