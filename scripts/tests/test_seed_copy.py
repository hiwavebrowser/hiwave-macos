#!/usr/bin/env python3
"""scripts/gate/seed_copy.sh: a build's own copy of an idle target dir, safe for a checkout that is older than the copied build.

2026-12-24: a lane job copied another worker's target into an old checkout. cargo judges by file times and took that
branch's crates for this one's; it showed only because a struct had a new field.

Pure Python standard library plus bash and git (script-guards CI lane).
Run: python3 scripts/tests/test_seed_copy.py
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import smoke_poll  # noqa: E402

OLD, BUILT = 1_700_000_000, 1_750_000_000   # the checkout, then the other branch's build


@unittest.skipIf(os.name == "nt", "a bash script for the build machine")
class SeedCopy(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.d = Path(t.name)
        self.wt, self.seed, self.to = self.d / "wt", self.d / "seed", self.d / "to"
        (self.wt / "crates/a b").mkdir(parents=True)
        self.src = self.wt / "crates/a b/lib.rs"
        self.src.write_text("x")
        g = lambda *a: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *a], cwd=self.wt, check=True, capture_output=True)
        g("init", "-q")
        g("add", "crates")
        g("commit", "-q", "-m", "one")
        (self.seed / "debug").mkdir(parents=True)
        self.dep = self.seed / "debug/dep-lib-a"
        self.dep.write_text("built from another branch")
        os.utime(self.src, (OLD, OLD))
        os.utime(self.dep, (BUILT, BUILT))

    def run_it(self, *args):
        return subprocess.run(["bash", str(GATE / "seed_copy.sh"), *map(str, args)], capture_output=True, text=True, timeout=60)

    def test_every_source_is_newer_than_the_copied_build(self):
        r = self.run_it(self.seed, self.to, self.wt)
        self.assertEqual(r.returncode, 0, r.stderr)
        copied = self.to / "debug/dep-lib-a"
        self.assertEqual(copied.read_text(), "built from another branch")
        self.assertEqual(int(copied.stat().st_mtime), BUILT)   # the copy keeps its times: that is the trap
        self.assertGreater(self.src.stat().st_mtime, copied.stat().st_mtime)
        self.assertEqual(int(self.dep.stat().st_mtime), BUILT)   # the owner's own is left as it was

    def test_a_missing_seed_or_a_target_already_there_changes_nothing(self):
        self.assertEqual(self.run_it(self.d / "none", self.to, self.wt).returncode, 1)
        self.assertFalse(self.to.exists())
        self.to.mkdir()
        self.assertEqual(self.run_it(self.seed, self.to, self.wt).returncode, 2)
        self.assertEqual(list(self.to.iterdir()), [])
        self.assertEqual(int(self.src.stat().st_mtime), OLD)

    @unittest.skipIf(hasattr(os, "geteuid") and os.geteuid() == 0, "root reads everything")
    def test_a_copy_that_is_not_whole_leaves_no_target(self):
        self.dep.chmod(0)
        self.addCleanup(self.dep.chmod, 0o600)
        r = self.run_it(self.seed, self.to, self.wt)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertEqual(sorted(p.name for p in self.d.iterdir()), ["seed", "wt"])
        self.assertEqual(int(self.src.stat().st_mtime), OLD)

    def test_a_smoke_checks_its_sources_out_after_it_has_copied_a_target(self):
        body = smoke_poll.lane_body("smk-x", "a smoke", "--pr 1", "out", ["a" * 40], "b" * 40, False, source="/repo")
        clone, copy, run = (body.index(s) for s in ("git clone -q --no-checkout", 'cp -cR "$A/lane-target-', '/scripts/gate/smoke.py" lane'))
        self.assertTrue(clone < copy < run)
        self.assertNotIn('git -C "$J-wt" checkout', body)
        self.assertIn('git(wt, "checkout", "-q", "--detach", sha)', (GATE / "smoke.py").read_text())


if __name__ == "__main__":
    unittest.main()
