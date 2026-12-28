#!/usr/bin/env python3
"""The build folder the workers' lane jobs use in turn (scripts/gate/shared_build.sh). Run: python3 scripts/tests/test_shared_build.py"""
import os
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

SH = Path(__file__).resolve().parents[1] / "gate/shared_build.sh"


class Shared(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        self.up = self.d / "up"
        self.up.mkdir()
        self.git("init", "-q", "-b", "develop")
        self.shas = []
        for i in (1, 2):
            (self.up / "f").write_text("%d\n" % i)
            self.git("add", "f")
            self.git("commit", "-qm", str(i))
            self.shas.append(self.git("rev-parse", "HEAD"))
        self.env = {**os.environ, "GATE_ARTIFACT_DIR": str(self.d / "a"), "SHARED_FROM": str(self.up), "SHARED_ORIGIN": str(self.up)}

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *a):
        return subprocess.run(["git", "-c", "user.email=t@example.invalid", "-c", "user.name=t", "-C", str(self.up), *a], check=True, capture_output=True, text=True).stdout.strip()

    def job(self, body, kind="engine", **env):
        return subprocess.run(["bash", "-c", '. "%s" %s\n%s' % (SH, kind, body)], env={**self.env, **env}, capture_output=True, text=True, timeout=60)

    def test_it_stands_on_the_commit_and_says_so_and_the_next_job_finds_it_clean(self):
        a, b = self.shas
        r = self.job('at %s && echo x > new && run cat f new; echo "rc $?"; echo "$CARGO_TARGET_DIR"' % a)
        self.assertEqual(r.stdout.splitlines(), ["##### " + a, "== at %s, changed: new: cat f new" % a[:9], "1", "x", "rc 0", str(self.d / "a/shared-engine/target")], r.stderr)
        r = self.job("at %s && run cat f; ls; exit 5" % b)
        self.assertEqual((r.returncode, r.stdout.splitlines()[1:]), (5, ["== at %s: cat f" % b[:9], "2", "f"]))

    def test_the_commands_own_result_comes_back_and_a_moved_checkout_is_no_result(self):
        r = self.job('at %s; run false; echo "rc $?"; run git checkout -q --detach %s; echo "rc $?"' % tuple(self.shas))
        self.assertIn("rc 1\n", r.stdout)
        self.assertTrue(r.stdout.endswith("the checkout moved meanwhile: no result\nrc 97\n"), r.stdout)

    def test_a_file_unpacked_with_an_old_date_counts_as_changed_now_once(self):
        r = self.job('at %s; echo y > f; touch -t 200001010000 f; run true; stat -c %%Y f 2>/dev/null || stat -f %%m f; touch -t 200001010000 f; run true; stat -c %%Y f 2>/dev/null || stat -f %%m f' % self.shas[0])
        first, second = [int(l) for l in r.stdout.splitlines() if l.isdigit()]
        self.assertLess(abs(first - time.time()), 60)
        self.assertLess(second, 1000000000)   # the same content: not built again

    def test_a_changed_file_put_back_with_an_old_date_is_built_again_too(self):
        r = self.job('at %s; echo y > f; run true; git checkout -q f; touch -t 200001010000 f; run true; stat -c %%Y f 2>/dev/null || stat -f %%m f' % self.shas[0])
        self.assertLess(abs(int(r.stdout.splitlines()[-1]) - time.time()), 60, r.stdout)

    def halves(self, fails=(), crash=False, tests=("a::x", "a::y", "b::z", "c::w")):
        """`halves` with a cargo and a test program of our own: -> (exit code, lines, the names each program was given)."""
        prog, bin_ = self.d / "prog", self.d / "bin"
        bin_.mkdir(exist_ok=True)
        prog.write_text("""#!/usr/bin/env python3
import os, sys
tests, fails, crash = %r, %r, %r
if "--list" in sys.argv:
    print("\\n".join(t + ": test" for t in tests)); sys.exit()
mine = sys.argv[sys.argv.index("--exact") + 1:]
open(%r + "/ran", "a").write(" ".join(mine) + "|" + os.environ.get("RUST_MIN_STACK", "") + "\\n")
for t in mine:
    if crash and t == "c::w": os.abort()
    print("test %%s ... %%s" %% (t, "FAILED" if t in fails else "ok"), flush=True)
bad = [t for t in mine if t in fails]
if bad: print("\\nfailures:\\n    " + "\\n    ".join(bad))
print("\\ntest result: %%s. %%d passed; %%d failed; 0 ignored; 0 measured; 0 filtered out" %% ("FAILED" if bad else "ok", len(mine) - len(bad), len(bad)))
sys.exit(101 if bad else 0)
""" % (list(tests), list(fails), crash, str(self.d)))
        prog.chmod(0o755)
        (bin_ / "cargo").write_text("""#!/bin/sh
echo "$@" > "%s/args"
echo '{"reason":"compiler-artifact","executable":"%s","profile":{"test":true},"manifest_path":"%s/Cargo.toml","target":{"name":"e","kind":["lib"]}}'
""" % (self.d, prog, self.d))
        (bin_ / "cargo").chmod(0o755)
        (self.d / "ran").unlink(missing_ok=True)
        r = self.job("at %s; halves test -p e --lib" % self.shas[0], PATH="%s:%s" % (bin_, os.environ["PATH"]))
        ran = (self.d / "ran").read_text().splitlines() if (self.d / "ran").exists() else []
        return r.returncode, r.stdout.splitlines(), sorted(l.split("|")[0].split() for l in ran)

    def test_the_whole_suite_runs_in_two_halves_side_by_side(self):
        rc, out, ran = self.halves()
        self.assertEqual((rc, ran), (0, [["a::x", "a::y"], ["b::z", "c::w"]]), out)
        self.assertIn("two_halves: 4 tests, 2 and 2 side by side", out)
        self.assertEqual(out[-1], "two_halves: 4 passed, 0 failed, 0 ignored of 4")
        self.assertIn("--no-run", (self.d / "args").read_text())

    def test_a_failure_in_either_half_and_one_that_ran_fewer_are_red(self):
        for bad in ("a::y", "c::w"):
            rc, out, _ = self.halves(fails=[bad])
            self.assertEqual((rc, out[-1]), (101, "two_halves: 3 passed, 1 failed, 0 ignored of 4"))
            self.assertIn("    " + bad, out)
        rc, out, _ = self.halves(crash=True)
        self.assertEqual(rc, 97, out)
        self.assertIn("did not run all its tests", out[-1])

    def test_one_group_of_tests_is_not_run_twice(self):
        """An empty half would run every test: --exact without names."""
        rc, out, ran = self.halves(tests=("a::x", "a::y"))
        self.assertEqual((rc, ran), (0, [["a::x", "a::y"]]), out)

    def test_only_a_full_sha_is_taken(self):
        """A name stayed on the clone's commit after the branch had moved (R2 on #2367)."""
        for name in ("develop", self.shas[1][:9], "HEAD"):
            r = self.job('at %s; echo "rc $?"; run true; echo "rc $?"' % name)
            self.assertEqual(r.stdout.splitlines(), ["at: the full 40 characters, not '%s'" % name, "rc 2", "at <commit> first", "rc 97"])

    def test_nothing_of_the_last_job_stays_ignored_files_and_a_killed_checkouts_lock_included(self):
        (self.up / ".gitignore").write_text("*.db\n")
        self.git("add", ".gitignore")
        self.git("commit", "-qm", "3")
        sha = self.git("rev-parse", "HEAD")
        self.job("at %s; echo x > left.db; mkdir -p sub; git init -q sub/repo; touch .git/index.lock" % sha)
        r = self.job("at %s; ls -A" % self.shas[1] + "; at %s; ls -A" % sha)
        self.assertEqual(r.stdout.splitlines(), ["##### " + self.shas[1], ".git", "f", "##### " + sha, ".git", ".gitignore", "f"], r.stderr)

    def test_no_commit_no_run(self):
        r = self.job('at 0123456789012345678901234567890123456789; echo "rc $?"; run true; echo "rc $?"')
        self.assertIn("no commit 0123", r.stdout)
        self.assertTrue(r.stdout.endswith("at <commit> first\nrc 97\n"), r.stdout)
        self.assertEqual(self.job("echo never", kind="sg").returncode, 96)

    def test_one_job_at_a_time_and_a_dead_ones_claim_is_taken_over(self):
        p = subprocess.Popen(["bash", "-c", '. "%s" engine; echo in; sleep 30 & wait' % SH], env=self.env, stdout=subprocess.PIPE, text=True)
        try:
            self.assertEqual(p.stdout.readline(), "in\n")
            r = self.job("echo never", SHARED_WAIT_S="1")
            self.assertEqual((r.returncode, "never" in r.stdout, "still in use by pid %d" % p.pid in r.stdout), (96, False, True), r.stdout)
            self.assertEqual(self.job("echo mine", kind="app", SHARED_WAIT_S="1").stdout, "mine\n")   # the other folder is free
        finally:
            p.kill()
            p.wait()
            p.stdout.close()
        self.assertEqual(self.job("echo mine", SHARED_WAIT_S="10").stdout, "mine\n")

    def test_a_folder_that_grew_too_large_is_built_again(self):
        t = self.d / "a/shared-engine/target"
        t.mkdir(parents=True)
        (t / "x").write_text("x" * 5000)
        self.assertIn("from cold", self.job("true", SHARED_MAX_GB="0").stdout)
        self.assertFalse(t.exists())


if __name__ == "__main__":
    unittest.main()
