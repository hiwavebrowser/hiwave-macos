#!/usr/bin/env bash
# The cargo target dir for a CI job on the self-hosted runner.
#
# Run by the "Persistent cargo target dir (self-hosted runner only)" step of
# the five batch-routed jobs in .github/workflows/parity.yml, straight after
# checkout. Checkout wipes the workspace, `target/` included, so those jobs
# build in one directory outside it, $HOME/ci-target, which this script writes
# to $GITHUB_ENV as CARGO_TARGET_DIR.
#
# That directory never shrinks by itself: cargo does not collect old
# artifacts, and it was 13 GB after one run. So before choosing it, the script
# deletes it WHOLE when either limit below is passed. A wipe costs the next
# job one cold build.
#
# It deletes $HOME/ci-target and nothing else, and stops before building that
# path when HOME is unset, empty, relative, missing or the root directory, so
# a bad HOME cannot turn the path into a wider one. It prints sizes in GB and
# no paths: the repository's job logs are public.
#
# Guarded by scripts/tests/test_batch_macos_runner_routing.py, which runs it
# against a temporary HOME.
set -uo pipefail

# Delete the target dir when it holds more than this ...
max_used_gb=80
# ... or when the volume holding HOME has less than this free.
min_free_gb=150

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

target="$HOME/ci-target"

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
  if ! is_number "$used_kb" || ! is_number "$free_kb"; then
    echo "::warning::could not read the cargo target dir's size or the free space on its volume; the target dir was left as it is"
  else
    reason=""
    if [ "$used_kb" -gt $((max_used_gb * 1048576)) ]; then
      reason="it held $(gb "$used_kb") GB, over the ${max_used_gb} GB cap"
    elif [ "$free_kb" -lt $((min_free_gb * 1048576)) ]; then
      reason="its volume had $(gb "$free_kb") GB free, under the ${min_free_gb} GB floor"
    fi
    if [ -z "$reason" ]; then
      echo "cargo target dir kept: $(gb "$used_kb") GB used (cap ${max_used_gb} GB), $(gb "$free_kb") GB free (floor ${min_free_gb} GB)"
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

echo "CARGO_TARGET_DIR=$target" >> "$GITHUB_ENV"
