#!/usr/bin/env python3
"""The build machine's shared limits (limits.env): get("DISK_BUILD_MIN_GB"), read fresh on every call, so a change on the
machine ($GATE_STATE_DIR/limits.env, same format) applies at once. `limits.py` prints KEY=number lines for a shell."""
import os
import re
import sys
from pathlib import Path

REPO_FILE = Path(__file__).resolve().parent / "limits.env"
LINE = re.compile(r"^([A-Z][A-Z0-9_]*)=(\d+)$")


def machine_file() -> Path:
    return Path(os.environ.get("GATE_STATE_DIR") or Path.home() / "repos/gate-state") / "limits.env"


def read(path: Path) -> dict:
    """{key: number}. A line that is neither a comment nor KEY=number is reported and skipped: a typo in the machine's
    file must not stop the runner or silently become 0."""
    out = {}
    try:
        lines = Path(path).read_text().splitlines()
    except OSError:
        return out
    for i, line in enumerate(lines, 1):
        line = line.strip()
        m = LINE.match(line)
        if m:
            out[m.group(1)] = int(m.group(2))
        elif line and not line.startswith("#"):
            print("limits: %s:%d ignored: %s" % (path, i, line[:80]), file=sys.stderr)
    return out


def load() -> dict:
    known = read(REPO_FILE)
    mine = read(machine_file())
    for k in sorted(set(mine) - set(known)):
        print("limits: %s: unknown key %s ignored" % (machine_file(), k), file=sys.stderr)
    return {**known, **{k: v for k, v in mine.items() if k in known}}


def get(key: str) -> int:
    return load()[key]


if __name__ == "__main__":
    print("\n".join("%s=%d" % kv for kv in load().items()))
