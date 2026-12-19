#!/usr/bin/env bash
# Run the sg-diff corpus against the current build and write a dated triage table.
# --out-root must be outside the repo. Exit 1 when a difference is new against
# the last saved table.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
python="${PYTHON:-python3}"
if ! command -v "$python" >/dev/null 2>&1; then
  python=python
fi
cd "$repo"
exec "$python" "$here/nightly.py" "$@"
