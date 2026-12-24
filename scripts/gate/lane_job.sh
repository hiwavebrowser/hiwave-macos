#!/bin/bash
# lane_job.sh JOB.cmd: run a lane job and leave its exit code in JOB.rc, so a runner that was restarted while the job ran
# still learns it (it cannot `wait` for a job it did not start). A SIGTERM goes on to the job, and JOB.cut says there was one:
# a shutdown sends it to every process, and that job has to run again (aftermath_lanes.sh adopt).
bash "$1" & c=$!
trap ': > "${1%.cmd}.cut"; kill -TERM "$c" 2>/dev/null' TERM INT
wait "$c"; rc=$?
while kill -0 "$c" 2>/dev/null; do wait "$c"; rc=$?; done   # a trapped signal ends `wait` early
# A shutdown may reach the job, or a program in it, a moment before this script: the job then looks as if it failed by itself.
[ "$rc" = 0 ] || { sleep 1 & wait $!; }
echo "$rc" > "${1%.cmd}.rc.tmp" && mv -f "${1%.cmd}.rc.tmp" "${1%.cmd}.rc"
exit "$rc"
