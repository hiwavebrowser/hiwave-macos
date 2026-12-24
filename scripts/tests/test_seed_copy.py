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

    def run_it(self, *args, **stubs):
        """`stubs`: a program of that name in front of the real one, as a shell body."""
        bin_ = self.d / "bin"
        for name, body in stubs.items():
            bin_.mkdir(exist_ok=True)
            (bin_ / name).write_text("#!/bin/bash\n" + body)
            (bin_ / name).chmod(0o755)
        return subprocess.run(["bash", str(GATE / "seed_copy.sh"), *map(str, args)], capture_output=True, text=True, timeout=60,
                              env={**os.environ, "PATH": "%s:%s" % (bin_, os.environ["PATH"])})

    def nothing_left(self):
        self.assertEqual(sorted(p.name for p in self.d.iterdir() if p.name != "bin"), ["seed", "wt"])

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
        self.nothing_left()
        self.assertEqual(int(self.src.stat().st_mtime), OLD)

    def test_files_that_cannot_be_listed_or_touched_leave_no_target(self):
        r = self.run_it(self.seed, self.to, self.wt, touch="exit 1\n")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.nothing_left()
        (self.wt / ".git/index").write_bytes(b"garbage")
        r = self.run_it(self.seed, self.to, self.wt, touch='exec /usr/bin/touch "$@"\n')
        self.assertEqual(r.returncode, 1, r.stdout)
        self.nothing_left()

    def test_a_folder_inside_a_checkout_or_outside_any_is_refused(self):
        for wt in (self.wt / "crates", self.seed, self.d / "none"):
            r = self.run_it(self.seed, self.to, wt)
            self.assertEqual(r.returncode, 2, (wt, r.stdout))
            self.nothing_left()

    def test_a_clone_without_its_files_is_fine_and_touches_none(self):
        subprocess.run(["git", "clone", "-q", "--no-checkout", str(self.wt), str(self.d / "bare")], check=True, capture_output=True)
        # GNU xargs runs its command once on empty input, macOS's does not: a touch without a file is an error there
        r = self.run_it(self.seed, self.to, self.d / "bare", xargs='exec touch\n')
        self.assertEqual((r.returncode, "0 files" in r.stdout), (0, True), r.stderr)
        self.assertTrue((self.to / "debug/dep-lib-a").exists())

    def test_a_killed_run_leaves_no_target_and_the_next_one_is_whole(self):
        r = self.run_it(self.seed, self.to, self.wt, sleep="kill -9 $PPID\n")   # the copy is whole, nothing is touched yet
        self.assertNotEqual(r.returncode, 0)
        self.assertFalse(self.to.exists())
        (self.d / "to.copying/half").write_text("x")
        r = self.run_it(self.seed, self.to, self.wt, sleep='exec /bin/sleep "$@"\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([p.name for p in self.to.iterdir()], ["debug"])
        self.assertGreater(self.src.stat().st_mtime, BUILT)

    def test_a_target_that_cannot_be_put_in_place_is_an_error(self):
        r = self.run_it(self.seed, self.to, self.wt, mv="exit 1\n")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.nothing_left()
        r = self.run_it(self.seed, self.to, self.wt, mv='exec /bin/mv "$@"\n', sleep='mkdir "%s"\n' % self.to)   # it appears during the run
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertEqual(list(self.to.iterdir()), [])
        self.assertFalse((self.d / "to.copying").exists())

    def test_a_smoke_checks_its_sources_out_after_it_has_copied_a_target(self):
        body = smoke_poll.lane_body("smk-x", "a smoke", "--pr 1", "out", ["a" * 40], "b" * 40, False, source="/repo")
        clone, copy, run = (body.index(s) for s in ("git clone -q --no-checkout", 'cp -cR "$A/lane-target-', '/scripts/gate/smoke.py" lane'))
        self.assertTrue(clone < copy < run)
        self.assertNotIn('git -C "$J-wt" checkout', body)
        self.assertIn('git(wt, "checkout", "-q", "--detach", sha)', (GATE / "smoke.py").read_text())


if __name__ == "__main__":
    unittest.main()
