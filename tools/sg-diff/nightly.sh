#!/usr/bin/env bash
# Run the sg-diff corpus against the current build and write a dated triage table.
# --out-root must be outside the repo. Exit 1 when a difference is new against
# the last saved table. Requires Python 3.11+ (prefers python3.11 over python3).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
if [ -n "${PYTHON:-}" ]; then
  python="$PYTHON"
elif command -v python3.11 >/dev/null 2>&1; then
  python=python3.11
elif command -v python3 >/dev/null 2>&1; then
  python=python3
else
  python=python
fi
cd "$repo"
exec "$python" "$here/nightly.py" "$@"
