# gate_busy.sh (Aftermath): the gate side of the machine-sharing markers in /Users/Shared/hiwave-ci.
# RULE (owner, 2026-12-02 19:5x): gate.busy means ONLY "a timed measurement is running" (Speedometer, MotionMark,
# JetStream, any A/B or bisect timing). Functional work (merges, builds, crate suites, scripts, campaign, board,
# pixel compares, WPT, test262, real-window smoke) holds no marker: CI jobs, the Mac seat's builds and the owner's builds
# run alongside it.
# gate.smoke (2026-12-21) is an exclusive real window (scripts/gate/smoke.py with SMOKE_WINDOW_EXCLUSIVE=1), not a timed run: new lane jobs and
# CI jobs wait while it is up, and it waits for gate.busy / gate.handed before it goes up.
# Around each timed run, source this file and call
#     gate_timed_begin "<what>"      waits for the machine to be quiet, then puts gate.busy up
#     gate_timed_watch_start <flag>  ...the run...  gate_timed_watch_stop || <set the run aside and run it again>
#     gate_timed_end                 takes gate.busy down
# gate_timed_begin can end the job as "not run" (exit 75 or 76): see the rules above it.
# Quiet = for 30 s in a row: no CI job (ci.busy.* or ci.waiting.*, or a process in the runner's work dir), no build or
# app outside the calling job (cargo, rustc, ninja, cmake, vcpkg, ld, clang/clang++ (C++ builds such as Ladybird's, coordinator
# 2026-12-03), target/ binaries, hiwave-app, another stress run), no other timed run
# (another live holder of gate.busy). While it waits, the caller holds gate.handed ("a timed run is waiting"; the Mac
# seat ignores it, and CI ignores it until it is 20 min old: then new CI jobs make way, as locks/ci.yield.*, which the
# quiet check does not count; scripts/gate/ci_job_started.sh, CI-HOOK-STARVE). After gate.busy goes up it settles 6 s; a CI job that got in at that instant sends it
# back to waiting. A CI job that arrives during a run waits (the runner's start hook polls gate.busy) and gets the
# machine when gate_timed_end takes the marker down; the next gate_timed_begin waits for that CI run's jobs to finish.
# The watch flags a run that a CI job or a build / app outside the caller ran beside anyway.
# The markers are removed when the calling shell exits (EXIT / TERM / INT / HUP), and only if they name it.
# The older whole-job calls (gate_busy, gate_busy_handoff, gate_busy_watch_*) stay for jobs started before the rule.
# In the repo since CI-OVERLAP-DETECT (#2002, R1): deployed on Aftermath as ~/gate_busy.sh, a copy of this file.
# The host's own values (which runner folders, which account runs the CI jobs) are not in the repo: they come from
# a host-local file, $GATE_BUSY_ENV (default ~/.config/hiwave/gate_busy.env), sourced here, with lines like
#     HIWAVE_CI_DIAG=${HIWAVE_CI_DIAG:-<runner home>/actions-runner*/_diag}
#     GATE_BUSY_CI_USER=${GATE_BUSY_CI_USER:-<the runners' account>}
# Without it the records check cannot be made, so every timed run is set aside as "CI NOT CHECKED" (fail closed).
GATE_BUSY_ENV=${GATE_BUSY_ENV:-$HOME/.config/hiwave/gate_busy.env}
[ -r "$GATE_BUSY_ENV" ] && . "$GATE_BUSY_ENV"
GATE_BUSY_DIR=${GATE_BUSY_DIR:-/Users/Shared/hiwave-ci}
# CI-OVERLAP-DETECT (2026-12-17): the CI runners' own job records (one _diag/Worker_<start>-utc.log per job, last
# written at its end) are read over a timed run's exact window when its watch stops, so a CI job of a few seconds
# between two 5 s samples is still seen (missed twice on 12-17). The checker is the repo's tools/stress/ci_windows.py,
# deployed as $GATE_CI_WINDOWS; run.py reads the same records (HIWAVE_CI_DIAG) into each record's `ci_overlap`.
# Fail closed, so a bad setting starves the measurements: a runner removed or re-registered while HIWAVE_CI_DIAG
# still names it, a glob that stops matching, one stray bad Worker_ record, or records this account cannot search
# make EVERY timed run "CI NOT CHECKED" and set aside until the setting is fixed. Each such run is logged in
# $GATE_CI_UNCHECKED_LOG, and gate_ci_unchecked_summary prints the count for the gate's summary, so it is seen the
# same day.
[ -n "${HIWAVE_CI_DIAG:-}" ] && export HIWAVE_CI_DIAG
GATE_CI_WINDOWS=${GATE_CI_WINDOWS:-$HOME/ci_windows.py}
GATE_CI_UNCHECKED_LOG=${GATE_CI_UNCHECKED_LOG:-${GATE_STATE_DIR:-$HOME/repos/gate-state}/ci-not-checked.log}
_gb_say() { echo "[$(date +%T)] gate.busy: $*"; }
_gb_fresh() { find "$GATE_BUSY_DIR/locks" -name "$1" -mmin -60 2>/dev/null | head -1; }
_gb_names() { find "$GATE_BUSY_DIR/locks" -name 'ci.*' -mmin -60 2>/dev/null | head -3 | sed 's|.*/||' | tr '\n' ' '; }
_gb_stale() {   # say once per stale file that it is being ignored
  local f
  for f in $(find "$GATE_BUSY_DIR/locks" -name 'ci.*' -mmin +60 2>/dev/null); do
    case " ${_gb_stale_said:-} " in *" $f "*) ;; *) _gb_say "ignoring a stale CI marker (older than 60 min): $(basename "$f")"; _gb_stale_said="${_gb_stale_said:-} $f";; esac
  done
}
gate_busy_ci_waiting() {   # a fresh ci.waiting.<K> with no ci.yield.<K> beside it (a yielding job is never CI to a timed
  local w                  # run: CI-HOOK-STARVE; a killed hook can leave both)
  for w in $(find "$GATE_BUSY_DIR/locks" -name 'ci.waiting.*' -mmin -60 2>/dev/null); do
    [ -e "$GATE_BUSY_DIR/locks/ci.yield.${w##*/ci.waiting.}" ] || return 0
  done
  return 1
}
_gb_held() {   # a fresh ci.busy.<run>.<job> with no ci.waiting.<run>.<job>.* or ci.yield.<run>.<job>.* beside it
  local b k
  for b in $(find "$GATE_BUSY_DIR/locks" -name 'ci.busy.*' -mmin -60 2>/dev/null); do
    k=${b##*/ci.busy.}
    ls "$GATE_BUSY_DIR/locks/ci.waiting.$k."* "$GATE_BUSY_DIR/locks/ci.yield.$k."* >/dev/null 2>&1 || return 0
  done
  return 1
}
gate_busy_ci_procs() {   # a CI job's work under the runner account: a step script or test binary in the runner's work dir, cargo, rustc
  [ -n "${GATE_BUSY_CI_USER:-}" ] || return 1   # no account set (no host file): the records check still fails closed
  pgrep -u "$GATE_BUSY_CI_USER" -f 'actions-runner/_work/|(^|/)(cargo|rustc)( |$)' >/dev/null 2>&1
}
gate_busy_ci_running() {
  gate_busy_ci_procs && return 0
  _gb_held || return 1
  sleep 1.5; _gb_held
}
_gb_any() { _gb_held || gate_busy_ci_waiting || gate_busy_ci_procs; }   # a ci.busy beside its ci.waiting still counts, via the waiting
_gb_mark() {     # $1 = busy | handed. gate.handed that already names this run is left as it is: its mtime is how long
  local f=$GATE_BUSY_DIR/gate.$1   # the run has waited, which the CI start hook reads for starvation priority
  [ "$1" = handed ] && grep -q " pid ${GATE_BUSY_HELD:-x}\$" "$f" 2>/dev/null && return 0
  echo "$GATE_BUSY_WHAT since $(date '+%F %T') pid $GATE_BUSY_HELD" > "$f.tmp.$$" && mv -f "$f.tmp.$$" "$f"
}
_gb_unmark() { grep -q " pid ${GATE_BUSY_HELD:-x}\$" "$GATE_BUSY_DIR/gate.$1" 2>/dev/null && rm -f "$GATE_BUSY_DIR/gate.$1"; return 0; }
_gb_take() {     # stand back (gate.handed) until CI has been quiet for 30 s in a row, then take (gate.busy)
  local q need=${GATE_BUSY_QUIET:-30} said=""
  while :; do
    _gb_mark handed; _gb_unmark busy
    q=0
    while [ "$q" -lt "$need" ]; do
      if _gb_any; then
        q=0; [ -z "$said" ] && { _gb_say "standing back for CI: $(_gb_names)"; said=1; }
      else q=$((q+1)); fi
      sleep 1
    done
    _gb_mark busy   # gate.handed stays up through the settle, so a back-off keeps its age (CI-HOOK-STARVE)
    sleep "${GATE_BUSY_SETTLE:-6}"
    gate_busy_ci_running || { _gb_unmark handed; break; }
    _gb_say "a CI job started as the marker went up: standing back again"; said=1
  done
  _gb_stale
}
gate_busy_end() {
  local m
  for m in busy handed; do grep -q " pid $$\$" "$GATE_BUSY_DIR/gate.$m" 2>/dev/null && rm -f "$GATE_BUSY_DIR/gate.$m"; done
  return 0
}
_gb_other() {    # the pid of another live gate job named in gate.busy or gate.handed
  local m p
  for m in busy handed; do
    p=$(sed -n 's/.* pid \([0-9][0-9]*\)$/\1/p' "$GATE_BUSY_DIR/gate.$m" 2>/dev/null)
    if [ -n "$p" ] && [ "$p" != "$$" ] && kill -0 "$p" 2>/dev/null; then echo "$p"; return 0; fi
  done
  return 1
}
gate_busy() {
  [ -d "$GATE_BUSY_DIR" ] || return 0
  local p said=""
  if [ -n "${GATE_BUSY_HELD:-}" ] && grep -q " pid $GATE_BUSY_HELD\$" "$GATE_BUSY_DIR/gate.busy" "$GATE_BUSY_DIR/gate.handed" 2>/dev/null; then return 0; fi
  while p=$(_gb_other); do   # another gate job has the machine, or stands back for CI: one gate job at a time
    [ -z "$said" ] && { _gb_say "another gate job holds the machine (pid $p): waiting for it"; said=1; }
    sleep "${GATE_BUSY_POLL:-10}"
  done
  export GATE_BUSY_HELD=$$ GATE_BUSY_WHAT="$1"
  trap gate_busy_end EXIT
  trap 'gate_busy_end; trap - EXIT; exit 143' TERM INT HUP
  _gb_take
  return 0
}
gate_busy_handoff() {
  [ -d "$GATE_BUSY_DIR" ] || return 0
  [ "${GATE_BUSY_HELD:-}" = "$$" ] || return 0        # only the shell that holds the marker hands over
  if ! gate_busy_ci_waiting && ! gate_busy_ci_running; then _gb_stale; return 0; fi
  local t0; t0=$(date +%s)
  _gb_say "handing the machine to CI: $(_gb_names)"
  _gb_take
  _gb_say "machine taken back after $(( $(date +%s) - t0 )) s"
  return 0
}
_gb_unchecked() {   # log one timed run whose CI records could not be read: "<epoch> <what> | <reason>"
  mkdir -p "$(dirname "$GATE_CI_UNCHECKED_LOG")" 2>/dev/null
  echo "$(date +%s) ${GATE_BUSY_WHAT:-?} | $1" >> "$GATE_CI_UNCHECKED_LOG" 2>/dev/null
  return 0
}
_gb_hm() { date -r "$1" +%H:%M 2>/dev/null || date -d "@$1" +%H:%M; }
gate_ci_unchecked_summary() {   # $1 = since (epoch): one line for a job's summary, how many timed runs were not checked
  local since=${1:-0} n last
  n=$(awk -v s="$since" '$1 >= s' "$GATE_CI_UNCHECKED_LOG" 2>/dev/null | wc -l | tr -d ' ')
  if [ "${n:-0}" -gt 0 ]; then
    last=$(awk -v s="$since" '$1 >= s' "$GATE_CI_UNCHECKED_LOG" | tail -1 | cut -d' ' -f2- | cut -c1-200)
    echo "CI NOT CHECKED: $n timed run$([ "$n" = 1 ] || echo s) since $(_gb_hm "$since") set aside because the CI runners' records could not be read (last: $last). Fix HIWAVE_CI_DIAG or the records: until then every timed run is set aside."
  else
    echo "CI: every timed run since $(_gb_hm "$since") had the CI runners' records read"
  fi
}
_gb_ci_records() {   # at watch stop: CI jobs the runners recorded in [watch start, now] go into the flag file
  [ -n "${GATE_BUSY_T0:-}" ] && [ -n "${GATE_BUSY_FLAG:-}" ] || return 0
  local out rc
  # Fail closed (R2 on #2002): when the records cannot be read, nothing says no CI job ran beside the run, so it is
  # set aside like one that had CI beside it ("CI NOT CHECKED" in the flag file), never judged by the 5 s samples alone.
  if [ ! -r "$GATE_CI_WINDOWS" ]; then
    _gb_say "CI NOT CHECKED: no $GATE_CI_WINDOWS: run set aside"
    echo "[$(date +%T)] CI NOT CHECKED: no $GATE_CI_WINDOWS" >> "$GATE_BUSY_FLAG"
    _gb_unchecked "no $GATE_CI_WINDOWS"; GATE_BUSY_T0=""; return 0
  fi
  out=$(python3 "$GATE_CI_WINDOWS" --from "$GATE_BUSY_T0" --to "$(date +%s)" 2>&1); rc=$?
  case $rc in
    0) # NIGHTLY-CONTAM-MIN: the records were all read and no CI job ran beside the run for the checker's
       # MIN_OVERLAP_S (30 s) or more, so what the 5 s sampler saw of CI work (its "CI:" lines, or the empty flag of
       # gate_busy_watch_start) was a shorter job: it does not set the run aside. Builds or apps it saw still do.
       [ -n "$out" ] && _gb_say "$(echo "$out" | head -3 | tr '\n' ' ')"
       if [ -f "$GATE_BUSY_FLAG" ]; then
         grep -v '^\[[0-9:]*\] CI: ' "$GATE_BUSY_FLAG" > "$GATE_BUSY_FLAG.keep" || true
         if [ -s "$GATE_BUSY_FLAG.keep" ]; then mv "$GATE_BUSY_FLAG.keep" "$GATE_BUSY_FLAG"
         else rm -f "$GATE_BUSY_FLAG.keep" "$GATE_BUSY_FLAG"; fi
       fi ;;
    1) echo "$out" | sed "s/^/[$(date +%T)] /" >> "$GATE_BUSY_FLAG" ;;
    *) _gb_say "CI NOT CHECKED (exit $rc: $out): run set aside"
       echo "$out" | sed "s/^/[$(date +%T)] CI NOT CHECKED (exit $rc): /" >> "$GATE_BUSY_FLAG"
       _gb_unchecked "exit $rc: $(echo "$out" | head -1 | cut -c1-200)" ;;
  esac
  GATE_BUSY_T0=""
  return 0
}
gate_busy_watch_start() {   # sample for running CI work every 5 s while a measurement runs; $1 = flag file
  GATE_BUSY_FLAG=$1; rm -f "$GATE_BUSY_FLAG"; GATE_BUSY_WATCH=""; GATE_BUSY_T0=$(date +%s)
  [ -d "$GATE_BUSY_DIR" ] || return 0
  ( while :; do gate_busy_ci_running && : > "$GATE_BUSY_FLAG"; sleep 5; done ) & GATE_BUSY_WATCH=$!
}
gate_busy_watch_stop() {    # 0 = no CI job ran beside the measurement
  [ -n "${GATE_BUSY_WATCH:-}" ] && { kill "$GATE_BUSY_WATCH" 2>/dev/null; wait "$GATE_BUSY_WATCH" 2>/dev/null; }
  GATE_BUSY_WATCH=""
  _gb_ci_records
  [ ! -f "${GATE_BUSY_FLAG:-/nonexistent}" ]
}

# ---- timed runs (the rule since 2026-12-02 19:5x)
_gb_tree_has() {   # 0 if pid $2 is $1 or descends from it
  local p=$2
  while [ -n "$p" ] && [ "$p" -gt 1 ] 2>/dev/null; do [ "$p" = "$1" ] && return 0; p=$(ps -o ppid= -p "$p" 2>/dev/null | tr -d ' '); done
  return 1
}
_gb_foreign_snap() {   # $1 = root pid, $2 = ERE; prints "<pid> <command>" of one matching process outside root's tree, from ONE
  # ps snapshot (parent chains resolved inside the snapshot, so a process that ends mid-check cannot be miscounted); 1 if none
  ps -axo pid=,ppid=,command= | awk -v root="$1" -v pat="$2" '
    { pid = $1; pp[pid] = $2; cmd = $0; sub(/^ *[0-9]+ +[0-9]+ +/, "", cmd); c[pid] = cmd }
    END { for (p in c) if (c[p] ~ pat) { q = p; n = 0; mine = 0
            while (q > 1 && n < 500) { if (q == root) { mine = 1; break }; q = pp[q]; n++ }
            if (!mine) { print p " " substr(c[p], 1, 110); found = 1; exit } }
          exit (found ? 0 : 1) }'
}
gate_timed_foreign() {   # prints one build / app / measurement process that is not the caller's (GATE_TIMED_ROOT); 1 if none
  _gb_foreign_snap "${GATE_TIMED_ROOT:-$$}" "${GATE_TIMED_PATTERN:-(^|/)(cargo|rustc|ninja|cmake|vcpkg|ld|ld64|clang|clang[+][+])( |$)|/target/(debug|release)/|hiwave-app|tools/stress/run.py|Chrome for Testing|realsite_board\.py|real_window/driver\.py}"
}
_gb_other_busy() {   # the pid of another live holder of gate.busy
  local p; p=$(sed -n 's/.* pid \([0-9][0-9]*\)$/\1/p' "$GATE_BUSY_DIR/gate.busy" 2>/dev/null)
  [ -n "$p" ] && [ "$p" != "$$" ] && kill -0 "$p" 2>/dev/null && echo "$p"
}
_gt_lane_job() {   # a lane job that still runs. It may be between two builds or run scripts, which no process name shows
  local f s p
  for f in "$(_gt_queue)"/lanes/running/*.pid; do
    [ -r "$f" ] && read -r s p < "$f" && [ -n "$p" ] && kill -0 "$p" 2>/dev/null && { basename "$f" .pid; return 0; }
  done
  return 1
}
_gt_queue() { echo "${GATE_QUEUE_DIR:-${GATE_STATE_DIR:-$HOME/repos/gate-state}/queue}"; }
_gt_why() {   # why the machine is not quiet for a timed run; empty = quiet
  local f
  if _gb_any; then echo "CI: $(_gb_names)"; return; fi
  f=$(_gb_other_busy) && { echo "another timed run holds gate.busy (pid $f)"; return; }
  f=$(_gt_lane_job) && { echo "lane job $f"; return; }
  f=$(gate_timed_foreign) && { echo "a build / app: $f"; return; }
}
# How long a timed run may hold or wait for the machine (coordinator, 2026-12-24; docs/GATES.md "Timed runs"):
#   - with the lanes open it only waits: gate.handed goes up when no CI job runs and every running lane job should end within
#     GATE_TIMED_LANES_S (lane_time.py). It makes way (76) for a job in the serial queue that is not a timed one, and gives up after 30 min (75);
#   - its first run does not begin in the 20 min before a fixed run of the tip gate (GATE_TIMED_FIXED), nor before that one is queued;
#   - gate.handed up and the machine not quiet GATE_TIMED_GIVE_UP_S later (and the time the quiet takes): marker down, "not run" (75);
#   - a job's runs end GATE_TIMED_HOLD_MAX_S after its first one began. GATE_TIMED_KEEP=1 keeps the lanes closed between them;
#   - right after a tip gate (timed_queue.sh, GATE_TIMED_AFTER_TIP=<epoch s it ends>) the lanes are closed already; it measures when their
#     jobs should end in time, else it is "not run" at once;
#   - the nightly (GATE_TIMED_FIRST_BY / GATE_TIMED_LAST_BY, epoch s) closes them at once and waits until those times.
# "Not run" ends the calling shell with 75 or 76, so no caller measures by mistake. A caller with results to keep defines
# gate_timed_not_run() (called with the reason); gate_timed_begin then returns the code instead.
_GT_HERE=$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" 2>/dev/null && pwd)
_gt_stop() {   # code reason
  _gb_unmark busy; _gb_unmark handed
  _gb_say "timed run not run: $2"
  if type gate_timed_not_run >/dev/null 2>&1; then gate_timed_not_run "$2"; return "$1"; fi
  exit "$1"
}
_gt_fixed_run() {   # the fixed run of the tip gate (tip.py SLOTS) that is due within 20 min, or was within the last 10: it may not be queued yet
  local s d now from=0; now=$(date +%H:%M)
  [ -z "${GATE_TIMED_AFTER_TIP:-}" ] || from=11   # right after a tip gate, the one within the last 10 min has just been
  for s in ${GATE_TIMED_FIXED-05:00 09:00 13:00 17:00 21:00}; do
    d=$(( ((10#${s%:*} - 10#${now%:*}) * 60 + 10#${s#*:} - 10#${now#*:} + 1450) % 1440 ))
    [ "$d" -le 30 ] && [ "$d" -ge "$from" ] && { echo "$s"; return 0; }
  done
  return 1
}
_gt_lanes_wait() {   # why a timed run should not close the lanes now; empty = every lane job should end in time
  local l; l=$(_gt_fixed_run) && { echo "the tip gate's $l run comes first"; return; }
  l=$(python3 "${GATE_LANE_TIME:-$_GT_HERE/lane_time.py}" 2>/dev/null) || l="unknown: no lane times"
  case $l in
    ''|*[!0-9]*) echo "lanes: ${l:-unknown}" ;;
    *) [ "$l" -le "${GATE_TIMED_LANES_S:-300}" ] || echo "lanes: about $l s left" ;;
  esac
}
_gt_queued() {   # a job that is not a timed one waits in the serial queue: two timed jobs would send each other to the end for ever
  local q own f; q=$(_gt_queue)
  own=$(sed -n 's/^\[[^]]*\] run \(.*\)$/\1/p' "$q/runner.log" 2>/dev/null | tail -1)   # this one: its .cmd is still there
  for f in "$q"/*.cmd; do
    [ -e "$f" ] && [ "$(basename "$f" .cmd)" != "$own" ] && ! grep -q 'timed_queue\.sh again' "$f" && return 0
  done
  return 1
}
_gt_open_wait() {   # wait with the lanes open, no marker up, until it is worth closing them
  local t0 why said="" age f; t0=$(date +%s)
  while :; do
    why=""
    if _gb_any; then why="CI: $(_gb_names)"; elif f=$(_gb_other); then why="another timed run (pid $f)"; else why=$(_gt_lanes_wait); fi
    [ -z "$why" ] && return 0
    [ "$why" != "$said" ] && { _gb_say "timed run waits, lanes open: $why"; said=$why; }
    age=$(( $(date +%s) - t0 ))
    if [ "$age" -ge "${GATE_TIMED_ASIDE_S:-60}" ] && _gt_queued; then _gt_stop 76 "makes way for the next job in the queue ($why)"; return; fi
    if [ "$age" -ge "${GATE_TIMED_OPEN_MAX_S:-1800}" ]; then _gt_stop 75 "the lanes did not empty in $age s ($why)"; return; fi
    sleep "${GATE_BUSY_POLL:-10}"
  done
}
gate_timed_claim() {   # close the lanes now (gate.handed) for a run that comes after this job's build; the nightly
  [ -d "$GATE_BUSY_DIR" ] || return 0
  _gb_other >/dev/null && return 0
  export GATE_BUSY_HELD=$$ GATE_BUSY_WHAT="$1"
  trap gate_busy_end EXIT
  trap 'gate_busy_end; trap - EXIT; exit 143' TERM INT HUP
  _gb_mark handed
}
gate_timed_begin() {
  [ -d "$GATE_BUSY_DIR" ] || return 0
  local need=${GATE_BUSY_QUIET:-30} q why="" said="" t0 by f
  export GATE_BUSY_HELD=$$ GATE_BUSY_WHAT="$1"; t0=$(date +%s)
  trap gate_busy_end EXIT
  trap 'gate_busy_end; trap - EXIT; exit 143' TERM INT HUP
  if [ -n "${GATE_TIMED_FIRST_BY:-}" ]; then
    by=$GATE_TIMED_FIRST_BY; [ -n "${_GT_FIRST:-}" ] && by=${GATE_TIMED_LAST_BY:-$GATE_TIMED_FIRST_BY}
  else
    if [ -n "${_GT_FIRST:-}" ]; then :
    elif [ -z "${GATE_TIMED_AFTER_TIP:-}" ]; then _gt_open_wait || return; t0=$(date +%s)
    else   # a tip gate that had nothing to do ends in seconds, with every lane job still at work
      why=$(_gt_lanes_wait); [ -z "$why" ] || { _gt_stop 75 "$why"; return; }
    fi
    by=$(( t0 + ${GATE_TIMED_GIVE_UP_S:-300} + need + ${GATE_BUSY_SETTLE:-6} ))
    [ -n "${GATE_TIMED_AFTER_TIP:-}" ] && [ "$by" -gt "$GATE_TIMED_AFTER_TIP" ] && by=$GATE_TIMED_AFTER_TIP
    [ -n "${_GT_FIRST:-}" ] && [ "$by" -gt $(( _GT_FIRST + ${GATE_TIMED_HOLD_MAX_S:-1200} )) ] && by=$(( _GT_FIRST + ${GATE_TIMED_HOLD_MAX_S:-1200} ))
  fi
  while :; do
    [ "$(date +%s)" -lt "$by" ] || { _gt_stop 75 "not quiet by $(_gb_hm "$by")${why:+ ($why)}"; return; }
    _gb_mark handed
    q=0
    while [ "$q" -lt "$need" ]; do
      why=$(_gt_why)
      if [ -n "$why" ]; then q=0; [ "$why" != "$said" ] && { _gb_say "timed run waits: $why"; said=$why; }; else q=$((q+1)); fi
      [ "$(date +%s)" -lt "$by" ] || { _gt_stop 75 "not quiet by $(_gb_hm "$by")${said:+ ($said)}"; return; }
      sleep 1
    done
    _gb_mark busy   # gate.handed stays up through the settle, so a back-off keeps its age (CI-HOOK-STARVE)
    sleep "${GATE_BUSY_SETTLE:-6}"
    if gate_busy_ci_running || gate_busy_ci_waiting; then _gb_say "a CI job came in as the marker went up: waiting again"; _gb_unmark busy; continue; fi
    _gb_unmark handed
    break
  done
  [ $(( $(date +%s) - t0 )) -gt $(( need + ${GATE_BUSY_SETTLE:-6} + 5 )) ] && _gb_say "timed run starts after waiting $(( $(date +%s) - t0 )) s"
  _GT_FIRST=${_GT_FIRST:-$(date +%s)}
  _gb_stale
  return 0
}
gate_timed_end() {   # GATE_TIMED_KEEP=1: the job has more runs, the lanes stay closed until gate_timed_over or its end
  [ -n "${GATE_TIMED_KEEP:-}" ] && [ -n "${GATE_BUSY_HELD:-}" ] && [ -d "$GATE_BUSY_DIR" ] && _gb_mark handed
  _gb_unmark busy
  [ -n "${GATE_TIMED_KEEP:-}" ] || _gb_unmark handed
  return 0
}
gate_timed_over() { _gb_unmark busy; _gb_unmark handed; return 0; }   # after the last run of a GATE_TIMED_KEEP job
gate_timed_watch_start() {   # every 5 s while a timed run goes: CI work, or a build / app outside the caller; $1 = flag file (lines say what)
  GATE_BUSY_FLAG=$1; rm -f "$GATE_BUSY_FLAG"; GATE_BUSY_WATCH=""; GATE_BUSY_T0=$(date +%s)
  local root=${GATE_TIMED_ROOT:-$$}
  ( export GATE_TIMED_ROOT=$root
    while :; do
      gate_busy_ci_running && echo "[$(date +%T)] CI: $(_gb_names)" >> "$GATE_BUSY_FLAG"
      f=$(gate_timed_foreign) && echo "[$(date +%T)] $f" >> "$GATE_BUSY_FLAG"
      sleep 5
    done ) & GATE_BUSY_WATCH=$!
}
gate_timed_watch_stop() { gate_busy_watch_stop; }
