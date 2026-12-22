#!/usr/bin/env python3
"""scripts/ci/remote_suites.py must never report a pass that this run did not deliver.

GitHub is faked: `gh` answers from a table and the artifact download writes the logs a test gives it.
Pure Python standard library only (script-guards CI lane). Run: python3 scripts/tests/test_remote_suites.py
"""
import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ci"))
import remote_suites as rs  # noqa: E402

HEAD, RED, OTHER = "a" * 40, "b" * 40, "c" * 40
RUN = "777"


def log(*commits, run=RUN, job="rustkit-css", crate="rustkit-css", system="Linux"):
    """A job's log; each commit is (sha, failing test names)."""
    out = ["##RS run %s job %s" % (run, job), "##RS os %s crate %s" % (system, crate)]
    for sha, failing in commits:
        out += ["##RS commit %s seed none" % sha, "##RS build rc=0 s=1"]
        out += ["test %s ... FAILED" % n for n in failing]
        out += ["", "failures:", ""] + ["---- %s stdout ----\nboom\n" % n for n in failing] + ["failures:"] if failing else []
        out += ["test result: x. %d passed; %d failed; 0 ignored; 0 measured" % (3, len(failing)),
                "##RS test rc=%d s=1" % (101 if failing else 0)]
    return "\n".join(out) + "\n"


class RemoteSuites(unittest.TestCase):
    def run_main(self, argv, logs, conclusion="success", jobs=("rustkit-css",)):
        title = []

        def gh(*a, **_):
            text = " ".join(a)
            if a[:2] == ("run", "download"):
                return download(a)
            if a[:2] == ("workflow", "run"):
                f = dict(x.split("=", 1) for x in a if "=" in x)
                title.append("remote-suites %s sha=%s red=%s" % (f["tag"], f["sha"], f["red"]))
                return ""
            if a[:2] == ("run", "list"):
                return RUN
            if "/jobs" in text:
                return "\n".join(json.dumps([j, "completed", conclusion]) for j in jobs)
            if "/caches" in text:
                return ""
            if "display_title" in text:
                return title[0] if title else "remote-suites x sha=%s red=" % HEAD
            if "/commits/" in text:
                return RED if text.endswith("red-rev --jq .sha") else HEAD
            return "completed"

        def download(cmd):
            for job, body in logs.items():
                d = Path(cmd[cmd.index("-D") + 1]) / ("log-" + job)
                d.mkdir(parents=True, exist_ok=True)
                (d / "log.txt").write_text(body)
            return ""

        out = io.StringIO()
        folder = tempfile.TemporaryDirectory()  # the logs would otherwise stay in the system's temp folder
        self.addCleanup(folder.cleanup)
        if "--out" not in argv:
            argv = [*argv, "--out", folder.name]
        with mock.patch.object(rs, "gh", gh), mock.patch.object(rs.time, "sleep", lambda s: None), \
                mock.patch.object(sys, "argv", ["remote_suites.py", *argv]), contextlib.redirect_stdout(out):
            code = rs.main()
        return code, out.getvalue()

    def test_a_green_suite_passes(self):
        code, text = self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, []))})
        self.assertEqual(code, 0, text)

    def test_a_reused_out_folder_never_answers_for_a_lost_log(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(self.run_main(["b", "rustkit-css", "--out", d], {"rustkit-css": log((HEAD, []))})[0], 0)
            code, text = self.run_main(["b", "rustkit-css", "--out", d], {}, conclusion="cancelled")
        self.assertEqual(code, 2, text)
        self.assertNotIn("green", text)

    def test_a_log_of_another_run_job_or_commit_is_not_a_result(self):
        for what, body in (("commit", log((OTHER, []))), ("run", log((HEAD, []), run="666")),
                           ("job", log((HEAD, []), job="rustkit-dom")), ("empty", ""),
                           ("unnamed", log((HEAD, [])).split("\n", 1)[1])):
            code, text = self.run_main(["b", "rustkit-css"], {"rustkit-css": body})
            self.assertEqual(code, 2, (what, text))
            self.assertNotIn("green", text, what)

    def test_attach_checks_the_run_and_its_commit(self):
        self.assertEqual(self.run_main(["--attach", RUN], {"rustkit-css": log((HEAD, []))})[0], 0)
        self.assertEqual(self.run_main(["--attach", RUN], {"rustkit-css": log((OTHER, []))})[0], 2)

    def test_not_waiting_is_not_a_pass(self):
        code, _ = self.run_main(["b", "rustkit-css", "--no-wait"], {})
        self.assertEqual(code, 3)

    def test_a_used_up_api_quota_is_waited_out(self):
        slept, calls = [], []

        def run(cmd, **_):
            calls.append(cmd)
            if cmd[2] == "rate_limit":
                return subprocess.CompletedProcess(cmd, 0, "1000\n", "")
            limited = sum(c[2] != "rate_limit" for c in calls) <= 8  # more often than any retry count
            return subprocess.CompletedProcess(cmd, int(limited), "" if limited else "ok",
                                               "gh: API rate limit exceeded for user (HTTP 403)" if limited else "")

        with mock.patch.object(rs.subprocess, "run", run), mock.patch.object(rs.time, "sleep", slept.append), \
                mock.patch.object(rs.time, "time", lambda: 400.0), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(rs.gh("api", "x"), "ok")
        self.assertEqual(len(slept), 8)
        self.assertTrue(all(600 < s <= 1000 for s in slept), slept)

    def test_other_errors_still_end_the_call(self):
        def run(cmd, **_):
            return subprocess.CompletedProcess(cmd, 1, "", "gh: Not Found (HTTP 404)")

        with mock.patch.object(rs.subprocess, "run", run), contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as e:
                rs.gh("api", "x")
        self.assertEqual(e.exception.code, 2)

    def test_waiting_costs_one_call_per_poll_and_few_an_hour(self):
        self.assertLessEqual(3600 / rs.POLL_S, 40)

    def test_red_then_green(self):
        argv, job = ["b", "--red", "red-rev", "rustkit-css:t"], "rustkit-css-t"
        for commits, want in (([(RED, ["t"]), (HEAD, [])], 0), ([(RED, []), (HEAD, [])], 1),
                              ([(RED, ["t"]), (HEAD, ["t"])], 1), ([(HEAD, [])], 2), ([(OTHER, ["t"]), (HEAD, [])], 2)):
            code, text = self.run_main(argv, {job: log(*commits, job=job)}, jobs=(job,))
            self.assertEqual(code, want, text)

    def test_only_the_named_ubuntu_font_tests_are_set_aside(self):
        known = sorted(rs.UBUNTU_CANNOT_JUDGE["rustkit-layout"])[:2]
        job = "rustkit-layout"
        for failing, system, want in ((known, "Linux", 0), (known + ["mine"], "Linux", 1), (known, "macOS", 1)):
            code, text = self.run_main(["b", job], {job: log((HEAD, failing), job=job, crate=job, system=system)},
                                       jobs=(job,))
            self.assertEqual(code, want, text)


if __name__ == "__main__":
    unittest.main()
