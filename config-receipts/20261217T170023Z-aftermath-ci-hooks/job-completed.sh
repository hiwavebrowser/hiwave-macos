#!/bin/bash
# GitHub Actions runner hook (ACTIONS_RUNNER_HOOK_JOB_COMPLETED): this job no longer holds the machine.
rm -f "/Users/Shared/hiwave-ci/locks/ci.busy.${GITHUB_RUN_ID:-0}.${GITHUB_JOB:-job}"
exit 0
