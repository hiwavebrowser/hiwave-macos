#!/usr/bin/env python3
"""The shared disk limits (scripts/gate/limits.env, limits.py): one file, a machine override, every reader, and the lanes
runner's jobs. Run: python3 scripts/tests/test_gate_limits.py"""
import os
import re
import sys
import tempfile
import unittest
import unittest.mock as mock
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import limits  # noqa: E402
import test_lanes_yield_to_gate as lanes_bed  # noqa: E402


class Limits(unittest.TestCase):
    def test_the_machines_file_changes_a_limit_at_once_and_a_typo_changes_nothing(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"GATE_STATE_DIR": d}):
            was = limits.get("DISK_BUILD_MIN_GB")
            f = Path(d) / "limits.env"
            f.write_text("# tonight\nDISK_BUILD_MIN_GB=90\nDISK_SMOKE_MIN_GB = 5\nDISK_TYPO_GB=1\nrm -rf /\n")
            self.assertEqual(limits.get("DISK_BUILD_MIN_GB"), 90)
            self.assertEqual(limits.get("DISK_SMOKE_MIN_GB"), limits.read(limits.REPO_FILE)["DISK_SMOKE_MIN_GB"])
            self.assertNotIn("DISK_TYPO_GB", limits.load())
            f.unlink()
            self.assertEqual(limits.get("DISK_BUILD_MIN_GB"), was)

    def test_no_tool_carries_a_disk_limit_of_its_own(self):
        for f in GATE.glob("*.py"):
            for i, line in enumerate(f.read_text().splitlines(), 1):
                self.assertIsNone(re.search(r"^\w*(DISK|FLOOR)\w*\s*=\s*(int\(|\d)", line), "%s:%d %s" % (f.name, i, line))


@unittest.skipUnless(lanes_bed.has_loadavg(), "aftermath_lanes.sh reads vm.loadavg (macOS)")
class LaneJobs(lanes_bed.LanesYieldToGate):

    def test_a_job_gets_the_limits_in_its_environment(self):
        (self.tmp / "state" / "limits.env").write_text("LANES_START_GAP_S=0\nDISK_BUILD_MIN_GB=77\n")
        (self.queue / "lanes" / "lim.cmd").write_text('echo "floor $DISK_BUILD_MIN_GB $DISK_SMOKE_MIN_GB"\n')
        self.start()
        self.assertTrue(self.started(20), self.lanes_log())
        self.assertIn("floor 77 %d" % limits.read(limits.REPO_FILE)["DISK_SMOKE_MIN_GB"], (self.queue / "done" / "lim.log").read_text())


for _n in [n for n in dir(lanes_bed.LanesYieldToGate) if n.startswith("test_")]:
    setattr(LaneJobs, _n, None)   # only the bed is reused, not its tests

if __name__ == "__main__":
    unittest.main()
