"""
test_replay_tools.py: runs tools/replay/test_replay.py (unittest) from CI's script-guards job.

The replay server's own tests (URL normalisation, the server, concat assembly, the trace diff and the
Chrome helper's self-test) lived beside the tool and nothing in CI ran them. script-guards runs every
scripts/tests/test_*.py with plain python3 and sets up node, which the Chrome helper's self-test
needs. Exits with unittest's code.
"""

import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]

if __name__ == "__main__":
    sys.exit(subprocess.call([sys.executable, "-m", "unittest", "-v", str(ROOT / "tools" / "replay" / "test_replay.py")], cwd=str(ROOT)))
