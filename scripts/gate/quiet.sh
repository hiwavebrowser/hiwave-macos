# quiet.sh: for a job in the serial queue whose result depends on the load (video playback, a timing that does not use
# gate_timed_begin). Put this line in its .cmd, before the work, with the load it can stand:
#     . "$HOME/repos/gate-tools/scripts/gate/quiet.sh" 10
# From there until the job ends no new lane job (shards included) and no new CI job starts: it holds gate.smoke, which both
# honour (gate_busy.sh); a CI job that has waited CI_WAIT_CAP_S (45 min) starts anyway (ci_job_started.sh), so the load is
# printed again when the job ends. It goes on once the 1-minute load has been under the number for 30 s. What runs already goes on.
# A load that stays high for QUIET_MAX_S (3 h) ends the job with exit 75 and "not run", so the queue moves on.
# A job further back in the queue holds nothing: only the one whose turn it is does.
case ${1:-} in ''|*[!0-9]*) echo "quiet.sh: give it a load, a whole number: . quiet.sh 10" >&2; exit 2 ;; esac
_q_mark=${GATE_BUSY_DIR:-/Users/Shared/hiwave-ci}/gate.smoke
_q_end() { [ -z "${_q_ran:-}" ] || echo "[$(date +%T)] quiet: load $(_q_load) at the end"; grep -q " pid $$\$" "$_q_mark" 2>/dev/null && rm -f "$_q_mark"; return 0; }
_q_load() { sysctl -n vm.loadavg | awk '{ print $2 }'; }
trap _q_end EXIT
trap 'exit 143' TERM INT HUP
_q_t0=$(date +%s) _q_n=0 _q_said=""
while [ "$_q_n" -lt 3 ]; do
  _q_p=$(sed -n 's/.* pid \([0-9][0-9]*\)$/\1/p' "$_q_mark" 2>/dev/null) || true   # no marker yet, in a job with set -e
  if [ -n "$_q_p" ] && [ "$_q_p" != "$$" ] && kill -0 "$_q_p" 2>/dev/null; then _q_n=0   # another exclusive window: after it
  else
    [ "$_q_p" = "$$" ] || { echo "$(basename "$0" .cmd) since $(date '+%F %T') pid $$" > "$_q_mark.tmp.$$" && mv -f "$_q_mark.tmp.$$" "$_q_mark"; } || exit 2
    if _q_load | awk -v max="$1" '{ exit !($1 + 0 < max + 0) }'; then _q_n=$((_q_n + 1)); else _q_n=0; fi
  fi
  [ "$_q_n" -gt 0 ] || [ -n "$_q_said" ] || { echo "[$(date +%T)] quiet: waiting for load < $1 (it is $(_q_load))"; _q_said=1; }
  if [ "$_q_n" = 0 ] && [ $(($(date +%s) - _q_t0)) -ge "${QUIET_MAX_S:-10800}" ]; then
    echo "[$(date +%T)] quiet: load still $(_q_load) after $(($(date +%s) - _q_t0)) s, wanted < $1: not run"; exit 75
  fi
  sleep "${QUIET_POLL_S:-10}"
done
echo "[$(date +%T)] quiet: load $(_q_load), waited $(($(date +%s) - _q_t0)) s"
_q_ran=1
