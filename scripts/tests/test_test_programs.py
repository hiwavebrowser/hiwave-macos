#!/usr/bin/env python3
"""A test program that ends with exit code 0 before its result is red in every place that judges `cargo test`: the batch
gate, the full check, the hosted suites and Parity Gate (scripts/ci/test_programs.py says why).

Run: python3 scripts/tests/test_test_programs.py
"""
import os
import re
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "scripts/ci"), str(ROOT / "scripts/gate"), str(Path(__file__).resolve().parent)]
import flaky  # noqa: E402
import remote_suites  # noqa: E402
import runner  # noqa: E402
import smoke  # noqa: E402
from test_programs import cut_short  # noqa: E402


def result(passed, failed=0, ignored=0):
    return "\ntest result: %s. %d passed; %d failed; %d ignored; 0 measured; 3 filtered out; finished in 0.50s\n" % (
        "FAILED" if failed else "ok", passed, failed, ignored)


# What cargo prints for a crate whose lib tests hold one that calls std::process::exit(0); cargo's exit code is 0.
CUT = """     Running unittests src/lib.rs (target/debug/deps/x-51f8b6f0a9f1d2c3)

running 3 tests
test a ... ok
     Running tests/more.rs (target/debug/deps/more-0b1c2d3e4f5a6b7c)

running 2 tests
test b ... ok
test c ... ignored
""" + result(1, ignored=1) + """   Doc-tests x

running 0 tests
""" + result(0)
WHOLE = CUT.replace("test a ... ok\n", "test a ... ok\ntest d ... ok\ntest e ... ok\n" + result(3))
WHY = "src/lib.rs started 3 tests and ended without their result"


class Log(unittest.TestCase):
    def test_a_program_needs_a_result_for_the_tests_it_started(self):
        self.assertEqual(cut_short(CUT), [WHY])
        self.assertEqual(cut_short(WHOLE), [])
        self.assertEqual(cut_short(CUT.replace("     Running", "\x1b[1m\x1b[32m     Running\x1b[0m")), [WHY], "coloured")
        self.assertEqual(cut_short("running 3 tests\ntest a ... ok\n"), [WHY.replace("src/lib.rs", "the test program")],
                         "a test program run by its path, without cargo")
        self.assertEqual(cut_short("running 1 test\n" + result(0, failed=1)), [])

    def test_a_child_that_reports_does_not_stand_in_for_its_parent(self):
        child = "\nrunning 1 test\ntest d ... ok\n" + result(1)
        self.assertEqual(cut_short(CUT.replace("test a ... ok\n", child)), [WHY])
        self.assertEqual(cut_short(WHOLE.replace("test a ... ok\n", child + "test a ... ok\n")), [])

    def test_a_program_with_a_main_of_its_own_goes_by_its_exit_code(self):
        self.assertEqual(cut_short("     Running tests/macos_click_point.rs (target/debug/deps/m-1)\nclick at 3 4\n"), [])
        self.assertEqual(cut_short("     Running tests/media_host.rs (target/debug/deps/m-1)\ntest a ... ok\n\n"
                                   "test result: ok. 1 passed; 0 failed; 0 ignored\n"), [])


class Judges(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        (self.tmp / "logs").mkdir()
        (self.tmp / "bin").mkdir()

    def cargo(self, text, rc=0):
        """A `cargo` that prints this and ends with this exit code."""
        (self.tmp / "said").write_text(text)
        exe = self.tmp / "bin/cargo"
        exe.write_text("#!/bin/bash\ncat '%s'\nexit %d\n" % (self.tmp / "said", rc))
        exe.chmod(0o755)
        return str(exe)

    def test_the_batch_gate(self):
        store, said = types.SimpleNamespace(cargo=None, cargo_jobs=1, root=self.tmp, target=self.tmp), []
        ctx = runner.Ctx(types.SimpleNamespace(number=1, worktree=self.tmp), store, self.tmp)
        ctx.log = lambda msg, stamp=True: said.append(msg)
        ctx.sh = lambda name, cmd, timeout_s=0, env=None: smoke.subprocess.run(
            cmd[3:], stdout=open(self.tmp / "logs" / (name + ".log"), "w")).returncode
        for text, rc, want in ((WHOLE, 0, 0), (CUT, 0, 101), (CUT, 143, 143)):
            store.cargo = self.cargo(text, rc)
            self.assertEqual(ctx.cargo("css", "test -p x"), want)
            self.assertEqual(flaky.suite_failed(ctx, "css"), want == 101, "its passes are no count for a floor")
        self.assertEqual(said, ["RED css: " + WHY])

    def test_a_known_flake_does_not_excuse_the_tests_that_are_missing(self):
        failed = CUT.replace("test b ... ok", "test b ... FAILED").replace(result(1, ignored=1), result(0, 1, 1))
        notes = []
        ctx = types.SimpleNamespace(batch=types.SimpleNamespace(members=[]), dir=self.tmp, logtext=lambda n: failed, note=notes.append,
                                    cargo=lambda *a, **k: self.fail("rerun"))
        self.assertFalse(flaky.rerun(ctx, "css", "test -p x", known={"b": "FLK-B"}))
        self.assertEqual(notes, ["css: " + WHY])
        whole = "failures:\n    b\n" + result(0, 1, 1).lstrip() + "error: 1 target failed:\n"
        self.assertEqual(smoke.failed_tests(whole, cargo=True), ["b"])
        self.assertEqual(smoke.failed_tests(CUT.partition("     Running tests")[0] + whole, cargo=True), [])

    def test_the_full_check(self):
        log = self.tmp / "logs/test-x.log"
        for text, rc, want in ((WHOLE, 0, 0), (CUT, 0, 101), (CUT, 134, 134)):
            self.assertEqual(smoke.run([self.cargo(text, rc)], log, self.tmp, dict(os.environ), 60)[0], want)
        smoke.run([self.cargo(CUT)], log, self.tmp, dict(os.environ), 60)
        self.assertTrue(log.read_text().endswith("error: test failed: %s\n" % WHY))

    def test_the_hosted_suites(self):
        for text, want in ((WHOLE, "green"), (CUT, "RED")):
            (r,) = remote_suites.parse("##RS run 1 job x\n##RS os Linux crate x\n##RS filter \n##RS commit abc seed none\n"
                                       "##RS build rc=0 s=1\n%s##RS test rc=0 s=1\n" % text)
            self.assertEqual((remote_suites.verdict(r), r["short"]), (want, WHY if want == "RED" else ""))

    def test_every_suite_step_of_parity_gate(self):
        jobs, steps = yaml.safe_load((ROOT / ".github/workflows/parity.yml").read_text(encoding="utf-8"))["jobs"], []
        for name, job in jobs.items():
            steps += [(name, s["run"]) for s in job.get("steps", ()) if re.search(r"cargo test (?!.*--no-run)", s.get("run", ""))]
        self.assertGreaterEqual(len(steps), 5)
        env = {**os.environ, "RUNNER_TEMP": str(self.tmp), "GITHUB_STEP_SUMMARY": str(self.tmp / "summary"),
               "PATH": "%s:%s" % (self.tmp / "bin", os.environ["PATH"])}
        for name, script in steps:
            for text, rc in ((WHOLE, 0), (CUT, 1)):
                with self.subTest(job=name, whole=rc == 0):
                    self.cargo(text)
                    (self.tmp / "summary").write_text("")
                    r = subprocess.run(["bash", "-e", "-c", script], cwd=ROOT, env=env, capture_output=True, text=True)
                    self.assertEqual(r.returncode, rc, r.stdout[-600:] + r.stderr[-600:])
                    self.assertEqual(WHY in (self.tmp / "summary").read_text(), rc == 1)


if __name__ == "__main__":
    unittest.main()
