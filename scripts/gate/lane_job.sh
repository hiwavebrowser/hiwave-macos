#!/bin/bash
# lane_job.sh JOB.cmd: run a lane job and leave its exit code in JOB.rc, so a runner that was restarted while the job ran
# still learns it (it cannot `wait` for a job it did not start). A SIGTERM goes on to the job.
bash "$1" & c=$!
trap 'kill -TERM "$c" 2>/dev/null' TERM INT
wait "$c"; rc=$?
while kill -0 "$c" 2>/dev/null; do wait "$c"; rc=$?; done   # a trapped signal ends `wait` early
echo "$rc" > "${1%.cmd}.rc.tmp" && mv -f "${1%.cmd}.rc.tmp" "${1%.cmd}.rc"
exit "$rc"
