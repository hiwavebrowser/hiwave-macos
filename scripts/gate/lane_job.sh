#!/bin/bash
# lane_job.sh JOB.cmd: run a lane job and leave its exit code in JOB.rc, so a runner that was restarted while the job ran
# still learns it (it cannot `wait` for a job it did not start). A SIGTERM goes on to the job, and JOB.cut says there was one:
# a shutdown sends it to every process, and that job has to run again (aftermath_lanes.sh adopt).
# A job that would start Chrome without the keychain switches does not run (chrome_rule.py): exit 3. A check that fails itself stops nothing.
python3 "$(dirname "$0")/chrome_rule.py" "$1" 2>/dev/null & c=$!
trap ': > "${1%.cmd}.cut"; kill -TERM "$c" 2>/dev/null; stop=1' TERM INT
wait "$c"; rc=$?
[ -z "${stop:-}" ] || { echo 143 > "${1%.cmd}.rc.tmp" && mv -f "${1%.cmd}.rc.tmp" "${1%.cmd}.rc"; exit 143; }
[ "$rc" = 3 ] && { echo 3 > "${1%.cmd}.rc.tmp" && mv -f "${1%.cmd}.rc.tmp" "${1%.cmd}.rc"; exit 3; }
bash "$1" & c=$!
trap ': > "${1%.cmd}.cut"; kill -TERM "$c" 2>/dev/null' TERM INT
wait "$c"; rc=$?
while kill -0 "$c" 2>/dev/null; do wait "$c"; rc=$?; done   # a trapped signal ends `wait` early
# A shutdown may reach the job, or a program in it, a moment before this script: the job then looks as if it failed by itself.
[ "$rc" = 0 ] || { sleep 1 & wait $!; }
echo "$rc" > "${1%.cmd}.rc.tmp" && mv -f "${1%.cmd}.rc.tmp" "${1%.cmd}.rc"
exit "$rc"
