#!/bin/bash
# GitHub Actions runner hook (ACTIONS_RUNNER_HOOK_JOB_STARTED) for every Aftermath CI runner (actions-runner, -2, -3, -4).
# A timed measurement on this machine holds /Users/Shared/hiwave-ci/gate.busy ("<what> since <time> pid <pid>"). This
# hook waits while it is held by a live process (locks/ci.waiting.*), and the job starts when gate_timed_end takes it
# down. It does not wait on gate.handed: that is a timed run waiting for CI to finish, so waiting on it would deadlock.
# MEASURE-VS-CI (2026-12-16): runners 2-4 had no hook, and CI jobs ran over five MotionMark runs in the 02:00 nightly.
# Failsafe: after CI_WAIT_CAP_S (45 min) the job starts anyway; the timed run's watch sees the job and sets that run
# aside as contaminated. Every wait is logged to locks/waits.log (one line when it starts, one when it ends).
D=${CI_HOOK_DIR:-/Users/Shared/hiwave-ci}
CAP=${CI_WAIT_CAP_S:-2700}; POLL=${CI_WAIT_POLL_S:-5}
K="${GITHUB_RUN_ID:-0}.${GITHUB_JOB:-job}.$$"
W="$D/locks/ci.waiting.$K"
B="$D/locks/ci.busy.${GITHUB_RUN_ID:-0}.${GITHUB_JOB:-job}"
LOG="$D/locks/waits.log"
RUNNER=$(basename "${RUNNER_ROOT:-$(pwd)}")
stamp() { echo "$(date '+%F %T') run ${GITHUB_RUN_ID:-?} job ${GITHUB_JOB:-?}"; }
note() { echo "$(date '+%F %T') $RUNNER run ${GITHUB_RUN_ID:-?} job ${GITHUB_JOB:-?}: $*" >> "$LOG" 2>/dev/null; }
held() {   # 0 when gate.busy names a live process (ps, not kill -0: the runner account may not signal the gate's)
  local p
  p=$(sed -n 's/.* pid \([0-9][0-9]*\)$/\1/p' "$D/gate.busy" 2>/dev/null)
  [ -n "$p" ] && ps -p "$p" >/dev/null 2>&1
}
# Claim first, then look: the gate side takes the machine only when no ci.busy.* is unmatched by a ci.waiting.*,
# so claiming before the check closes the gap between "gate.busy gone" and "CI marked busy".
t0=$(date +%s); waited=""
while :; do
  stamp > "$B" 2>/dev/null
  held || break
  rm -f "$B"; stamp > "$W" 2>/dev/null
  if [ -z "$waited" ]; then
    waited=1; what=$(sed 's/ pid [0-9]*$//' "$D/gate.busy" 2>/dev/null | head -1)
    note "waits for a timed run: $what"; echo "waiting for a timed run on this machine to end ($what)"
  fi
  if [ $(( $(date +%s) - t0 )) -ge "$CAP" ]; then
    stamp > "$B" 2>/dev/null
    note "FORCED after $(( $(date +%s) - t0 )) s: the timed run is still going; starting anyway (it will be set aside as contaminated)"
    echo "a timed run still holds the machine after $CAP s; starting anyway"
    break
  fi
  sleep "$POLL"
done
rm -f "$W"
[ -n "$waited" ] && note "started after waiting $(( $(date +%s) - t0 )) s"
exit 0
