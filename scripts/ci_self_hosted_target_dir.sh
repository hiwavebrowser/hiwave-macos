#!/usr/bin/env bash
# The cargo target dir and job limit for a CI job on the self-hosted runner.
#
# Run by the "Persistent cargo target dir (self-hosted runner only)" step of
# every routed macOS job (parity.yml, develop-compile.yml), straight after
# checkout. Checkout wipes the workspace, `target/` included, so those jobs
# build in a directory outside it, which this script writes to $GITHUB_ENV as
# CARGO_TARGET_DIR.
#
# The directory is PER RUNNER: $HOME/ci-target-<RUNNER_NAME>. Several runner
# instances are registered on the machine under one label, and each runs one
# job at a time, so a runner's own directory is never used by two jobs at once.
# RUNNER_NAME is set by the runner; the script refuses a name that is unset,
# empty, or holds anything but letters, digits, `.`, `_` and `-` (no `/`, so
# the name cannot leave $HOME).
#
# That directory never shrinks by itself: cargo does not collect old
# artifacts, and it was 13 GB after one run. So before choosing it, the script
# deletes it WHOLE when any limit below is passed. A wipe costs the next job
# on this runner one cold build.
#
# It deletes this runner's directory and nothing else (never another runner's,
# even when the total across them is what is over), and stops before building
# that path when HOME is unset, empty, relative, missing or the root directory,
# so a bad HOME cannot turn the path into a wider one. It prints sizes in GB
# and no paths or names: the repository's job logs are public.
#
# It also writes CARGO_BUILD_JOBS, so a runner compiles with a few processes
# instead of one per core: the runners share the machine with the gate's own
# lanes, which start nothing while the load is high.
#
# Guarded by scripts/tests/test_batch_macos_runner_routing.py, which runs it
# against a temporary HOME.
set -uo pipefail

# Delete the target dir when it holds more than this ...
max_used_gb=80
# ... or when every runner's directory together ($HOME/ci-target-*) holds
# more than this. Keep it above (runners x a warm dir's usual size), or the
# runners take turns wiping a dir that is not too big on its own ...
max_total_gb=200
# ... or when the volume holding HOME has less than this free.
min_free_gb=150

# rustc processes per runner. 18 cores, up to four runners.
cargo_jobs=4

home="${HOME:-}"
resolved=""
case "$home" in
  /*) resolved="$(cd "$home" 2>/dev/null && pwd -P)" ;;
esac
# Nothing left once the slashes are gone: empty (not absolute, or no such
# directory) or the root itself.
if [ -z "${resolved//\//}" ]; then
  echo "::error::HOME is unset, empty, relative, missing or the root directory on the self-hosted runner; refusing to choose or clean a cargo target dir"
  exit 1
fi

runner="${RUNNER_NAME:-}"
case "$runner" in
  ''|*[!A-Za-z0-9._-]*)
    echo "::error::RUNNER_NAME is unset, empty or holds characters other than letters, digits, '.', '_' and '-'; refusing to choose or clean a cargo target dir"
    exit 1
    ;;
esac

target="$HOME/ci-target-$runner"

gb() {
  awk -v kb="$1" 'BEGIN { printf "%.1f", kb / 1048576 }'
}

is_number() {
  case "$1" in
    ''|*[!0-9]*) return 1 ;;
    *) return 0 ;;
  esac
}

if [ -d "$target" ]; then
  used_kb="$(du -sk "$target" 2>/dev/null | awk 'NR == 1 { print $1 }')"
  free_kb="$(df -Pk "$HOME" 2>/dev/null | awk 'NR == 2 { print $4 }')"
  # Every runner's directory, this one included (it exists, so the glob
  # matches). Read only: a directory another job is writing or wiping may make
  # du complain, and the sum is then a little off, which is fine for a cap.
  total_kb="$(du -sk "$HOME"/ci-target-* 2>/dev/null | awk '$1 ~ /^[0-9]+$/ { sum += $1; n++ } END { if (n) printf "%d", sum }')"
  if ! is_number "$used_kb" || ! is_number "$free_kb" || ! is_number "$total_kb"; then
    echo "::warning::could not read the cargo target dir's size, the total of the runners' dirs or the free space on their volume; the target dir was left as it is"
  else
    reason=""
    if [ "$used_kb" -gt $((max_used_gb * 1048576)) ]; then
      reason="it held $(gb "$used_kb") GB, over the ${max_used_gb} GB cap"
    elif [ "$total_kb" -gt $((max_total_gb * 1048576)) ]; then
      reason="the runners' dirs held $(gb "$total_kb") GB together, over the ${max_total_gb} GB total cap"
    elif [ "$free_kb" -lt $((min_free_gb * 1048576)) ]; then
      reason="its volume had $(gb "$free_kb") GB free, under the ${min_free_gb} GB floor"
    fi
    if [ -z "$reason" ]; then
      echo "cargo target dir kept: $(gb "$used_kb") GB used (cap ${max_used_gb} GB), $(gb "$total_kb") GB across runners (total cap ${max_total_gb} GB), $(gb "$free_kb") GB free (floor ${min_free_gb} GB)"
    else
      rm -rf -- "$target"
      if [ -e "$target" ]; then
        echo "::warning::the cargo target dir is past a limit ($reason) and could not be removed"
      else
        echo "cargo target dir wiped: $reason; freed $(gb "$used_kb") GB (the next build is cold)"
      fi
    fi
  fi
fi

echo "CARGO_BUILD_JOBS=$cargo_jobs" >> "$GITHUB_ENV"
echo "CARGO_TARGET_DIR=$target" >> "$GITHUB_ENV"
