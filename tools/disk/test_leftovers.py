"""Tests for tools/disk/leftovers.py (plain unittest; run by scripts/tests/test_disk_leftovers_tool.py in CI's
script-guards job and the Mac gate's scripts stage). Builds throwaway git repos in a temp folder; needs git."""
from __future__ import annotations

import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import leftovers  # noqa: E402

OLD = time.time() - 10 * 86400


def sh(cwd, *argv):
    subprocess.run(argv, cwd=cwd, check=True, capture_output=True)


def age(p: Path, t=OLD):
    for root, dirs, files in os.walk(p):
        for n in dirs + files:
            os.utime(os.path.join(root, n), (t, t), follow_symlinks=False)
    os.utime(p, (t, t))


class LeftoversTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        t = Path(self.tmp.name)
        env = {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
               "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid"}
        os.environ.update(env)
        sh(t, "git", "init", "-q", "--bare", "-b", "develop", "origin.git")
        sh(t, "git", "clone", "-q", str(t / "origin.git"), "main")
        m = t / "main"
        (m / ".gitignore").write_text("target/\n")
        (m / "a.txt").write_text("a")
        sh(m, "git", "add", ".gitignore", "a.txt")
        sh(m, "git", "commit", "-q", "-m", "one")
        sh(m, "git", "push", "-q", "origin", "HEAD:develop")
        sh(m, "git", "fetch", "-q")
        wt = t / "wt"
        sh(m, "git", "worktree", "add", "-q", "-b", "merged-work", str(wt / "merged"), "origin/develop")
        sh(m, "git", "worktree", "add", "-q", "-b", "open-work", str(wt / "unmerged"), "origin/develop")
        (wt / "unmerged" / "b.txt").write_text("b")
        sh(wt / "unmerged", "git", "add", "b.txt")
        sh(wt / "unmerged", "git", "commit", "-q", "-m", "two")
        tgt = wt / "merged" / "target"
        (tgt / "debug").mkdir(parents=True)
        (tgt / "CACHEDIR.TAG").write_text("Signature: 8a477f597d28d172789f06886806bc55")
        (tgt / "debug" / "x").write_bytes(b"0" * 4096)
        seed = wt / "_seed" / "target"
        (seed / "debug").mkdir(parents=True)
        (seed / "CACHEDIR.TAG").write_text("x")
        scratch = t / "home" / "scratch-old"
        scratch.mkdir(parents=True)
        (scratch / "f").write_text("f")
        (t / "home" / "notes").mkdir()
        for p in (wt, t / "home", m / ".git"):
            age(p)
        self.t, self.wt = t, wt

    def tearDown(self):
        self.tmp.cleanup()

    def scan(self, *extra):
        out = self.t / "out.json"
        with contextlib.redirect_stdout(io.StringIO()):
            leftovers.main([str(self.wt), "--children", str(self.t / "home"), "--no-gh", "--days", "5",
                            "--json", str(out), *extra])
        return {Path(i["path"]).name if i["kind"] != "target" else Path(i["path"]).parent.name + "/target": i
                for i in json.loads(out.read_text())["items"]}

    def test_verdicts(self):
        got = self.scan()
        self.assertEqual(got["merged"]["verdict"], "SAFE", got["merged"])
        self.assertTrue(got["merged"]["git"]["head_in_base"])
        self.assertEqual(got["unmerged"]["verdict"], "CHECK")
        self.assertEqual(got["merged/target"]["verdict"], "SAFE")
        self.assertEqual(got["_seed/target"]["verdict"], "KEEP")
        self.assertEqual(got["scratch-old"]["verdict"], "SAFE")
        self.assertEqual(got["notes"]["verdict"], "CHECK")

    def test_dirty_or_recent_is_check(self):
        (self.wt / "merged" / "a.txt").write_text("changed")
        age(self.wt / "merged")
        self.assertEqual(self.scan()["merged"]["verdict"], "CHECK")

    def test_an_untracked_file_is_check(self):
        (self.wt / "merged" / "out").mkdir()
        (self.wt / "merged" / "out" / "result.json").write_text("{}")
        age(self.wt / "merged")
        got = self.scan()["merged"]
        self.assertEqual(got["verdict"], "CHECK", got)
        self.assertIn("1 untracked", got["why"])

    def test_ignored_files_do_not_make_it_check(self):
        (self.wt / "merged" / "target" / "debug" / "y").write_bytes(b"1")
        age(self.wt / "merged")
        self.assertEqual(self.scan()["merged"]["verdict"], "SAFE")

    def test_a_main_checkout_is_never_safe(self):
        c = self.wt / "clone"
        sh(self.t, "git", "clone", "-q", str(self.t / "origin.git"), str(c))
        sh(c, "git", "checkout", "-q", "-b", "feature")   # merged (HEAD in origin/develop), not on develop
        age(c)
        got = self.scan()["clone"]
        self.assertTrue(got["git"]["head_in_base"])
        self.assertEqual(got["verdict"], "CHECK", got)
        self.assertIn("main repo checkout", got["why"])

    def test_a_stash_is_never_safe(self):
        m = self.wt / "merged"
        (m / "a.txt").write_text("stashed")
        sh(m, "git", "stash", "-q")
        age(m)
        got = self.scan()["merged"]
        self.assertEqual(got["verdict"], "CHECK", got)
        self.assertIn("stash", got["why"])

    def test_commits_on_no_remote_are_never_safe(self):
        m = self.wt / "merged"
        sh(m, "git", "commit", "-q", "--allow-empty", "-m", "local only")
        age(m)
        states = self.t / "prs.json"   # its PR merged (a squash, say), but this commit is on no remote
        states.write_text(json.dumps([{"headRefName": "merged-work", "state": "MERGED", "number": 9}]))
        got = self.scan("--pr-states", str(states))["merged"]
        self.assertEqual(got["git"]["pr_state"], "MERGED", got)
        self.assertEqual(got["verdict"], "CHECK", got)
        self.assertIn("1 commits on no remote", got["why"])

    def test_busy_is_keep(self):
        p = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"], cwd=str(self.wt / "merged"))
        try:
            time.sleep(0.5)
            got = self.scan()
        finally:
            p.kill()
            p.wait()
        if sys.platform == "win32":
            self.skipTest("cwd of other processes is not read on Windows")
        self.assertEqual(got["merged"]["verdict"], "KEEP", got["merged"])

    def test_a_file_held_open_is_keep(self):
        # The child's argv, environment and cwd name neither the worktree nor the file (the path comes on stdin);
        # only its open descriptor points there.
        held = self.wt / "merged" / "a.txt"
        code = ("import sys,time; f=open(sys.stdin.readline().strip()); "
                "sys.stdout.write('held\\n'); sys.stdout.flush(); time.sleep(30)")
        p = subprocess.Popen([sys.executable, "-c", code], cwd=str(self.t), stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, text=True)
        try:
            p.stdin.write(str(held) + "\n")
            p.stdin.flush()
            self.assertEqual(p.stdout.readline().strip(), "held")
            got = self.scan()
        finally:
            p.kill()
            p.wait()
        if sys.platform == "win32":
            self.skipTest("open files of other processes are not read on Windows")
        self.assertEqual(got["merged"]["verdict"], "KEEP", got["merged"])
        self.assertIn("running process", got["merged"]["why"])

    def test_never_deletes(self):
        before = sorted(str(p) for p in self.t.rglob("*"))
        self.scan()
        after = sorted(str(p) for p in self.t.rglob("*") if p.name != "out.json")
        self.assertEqual(before, after)

    def test_bytes_counted_once(self):
        items = [{"path": "/r", "kind": "repo", "verdict": "CHECK", "bytes": 10 * leftovers.GB, "bytes_own": 4 * leftovers.GB},
                 {"path": "/r/target", "parent": "/r", "kind": "target", "verdict": "SAFE", "bytes": 6 * leftovers.GB}]
        self.assertEqual(leftovers.reclaimable(items), {"SAFE": 6.0, "CHECK": 4.0, "KEEP": 0.0})
        items[0]["verdict"] = "SAFE"
        self.assertEqual(leftovers.reclaimable(items)["SAFE"], 10.0)


if __name__ == "__main__":
    unittest.main()
