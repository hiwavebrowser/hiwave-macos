#!/bin/bash
# GitHub Actions runner hook (ACTIONS_RUNNER_HOOK_JOB_COMPLETED): this job no longer holds the machine.
# In the repo as scripts/gate/ci_job_completed.sh; deployed on aftermath as /Users/Shared/hiwave-ci/job-completed.sh.
rm -f "${CI_HOOK_DIR:-/Users/Shared/hiwave-ci}/locks/ci.busy.${GITHUB_RUN_ID:-0}.${GITHUB_JOB:-job}"
exit 0
