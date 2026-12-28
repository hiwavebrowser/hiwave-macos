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
import time
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ci"))
import remote_suites as rs  # noqa: E402

HEAD, RED, OTHER = "a" * 40, "b" * 40, "c" * 40
RUN = "777"


def log(*commits, run=RUN, job="rustkit-css", crate="rustkit-css", system="Linux", filters="", ran=("t",)):
    """A job's log; each commit is (sha, failing test names)."""
    out = ["##RS run %s job %s" % (run, job), "##RS os %s crate %s" % (system, crate), "##RS filter " + filters]
    for sha, failing in commits:
        out += ["##RS commit %s seed none" % sha, "##RS build rc=0 s=1",
                "     Running unittests src/lib.rs (target/debug/deps/x-1)"]
        out += ["test %s ... FAILED" % n for n in failing] + ["test %s ... ok" % n for n in ran if n not in failing]
        out += ["", "failures:", ""] + ["---- %s stdout ----\nboom\n" % n for n in failing] + ["failures:"] if failing else []
        out += ["test result: x. %d passed; %d failed; 0 ignored; 0 measured" % (3, len(failing)),
                "##RS test rc=%d s=1" % (101 if failing else 0)]
    return "\n".join(out) + "\n"


class RemoteSuites(unittest.TestCase):
    def run_main(self, argv, logs, conclusion="success", jobs=("linux-0 all",), audits=((),), titles=(), started=0,
                 attempts=None, why="", ended=("completed",), before=(), queued=None):
        """`attempts`: the job conclusions of the run and of its rerun, one dict {job: conclusion} each. `queued`: the
        jobs [name, status, conclusion] of a queued run, by its id; one that waits for its machine if not given."""
        title, audits, ended, self.asked = [], list(audits), list(ended), []
        self.reruns = []
        self.dispatched, self.cancelled, self.slept, self.posted = [], [], [], {}
        if "--attach" not in argv and "--mac-reason" not in argv:
            argv = [*argv, "--mac-reason", "test"]

        def gh(*a, **_):
            text = " ".join(a)
            if a[:2] == ("run", "download"):
                return download(a)
            if a[:2] == ("workflow", "run"):
                f = dict(x.split("=", 1) for x in a if "=" in x)
                self.dispatched.append(f)
                title.append("remote-suites %s sha=%s red=%s" % (f["tag"], f["sha"], f["red"]))
                return ""
            if "/statuses?" in text:
                return "\n".join(json.dumps(x) for x in before)
            if "/statuses/" in text:
                f = dict(x.split("=", 1) for x in a if "=" in x)
                self.posted[f["context"], text.split("/statuses/")[1].split()[0]] = (f["state"], f["description"])
                return f["state"]
            if a[:2] == ("run", "cancel"):
                self.cancelled.append(a[2])
                return ""
            if a[:2] == ("run", "list") and "-s" in a:
                now = titles(len(self.slept)) if callable(titles) else titles
                return "\n".join(json.dumps(t) for t in now)
            if a[:2] == ("run", "list"):
                return RUN
            if "baseline-audit.yml/runs?status=queued" in text:
                now = time.time()
                return "\n".join(time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(now - 60 * m))
                                 for m in (audits.pop(0) if len(audits) > 1 else audits[0]))
            self.assertNotIn("actions/runs?status=queued", text, "that counts runs that only wait for a Mac")
            if "branches-where-head" in text:
                return "b\n"
            if "/jobs" in text and "|length" in text:
                return str(started)
            if "/jobs" in text and "/runs/%s/" % RUN not in text:
                self.asked.append(int(text.split("/runs/")[1].split("/")[0]))
                jobs_ = (queued or {}).get(self.asked[-1], [["linux-0 x", "queued", None]])
                return "\n".join(json.dumps(j) for j in (jobs_(len(self.slept)) if callable(jobs_) else jobs_))
            if "/jobs" in text:
                n = len(self.reruns)
                now = attempts[n] if attempts else dict.fromkeys(jobs, conclusion)
                return "\n".join(json.dumps([j, "completed", c, 100 * n + i]) for i, (j, c) in enumerate(now.items()))
            if "/annotations" in text:
                return why
            if "run_attempt" in text:
                return "%d %s" % (len(self.reruns) + 1, ended.pop(0) if len(ended) > 1 else ended[0])
            if "/caches" in text:
                return ""
            if "display_title" in text:
                return title[0] if title else "remote-suites x sha=%s red=" % HEAD
            if "/commits/" in text:
                return RED if text.endswith("red-rev --jq .sha") else HEAD
            return "completed"

        def download(cmd):
            for job, body in logs.items():
                d = Path(cmd[cmd.index("-D") + 1]) / ("log-mac-0" if "##RS os macOS" in body else "log-linux-0")
                d = d.with_name("log-linux-%s" % job[-4]) if rs.PART.search(job) else d  # a part has a job of its own
                d.mkdir(parents=True, exist_ok=True)
                (d / (job + ".txt")).write_text(body)
            for name in "log-judge", "log-verdict":  # what a run from before 2026-12-26 has beside its logs
                (Path(cmd[cmd.index("-D") + 1]) / name).mkdir(parents=True)
            return ""

        def rerun(cmd, **_):
            self.assertEqual(cmd[:3], ["gh", "run", "rerun"])
            self.assertIn("--failed", cmd)
            self.reruns.append(cmd[3])
            return subprocess.CompletedProcess(cmd, 0, "", "")

        out = io.StringIO()
        folder = tempfile.TemporaryDirectory()  # the logs would otherwise stay in the system's temp folder
        self.addCleanup(folder.cleanup)
        if "--out" not in argv:
            argv = [*argv, "--out", folder.name]
        with mock.patch.object(rs, "gh", gh), mock.patch.object(rs.time, "sleep", self.slept.append), \
                mock.patch.object(rs.subprocess, "run", rerun), \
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

    NOT_ACQUIRED = "The job was not acquired by Runner of type hosted even after multiple attempts\nDue to capacity"
    MAC, LINUX = "mac-0 rustkit-text", "linux-0 rustkit-css"

    def test_a_job_no_machine_took_is_started_again_once(self):
        argv = ["b", "rustkit-text", "rustkit-css"]
        both = {n: log((HEAD, []), job=n, crate=n, system=s) for n, s in (("rustkit-text", "macOS"), ("rustkit-css", "Linux"))}
        first, served = {self.MAC: "cancelled", self.LINUX: "success"}, {self.MAC: "success", self.LINUX: "success"}
        code, text = self.run_main(argv, both, attempts=[first, served], why=self.NOT_ACQUIRED)
        self.assertEqual((code, self.reruns), (0, [RUN]), text)
        self.assertIn("NO MACHINE for %s: GitHub had none free, no test ran. Started again, once." % self.MAC, text)
        # None the second time either: no pass, no failure, no third start; the other job's result still counts.
        css = {"rustkit-css": both["rustkit-css"]}
        code, text = self.run_main(argv, css, attempts=[first, first], why=self.NOT_ACQUIRED)
        self.assertEqual((code, self.reruns), (2, [RUN]), text)
        self.assertRegex(text, r"rustkit-text +NO MACHINE: it never started")
        self.assertRegex(text, r"rustkit-css +a{9} +green")
        for word in ("DID NOT RUN", "NO RESULT", "RED", "cancelled"):
            self.assertNotIn(word, text)
        code, text = self.run_main(["--attach", RUN], css, attempts=[first, first], why=self.NOT_ACQUIRED)
        self.assertEqual((code, self.reruns), (2, [RUN]), text)

    def test_a_rerun_waits_for_the_run_to_end(self):
        code, text = self.run_main(["b", "rustkit-text"], {"rustkit-text": log((HEAD, []), job="rustkit-text")},
                                   attempts=[{self.MAC: "cancelled"}, {self.MAC: "success"}], why=self.NOT_ACQUIRED,
                                   ended=("in_progress", "in_progress", "completed"))
        self.assertEqual((code, self.reruns), (0, [RUN]), text)
        self.assertGreaterEqual(self.slept.count(rs.POLL_S), 3)

    def test_a_job_stopped_by_hand_or_that_broke_is_not_started_again(self):
        for conclusion, why in (("cancelled", "The run was canceled by somebody."), ("failure", "exit code 1"),
                                ("cancelled", "")):
            code, text = self.run_main(["b", "rustkit-text"], {}, attempts=[{self.MAC: conclusion}], why=why)
            self.assertEqual((code, self.reruns), (2, []), text)
            self.assertNotIn("NO MACHINE", text)
            self.assertIn("DID NOT RUN", text)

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
            code, text = self.run_main(argv, {job: log(*commits, job=job, filters="t")})
            self.assertEqual(code, want, text)

    def test_every_filter_of_a_suite_must_run_and_with_red_must_fail(self):
        argv, job = ["b", "rustkit-css:t", "rustkit-css:u"], "rustkit-css-t+u"
        for ran, want in ((("t", "u"), 0), (("t",), 2)):
            code, text = self.run_main(argv, {job: log((HEAD, []), job=job, filters="t u", ran=ran)})
            self.assertEqual(code, want, text)
        for red, want in ((["t", "u"], 0), (["t"], 1)):
            body = log((RED, red), (HEAD, []), job=job, filters="t u", ran=("t", "u"))
            code, text = self.run_main([*argv, "--red", "red-rev"], {job: body})
            self.assertEqual(code, want, text)

    def test_a_requests_suites_share_one_job_a_system_and_a_full_engine_suite_has_its_own(self):
        p = rs.plan(["rustkit-css", "rustkit-net", "rustkit-engine:a", "rustkit-engine:b::c", "rustkit-css",
                     "rustkit-engine", "hiwave-app"])
        self.assertEqual([[s["id"] for s in j["suites"]] for j in p["linux"]],
                         [["rustkit-css", "rustkit-net", "rustkit-engine-a+b-c"], ["rustkit-engine.1of3"], ["rustkit-engine.2of3"], ["rustkit-engine.3of3"]])
        self.assertEqual([s["part"] for j in p["linux"][1:] for s in j["suites"]], ["1/3", "2/3", "3/3"])
        (alone,) = rs.plan(["rustkit-engine@mac"])["mac"]
        self.assertNotIn("part", alone["suites"][0])
        self.assertEqual(p["linux"][0]["suites"][2]["filter"], "a b::c")
        self.assertEqual([j["draws"] for j in p["linux"]], [True] * 4)
        self.assertEqual([[s["id"] for s in j["suites"]] for j in p["mac"]], [["hiwave-app"]])
        self.assertFalse(rs.plan(["rustkit-css"])["linux"][0]["draws"])

    def test_a_suite_whose_log_is_missing_is_no_result(self):
        code, text = self.run_main(["b", "rustkit-css", "rustkit-net"], {"rustkit-css": log((HEAD, []))})
        self.assertEqual(code, 2, text)
        self.assertIn("rustkit-net", text)
        code, text = self.run_main(["--attach", RUN], {"rustkit-css": log((HEAD, []))}, jobs=("linux-0", "linux-1"))
        self.assertEqual(code, 2, text)

    def test_nothing_starts_while_the_runners_are_behind(self):
        suites = [[n, "remote-suites c%d 01234567 k=ffffffff sha=%s red=" % (n, HEAD)] for n in range(11)]
        code, text = self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, []))},
                                   audits=((9, 5, 1), (1,)), titles=lambda waits: suites if waits < 2 else suites[:10])
        self.assertEqual((code, len(self.dispatched)), (0, 1), text)
        self.assertIn("waiting to start: PR checks are waiting for an ubuntu runner (2 queued for over 3 min)", text)
        self.assertIn("waiting to start: 11 suite runs wait for ubuntu (limit 10)", text)
        self.assertGreaterEqual(sum(s >= rs.POLL_S for s in self.slept), 2)

    def test_a_queued_run_whose_suites_have_ended_takes_no_room(self):
        done, cache = ["linux-0 x", "completed", "success"], ["seed-linux", "queued", None]
        failed = ["linux-1 x", "completed", "failure"]
        over, waits = [done, ["mac", "completed", "skipped"], cache], [done, ["linux-1 x", "queued", None], cache]
        many = [[n, "remote-suites c%d 01234567 k=ffffffff sha=%s red=" % (n, HEAD)] for n in range(11)]
        two = [[n, "remote-suites b 0123456%d k=ffffffff sha=%s red=" % (n, HEAD)] for n in (1, 2)]
        verdict = [done, failed, ["judge", "queued", None], ["VERDICT x", "queued", None]]  # until 2026-12-26
        for titles, what, jobs, held in (
                (many, "one has only its cache left", {4: over}, False), (many, "one has only the old verdict jobs left", {4: verdict}, False),
                (many, "one of its suites still waits", {4: waits}, True), (many, "it has no job yet", {4: []}, True),
                (two, "a branch's own, ended", {1: over}, False), (two, "a branch's own, not ended", {1: waits}, True)):
            code, text = self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, []))}, queued=jobs,
                                       titles=lambda n: titles if n < 1 else [])
            self.assertEqual((code, "waiting to start" in text), (0, held), (what, text))

    def test_queued_runs_are_asked_for_their_jobs_only_over_the_limit_and_not_at_every_poll(self):
        many = [[n, "remote-suites c%d 01234567 k=ffffffff sha=%s red=" % (n, HEAD)] for n in range(11)]
        self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, []))}, titles=many[:10])
        self.assertEqual(self.asked, [])
        self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, []))}, titles=lambda n: many if n < 4 else [])
        self.assertEqual(self.asked, list(range(11)))
        asked, ends = {}, [["linux-0 x", "completed", "success"]]
        with mock.patch.object(rs, "gh", lambda *a: json.dumps(ends[0])), mock.patch.object(rs.time, "time") as now:
            now.return_value, ends[0][1] = 1000, "in_progress"
            self.assertFalse(rs.suites_ended(5, asked))
            now.return_value, ends[0][1] = 1000 + rs.ASK_AGAIN_S, "completed"
            self.assertFalse(rs.suites_ended(5, asked))
            now.return_value += 1
            self.assertTrue(rs.suites_ended(5, asked))
            now.return_value, ends[0][1] = 9e9, "queued"
            self.assertTrue(rs.suites_ended(5, asked))

    def test_a_run_that_waits_for_a_mac_and_a_check_just_queued_hold_nothing_back(self):
        mac = [[n, "remote-suites c%d 01234567 k=ffffffff mac: why sha=%s red=" % (n, HEAD)] for n in range(20)]
        older = [[n, "remote-suites c%d 01234567 sha=%s red=" % (n, HEAD)] for n in range(20, 40)]  # no longer started
        code, text = self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, []))}, audits=((0, 1, 2),),
                                   titles=mac + older)
        self.assertEqual(code, 0, text)
        self.assertNotIn("waiting", text)

    def test_a_branch_has_at_most_two_queued_runs(self):
        other = [[n, "remote-suites b 0123456%d k=ffffffff sha=%s red=" % (n, HEAD)] for n in (1, 2)]
        code, text = self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, []))},
                                   titles=lambda waits: other if not waits else other[:1])
        self.assertEqual((code, self.cancelled), (0, []), text)
        self.assertIn("b has 2 runs queued", text)

    def test_a_new_run_cancels_only_the_branchs_own_older_queued_run_of_the_same_suites(self):
        self.run_main(["b", "rustkit-css", "--no-wait"], {})
        key = self.dispatched[0]["tag"].split(" k=")[1]
        t = "remote-suites %s 01234567 k=%s sha=" + OTHER + " red=%s"
        titles = [[1, t % ("b", key, "")], [2, t % ("b", "ffffffff", "")], [3, t % ("c", key, "")],
                  [4, t % ("b", key, RED)], [int(RUN), t % ("b", key, "")], [5, "remote-suites b 01234567"]]
        for argv, started, want in ((["b"], 0, ["1"]), (["b"], 1, []), ([HEAD], 0, ["1"]),
                                    (["develop"], 0, [])):
            code, _ = self.run_main([*argv, "rustkit-css", "--no-wait"], {}, titles=titles, started=started)
            self.assertEqual((code, self.cancelled), (3, want), (argv, started))

    def test_a_suite_on_macos_needs_a_reason(self):
        with contextlib.redirect_stderr(io.StringIO()) as err, self.assertRaises(SystemExit) as e:
            with mock.patch.object(sys, "argv", ["remote_suites.py", "b", "rustkit-css@mac"]):
                rs.main()
        self.assertEqual(e.exception.code, 2)
        self.assertIn("--mac-reason", err.getvalue())

    def test_only_the_listed_tests_are_set_aside_on_ubuntu(self):
        for job in ("rustkit-layout", "rustkit-engine"):
            known = sorted(t for t, always in rs.not_judged()[job].items() if always)[:2]
            for failing, system, want in ((known, "Linux", 0), (known + ["mine"], "Linux", 1), (known, "macOS", 1)):
                code, text = self.run_main(["b", job], {job: log((HEAD, failing), job=job, crate=job, system=system)})
                self.assertEqual(code, want, text)
            self.assertNotIn("LISTED BUT PASSED", text)
        # Another crate's test of the same name is not excused.
        code, text = self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, known))})
        self.assertEqual(code, 1, text)

    def test_a_media_test_that_found_no_decoder_is_set_aside_on_ubuntu_only(self):
        job, crate = "rustkit-engine-new_media", "rustkit-engine"
        said = ("\nthread 'new_media::plays' (7) panicked at crates/x/src/tests/new_media.rs:9:5:\n"
                "%s: canPlayType refuses video/mp4\n")
        for words, system, extra, want in (
                (rs.NO_DECODER, "Linux", [], 2), (rs.NO_DECODER, "macOS", [], 1),       # nothing judged; a real failure
                (rs.NO_DECODER, "Linux", ["new_media::other"], 1), ("the page said NO", "Linux", [], 1)):
            text = log((HEAD, ["new_media::plays", *extra]), job=job, crate=crate, system=system, filters="new_media")
            text = text.replace("---- new_media::plays stdout ----\nboom\n", "---- new_media::plays stdout ----\n" + said % words)
            code, out = self.run_main(["b", "rustkit-engine:new_media"], {job: text})
            self.assertEqual(code, want, (words, system, extra, out))
            aside = words == rs.NO_DECODER and system == "Linux"
            self.assertEqual("1 for want of a media decoder" in out, aside, out)
            self.assertEqual("FAILED new_media::plays" in out, not aside, out)
        # The words elsewhere in a test's output (a page that logs them), or from another thread, excuse nothing.
        for boom in (rs.NO_DECODER + ": x", (said % rs.NO_DECODER).replace("'new_media::plays'", "'helper'"),
                     (said % rs.NO_DECODER).replace("'new_media::plays'", "'<unnamed>'")):
            text = log((HEAD, ["new_media::plays"]), job=job, crate=crate, filters="new_media").replace("boom", boom)
            self.assertEqual(self.run_main(["b", "rustkit-engine:new_media"], {job: text})[0], 1, boom)

    def test_the_media_tests_and_the_script_use_the_same_words(self):
        rust = Path(__file__).resolve().parents[2] / "crates/rustkit-engine/src/tests/media_fetch_tests.rs"
        self.assertIn('const NO_DECODER: &str = "%s";' % rs.NO_DECODER, rust.read_text(encoding="utf-8"))

    def test_a_crash_beside_listed_failures_is_never_green(self):
        # R2 on #2252. A listed failure excuses only a run where every test program reported its result.
        job = "rustkit-layout"
        listed = log((HEAD, sorted(rs.not_judged()[job])[:2]), job=job, crate=job)
        self.assertEqual(self.run_main(["b", job], {job: listed})[0], 0)
        end, second = "##RS test rc=101", "     Running tests/b.rs (target/debug/deps/b-1)\n"
        for what, body in (
                ("a second program that ends without a result", listed.replace(end, second + "running 3 tests\n" + end)),
                ("cargo killed after the first program", listed.replace(end, "##RS test rc=137")),
                ("a doctest that does not build", listed.replace(end, "   Doc-tests rustkit_layout\nerror: x\n" + end)),
                ("a signal", listed.replace(end, second + "process didn't exit successfully: `b` (signal: 6)\n" + end)),
                ("a failure nobody named", listed.replace("; 2 failed;", "; 3 failed;"))):
            self.assertNotEqual(body, listed, what)
            code, text = self.run_main(["b", job], {job: body})
            self.assertEqual(code, 1, (what, text))

    def judged(self, logs, linux, red=""):
        """The one line for these logs and these requested jobs."""
        with tempfile.TemporaryDirectory() as d:
            for name, body in logs.items():
                (Path(d) / "log-linux-0").mkdir(exist_ok=True)
                (Path(d) / "log-linux-0" / (name + ".txt")).write_text(body)
            with contextlib.redirect_stdout(io.StringIO()):
                return rs.judge(d, linux, [], RUN, [c for c in (red, HEAD) if c])

    def test_the_line_says_green_only_when_every_suite_passed(self):
        css, js = "rustkit-css", "rustkit-js"
        both = rs.plan([css, js])["linux"]
        good = {n: log((HEAD, []), job=n, crate=n) for n in (css, js)}
        self.assertEqual(self.judged(good, both), "green rustkit-css, rustkit-js")
        body = good[js]
        broken = body[:body.index("##RS build")] + "error[E0599]: no method\n##RS build rc=101 s=1\n"
        for what, text, word in (
                ("does not compile (#2163)", broken, "compile error"),
                ("does not finish", body[:body.index("test result")], "timed out"),
                ("fails", log((HEAD, ["a", "b"]), job=js, crate=js), "2 failed"),
                ("crashes", body.replace("test rc=0", "test rc=101"), "failed"),
                ("another commit", body.replace(HEAD, OTHER), "no result"),
                ("another run", body.replace("##RS run ", "##RS run 1"), "no result"),
                ("no log", None, "no result")):
            logs = {css: good[css], **({js: text} if text else {})}
            got = self.judged(logs, both)
            self.assertEqual(got, ("NO RESULT" if word == "no result" else "RED") + " rustkit-js: " + word, what)
        self.assertEqual(self.judged({}, []), "NO RESULT nothing ran")
        # A failure is not hidden behind a suite that has no result.
        self.assertEqual(self.judged({js: log((HEAD, ["a"]), job=js, crate=js)}, both), "RED rustkit-css: no result; rustkit-js: 1 failed")

    @mock.patch.object(rs, "PARTS", 2)
    @mock.patch.object(rs, "not_judged", dict)  # these logs have none of the listed tests
    def test_a_suite_in_parts_is_one_suite_and_every_listed_test_ran_in_one_of_them(self):
        engine = "rustkit-engine"

        def part(k, lists=6, names=11, bad=(), commit=HEAD, run=RUN):  # each part passes 3 tests
            text = log((commit, list(bad)), job="%s.%dof2" % (engine, k), crate=engine, ran=("p%d" % k,), run=run)
            return text.replace("     Running", "##RS lists %s\n##RS names %s\n     Running" % (lists, names))

        crash = part(1)
        crash = crash[:crash.index("test result")] + "process didn't exit successfully: x %s(signal: 11, SIGSEGV)\n##RS test rc=101 s=1\n" % ("t " * 9999)
        jobs, status = rs.plan([engine])["linux"], ("hosted " + engine, HEAD)
        for what, one, two, code, word in (
                ("all ran", part(1), part(2), 0, "green"),
                ("one between the parts", part(1, 7), part(2, 7), 1, "the parts ran 6 tests, the list has 7"),
                ("one in both parts", part(1, 5), part(2, 5), 1, "the parts ran 6 tests, the list has 5"),
                ("two lists", part(1, 6), part(2, 7), 1, "the parts ran 6 tests, the list has 6 and 7"),
                ("no list", part(1), part(2).replace("##RS lists 6\n", ""), 1, "the parts ran 6 tests, the list has 6 and none"),
                ("two lists of one length", part(1), part(2, names=12), 1, "the parts had different lists of 6 tests"),
                ("one failed", part(1), part(2, 7, bad=["a"]), 1, "1 failed"),
                ("one crashed", crash, part(2), 1, "the parts ran 3 tests, the list has 6"),
                ("one does not end", part(1)[:part(1).index("test result")], part(2), 2, "timed out"),
                ("a part is lost", part(1), None, 2, None),
                ("a part is of another run", part(1), part(2, run="778"), 2, None),
                ("a part is of another commit", part(1), part(2, commit=OTHER), 2, None),
                ("the same part twice", part(1), part(1), 2, None)):
            logs = {"%s.%dof2" % (engine, n): t for n, t in ((1, one), (2, two)) if t}
            got, text = self.run_main(["b", engine], logs, jobs=("linux-1 a", "linux-2 b"))
            self.assertEqual(got, code, what + "\n" + text)
            self.assertEqual(self.posted, {status: ("success" if code == 0 else "failure", word)} if word else {}, what)
            self.assertEqual(self.judged(logs, jobs), "green " + engine if code == 0 else
                             "RED %s: %s" % (engine, word) if word else "NO RESULT %s: no result" % engine, what)
            self.assertLess(len(text), 9000, what)
            if what == "one crashed":
                self.assertIn("process didn't exit successfully", text)
                self.assertIn("SIGSEGV", text)
        self.assertEqual(self.run_main(["--attach", RUN], {engine + ".1of2": part(1)}, jobs=("linux-1", "linux-2"))[0], 2)

    @mock.patch.object(rs, "not_judged", dict)
    def test_a_test_that_skipped_itself_is_no_pass(self):
        crate = "rustkit-renderer"
        no_gpu, other = "SKIP: no GPU adapter", "SKIP: no cached EasyList/EasyPrivacy on this machine"

        def body(why, system="Linux", ran=("a", "b", "c"), job=crate, filters=""):
            text = log((HEAD, []), job=job, crate=crate, system=system, ran=ran, filters=filters)
            return text.replace("test result", "##RS skipped a %s\ntest result" % why)
        for system, why, code, said in (("Linux", no_gpu, 1, "1 tests found no GPU and skipped themselves"), ("macOS", no_gpu, 0, "green"),
                                        ("Linux", other, 0, "green"), ("Linux", "Skipping test: no engine (NoAdapter)", 1, "1 tests found no GPU and skipped themselves")):
            job = crate + ("@linux" if system == "Linux" else "")
            got, text = self.run_main(["b", job], {rs.item(job)[1]["id"]: body(why, system, job=rs.item(job)[1]["id"])},
                                      jobs=("linux-0 a" if system == "Linux" else "mac-0 a",))
            self.assertEqual(got, code, text)
            self.assertIn(": 2 passed, 0 failed", text)
            self.assertIn("SKIPPED THEMSELVES, not counted as passed: 1 tests: a (%s)" % why, text)
            self.assertEqual([v[1] for v in self.posted.values()], [said])
        # The only test of a filter skipped itself: nothing was judged.
        job = rs.item("rustkit-css:a")[1]["id"]
        text = log((HEAD, []), job=job, ran=("a",), filters="a").replace("test result", "##RS skipped a %s\ntest result" % other)
        self.assertEqual(self.run_main(["b", "rustkit-css:a"], {job: text})[0], 2)

    def test_the_workflow_logs_the_skips_and_no_other_output_of_passed_tests(self):
        lines = (Path(__file__).resolve().parents[2] / ".github/workflows/remote-suites.yml").read_text(encoding="utf-8").splitlines()
        at = next(i for i, l in enumerate(lines) if l.strip() == "SKIPS: >-")
        program = " ".join(l.strip() for l in lines[at + 1:at + 3])
        said = ("running 4 tests\ntest m::a ... ok\ntest m::b ... ok\ntest m::c ... FAILED\ntest m::d ... ok\n\nsuccesses:\n\n"
                "---- m::a stdout ----\nSKIPPED canvas_gpu: no GPU adapter\n\n---- m::b stdout ----\nlayout-skipped 4, chatter\n\n"
                "---- m::d stdout ----\nHIWAVE_GC_POLICY is set: skipped (x)\n\n\nsuccesses:\n    m::a\n    m::b\n    m::d\n\n"
                "failures:\n\n---- m::c stdout ----\nSKIP: said by a failed test\nboom\n\nfailures:\n    m::c\n\n"
                "test result: FAILED. 3 passed; 1 failed; 0 ignored\n")
        got = subprocess.run(["perl", "-ne", program], input=said, capture_output=True, text=True)
        self.assertEqual((got.returncode, got.stderr), (0, ""))
        self.assertEqual(got.stdout, "running 4 tests\ntest m::a ... ok\ntest m::b ... ok\ntest m::c ... FAILED\ntest m::d ... ok\n\n"
                         "##RS skipped m::a SKIPPED canvas_gpu: no GPU adapter\n##RS skipped m::d HIWAVE_GC_POLICY is set: skipped (x)\n"
                         + said[said.index("failures:"):])

    def workflow_step(self):
        """(the shell of the workflow's Run step, {the programs in its env})"""
        lines = (Path(__file__).resolve().parents[2] / ".github/workflows/remote-suites.yml").read_text(encoding="utf-8").splitlines()
        lines = lines[next(i for i, l in enumerate(lines) if l == "      - name: Run"):]

        def block(head):
            at = next(i for i, l in enumerate(lines) if l.strip() == head)
            deep = len(lines[at]) - len(lines[at].lstrip()) + 2
            end = next(i for i in range(at + 1, len(lines)) if lines[i].strip() and not lines[i].startswith(" " * deep))
            return [line[deep:] for line in lines[at + 1:end]]
        return "\n".join(block("run: |")), {name: " ".join(block(name + ": >-")) for name in ("GUARD", "SKIPS")}

    def test_a_suite_past_its_limit_is_stopped_and_names_the_tests_that_ran(self):
        shell, programs = self.workflow_step()
        self.assertIn("stop=$((SECONDS + 55 * 60))", shell)
        cargo = """#!/bin/bash
case "$*" in *--no-run*) exit 0;; *--list*) for t in a b c d e f g h i j k l; do echo "m::$t: test"; done;;
*) echo '     Running unittests src/lib.rs (x)'; echo 'test m::a ... ok'; echo 'test m::c ... FAILED'; [ -z "$SLOW" ] || echo "test m::d has been running for over 60 seconds"
   [ -z "$FLOOD" ] || yes chatter | head -200; [ -z "$DONE" ] || exit 0; sleep 60 & sleep 60;; esac"""
        two = {"TIME": "2", "SLOW": ""}
        full = "MemTotal: 16000000 kB\nMemAvailable: %d kB\nSwapTotal: 4000000 kB\nSwapFree: %d kB\n"
        for what, env, why, running in (
                ("its time is over", two, "timed out", "m::b m::d m::e"),
                ("a test cargo called slow comes first", dict(two, SLOW="1"), "timed out", "m::d"),
                ("the machine is full", {"TIME": "50", "MEM": full % (900000, 200000)}, "out of memory", "m::b m::d m::e"),
                ("the memory is full and the swap is not", dict(two, MEM=full % (900000, 3000000)), "timed out", "m::b m::d m::e"),
                ("a test writes without end", {"TIME": "50", "FLOOD": "1", "MEM": full % (9000000, 0)}, "too much output", "m::b m::d m::e"),
                ("it ends by itself", {"TIME": "50", "DONE": "1", "MEM": full % (9000000, 0)}, None, None)):
            with tempfile.TemporaryDirectory() as d:
                for name, text in (("git", "#!/bin/bash"), ("nproc", "#!/bin/bash\necho 3"), ("cargo", cargo)):
                    (Path(d) / name).write_text(text + "\n")
                    (Path(d) / name).chmod(0o755)
                (Path(d) / "mem").write_text(env.get("MEM", ""))
                job = {"id": "x", "suites": [{"id": "rustkit-css", "crate": "rustkit-css", "args": "", "filter": "", "part": None}]}
                got = subprocess.run(
                    ["bash", "-eo", "pipefail", "-c", shell.replace("55 * 60", env["TIME"])], cwd=d, capture_output=True, text=True, timeout=30,
                    env={"PATH": d + ":/usr/bin:/bin:/usr/sbin:/opt/homebrew/bin", "RUNNER_TEMP": d, "JOB": json.dumps(job), "RED": "", "SHA": HEAD, "OLD": "200001010000",
                         "GITHUB_RUN_ID": RUN, "RUNNER_OS": "Linux", "GITHUB_STEP_SUMMARY": "/dev/null", "MEMINFO": d + "/mem",
                         "SLOW": env.get("SLOW", ""), "FLOOD": env.get("FLOOD", ""), "DONE": env.get("DONE", ""),
                         **programs, "GUARD": programs["GUARD"].replace("3e8", "1000")})
                self.assertEqual(got.returncode, 0, got.stderr)
                code, text = self.run_main(["b", "rustkit-css"], {"rustkit-css": (Path(d) / "out" / "rustkit-css.txt").read_text()})
                self.assertEqual("##RS memory and swap least" in got.stdout, "MEM" in env, what)
            if why:
                self.assertEqual(self.posted, {("hosted rustkit-css", HEAD): ("failure", "%s; running then: %s" % (why, running))}, what + text)
                self.assertEqual(code, 2, text)
                self.assertIn("    FAILED m::c\n    STOPPED, %s; running then: %s\n" % (why, running), text)
            else:
                self.assertNotIn("STOPPED", text)

    def test_the_workflow_gives_each_listed_name_to_one_part(self):
        workflow = (Path(__file__).resolve().parents[2] / ".github/workflows/remote-suites.yml").read_text(encoding="utf-8")
        (names,) = [l for l in workflow.splitlines() if l.strip().startswith("read -ra filter <<<") and "/list" in l]
        count = "\n".join(l.partition(" | tee")[0] for l in workflow.splitlines() if 'echo "##RS lists' in l or 'echo "##RS names' in l)
        with tempfile.TemporaryDirectory() as d:
            # web_storage.rs has a test with two #[test] lines: the program lists it twice, and runs it twice when asked once.
            (Path(d) / "list").write_text("a: test\nb::c: test\nb::c: test\nd: test\ne: test\n\n5 tests, 0 benchmarks\n")
            sums = set()
            for part, want in (("1/2", "a d"), ("2/2", "b::c e"), ("2/3", "b::c")):
                got = subprocess.run(["bash", "-c", '%s\n%s\necho "${filter[*]}"' % (count, names)], capture_output=True, text=True,
                                     env={"PATH": "/usr/bin:/bin", "RUNNER_TEMP": d, "PART": part})
                self.assertRegex(got.stdout, r"\A##RS lists 5\n##RS names \d+\n%s\n\Z" % want, got.stderr)
                sums.add(got.stdout.splitlines()[1])
            self.assertEqual(len(sums), 1)

    def test_the_line_knows_the_list_the_filters_and_the_red_proof(self):
        crate = "rustkit-layout"
        listed = sorted(rs.not_judged()[crate])[:2]
        jobs = rs.plan([crate])["linux"]
        self.assertEqual(self.judged({crate: log((HEAD, listed), job=crate, crate=crate)}, jobs),
                         "green rustkit-layout (2 known Linux failures not judged, 13 listed tests did not run)")
        self.assertEqual(self.judged({crate: log((HEAD, listed + ["mine"]), job=crate, crate=crate)}, jobs),
                         "RED rustkit-layout: 1 failed (2 known Linux failures not judged, 13 listed tests did not run)")
        jobs = rs.plan([crate + ":mine"])["linux"]
        job = jobs[0]["suites"][0]["id"]
        one = lambda *c, ran=("mine",): {job: log(*c, job=job, crate=crate, filters="mine", ran=ran)}  # noqa: E731
        self.assertEqual(self.judged(one((HEAD, []), ran=("other",)), jobs), "NO RESULT %s: no test judged" % job)
        two = rs.plan([crate + ":mine", crate + ":other"])["linux"]
        name = two[0]["suites"][0]["id"]
        text = log((HEAD, []), job=name, crate=crate, filters="mine", ran=("mine",))
        self.assertEqual(self.judged({name: text}, two), "RED %s: ran other tests than asked" % name)
        self.assertEqual(self.judged(one((RED, ["mine"]), (HEAD, [])), jobs, RED), "green " + job)
        self.assertEqual(self.judged(one((RED, []), (HEAD, [])), jobs, RED),
                         "RED %s: red-then-green not proven" % job)

    def test_the_line_has_room_for_every_suite(self):
        crates = ["rustkit-" + c for c in ("layout", "engine", "renderer", "bindings")]
        with mock.patch.object(rs, "not_judged", lambda: {c: {"m::a": True, "m::b": True} for c in crates}):
            for n, bad, want in (
                    (4, ["mine"], "RED (8 listed tests not judged) " + "; ".join("%s: 1 failed" % c for c in crates)),
                    (4, [], "green (8 listed tests not judged) " + ", ".join(crates)),
                    (1, ["mine"], "RED rustkit-layout: 1 failed (1 known Linux failure not judged, 1 listed test did not run)")):
                logs = {c: log((HEAD, ["m::a"] + bad), job=c, crate=c) for c in crates[:n]}
                jobs = [{"suites": [{"id": c, "filter": ""} for c in crates[:n]]}]
                self.assertEqual(self.judged(logs, jobs), want)

    def test_the_workflow_has_no_job_that_waits_only_to_say_the_verdict(self):
        text = (Path(__file__).resolve().parents[2] / ".github/workflows/remote-suites.yml").read_text(encoding="utf-8")
        jobs = [l.strip(" :") for l in text[text.index("\njobs:\n") + 7:].splitlines() if l[:2] == "  " and l[2:3].isalpha()]
        self.assertEqual(jobs, ["linux", "mac", "seed-linux", "seed-mac"])
        self.assertNotIn("needs:", text)

    def test_the_verdict_jobs_of_an_older_run_are_no_suites_of_it(self):
        jobs = {"linux-0 rustkit-css": "success", "judge": "success", "VERDICT x": "failure"}
        code, text = self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, []))}, attempts=[jobs])
        self.assertEqual((code, self.reruns), (0, []), text)

    def test_each_suites_verdict_is_posted_on_the_commit_it_is_about(self):
        css, js, text_ = "rustkit-css", "rustkit-js", "rustkit-text"
        logs = {css: log((HEAD, []), job=css, crate=css), js: log((HEAD, ["a"]), job=js, crate=js)}
        code, text = self.run_main(["b", css, js, text_], logs)
        self.assertEqual(code, 2, text)
        # The third log is lost, by the job or on the way here: nobody judged that suite, so nothing is said of it.
        self.assertEqual(self.posted, {("hosted " + css, HEAD): ("success", "green"), ("hosted " + js, HEAD): ("failure", "1 failed")})
        for cut, said in (("##RS build", {}), ("test result", {("hosted " + css, HEAD): ("failure", "timed out")})):
            body = logs[css]
            self.assertEqual(self.run_main(["b", css], {css: body[:body.index(cut)]})[0], 2)
            self.assertEqual(self.posted, said)

    def test_a_verdict_says_how_many_listed_tests_failed_or_did_not_run(self):
        crate, a, b = "rustkit-layout", "m::a", "m::b"
        whole = log((HEAD, [a, b]), job=crate, crate=crate)
        ignored = whole.replace("test m::b ... FAILED", "test m::b ... ignored, why").replace("2 failed; 0 ignored", "1 failed; 1 ignored")
        itself = log((HEAD, [a]), job=crate, crate=crate, ran=("t", b)).replace("##RS test", "##RS skipped m::b no font\n##RS test")
        one, none = "1 known Linux failure not judged", "1 listed test did not run"
        for what, text, said in (
                ("both failed", whole, "green; 2 known Linux failures not judged"),
                ("one passed", log((HEAD, [a]), job=crate, crate=crate, ran=("t", b)), "green; " + one),
                ("both passed", log((HEAD, []), job=crate, crate=crate, ran=("t", a, b)), "green"),
                ("one is not there", log((HEAD, [a]), job=crate, crate=crate), "green; %s, %s" % (one, none)),
                ("one is ignored", ignored, "green; %s, %s" % (one, none)),
                ("one skipped itself", itself, "green; %s, %s" % (one, none)),
                ("neither is there", log((HEAD, []), job=crate, crate=crate), "green; 2 listed tests did not run"),
                ("another failed too", log((HEAD, [a, b, "c"]), job=crate, crate=crate), "1 failed; 2 known Linux failures not judged"),
                ("only what the filter asks for", log((HEAD, []), job=crate, crate=crate, filters="t"), "green"),
                ("macOS has no list", log((HEAD, []), job=crate, crate=crate, system="macOS"), "green")):
            with mock.patch.object(rs, "not_judged", lambda: {crate: {a: True, b: False}}):
                self.run_main(["b", crate], {crate: text})
            self.assertEqual([d for _, d in self.posted.values()], [said], what)

    def test_a_status_names_the_tests_and_the_system(self):
        name = lambda f="", system="Linux": rs.status_name(log((HEAD, []), filters=f, system=system))  # noqa: E731
        self.assertEqual([name(), name("mac"), name("", "macOS"), name("b a"), name("a b")],
                         ["hosted rustkit-css", "hosted rustkit-css: mac", "hosted rustkit-css on macOS",
                          "hosted rustkit-css: a b", "hosted rustkit-css: a b"])
        long = [name("a" * 250 + x) for x in "cd"]
        self.assertEqual((len(set(long)), max(map(len, long))), (2, 200))
        ids = [s["id"] for jobs in rs.plan(["rustkit-css@mac", "rustkit-css:mac"]).values() for j in jobs for s in j["suites"]]
        self.assertEqual(len(set(ids)), 2)

    def test_a_lost_log_is_noticed_when_the_suites_asked_for_are_not_known(self):
        named = "remote-suites x sha=%s red=" % HEAD
        for logs, jobs in (({}, 1), ({"rustkit-css": log((HEAD, []))}, 2)):
            code, text = self.run_main(["--attach", RUN], logs, jobs=["linux-%d x" % i for i in range(jobs)], titles=(named,))
            self.assertEqual(code, 2, text)
            self.assertIn("a log is missing", text)

    def test_an_older_run_read_late_replaces_no_newer_verdict(self):
        url = "https://github.com/x/actions/runs/%d"
        for run, posted in ((int(RUN) + 1, 0), (int(RUN) - 1, 1)):
            self.run_main(["b", "rustkit-css"], {"rustkit-css": log((HEAD, []))},
                          before=[["other", url % 999], ["hosted rustkit-css", url % run]])
            self.assertEqual(len(self.posted), posted)

    def test_long_filters_that_begin_alike_have_names_of_their_own(self):
        one, two = (rs.plan(["rustkit-css:" + "a" * 100, "rustkit-css:" + "b" * 30 + x])["linux"][0]["suites"][0]["id"]
                    for x in "cd")
        self.assertNotEqual(one, two)
        self.assertLessEqual(max(len(one), len(two)), 120)

    def test_a_red_proof_posts_nothing_red(self):
        # Red on purpose: nothing on that commit, and on the other only what is true of it, proven or not.
        for old in (["mine"], []):
            job = "rustkit-css-mine"
            self.run_main(["b", "rustkit-css:mine", "--red", "red-rev"],
                          {job: log((RED, old), (HEAD, []), job=job, filters="mine", ran=("mine",))})
            self.assertEqual(self.posted, {("hosted rustkit-css: mine", HEAD): ("success", "green")})

    def test_a_call_that_judged_no_test_or_got_no_machine_posts_nothing(self):
        job = "rustkit-css-mine"
        code, text = self.run_main(["b", "rustkit-css:mine"], {job: log((HEAD, []), job=job, filters="mine", ran=("other",))})
        self.assertEqual((code, self.posted), (2, {}), text)
        jobs = {self.MAC: "cancelled"}
        code, text = self.run_main(["b", "rustkit-text"], {}, attempts=[jobs, jobs], why=self.NOT_ACQUIRED)
        self.assertEqual((code, self.posted), (2, {}), text)

    def test_a_filter_whose_tests_were_not_judged_is_no_result(self):
        crate, test = "rustkit-layout", sorted(rs.not_judged()["rustkit-layout"])[0]
        for filters, ran in ((test, ()), (test + " mine", ("mine",))):
            argv = ["b", *("%s:%s" % (crate, f) for f in filters.split())]
            job = rs.plan(argv[1:])["linux"][0]["suites"][0]["id"]
            code, text = self.run_main(argv, {job: log((HEAD, [test]), job=job, crate=crate, filters=filters, ran=ran)})
            self.assertEqual(code, 2, text)
            self.assertIn("NO RESULT: no test ran, or none ubuntu can judge, for " + test, text)

    def test_a_listed_test_that_passes_is_named_so_the_list_shrinks(self):
        job, tests = "rustkit-layout", rs.not_judged()["rustkit-layout"]
        steady, flaky = (next(t for t, always in tests.items() if always is want) for want in (True, False))
        for system, named in (("Linux", True), ("macOS", False)):
            code, text = self.run_main(["b", job], {job: log((HEAD, []), job=job, crate=job, system=system,
                                                             ran=("t", steady, flaky))})
            self.assertEqual(code, 0, text)
            self.assertEqual("ubuntu_not_judged.txt: %s\n" % steady in text, named, text)

    def test_the_list_is_well_formed(self):
        lines = [line.split() for line in rs.NOT_JUDGED.read_text().splitlines() if line and not line.startswith("#")]
        self.assertTrue(all(len(w) == 2 or (len(w) == 3 and w[2] == "sometimes") for w in lines), lines)
        self.assertEqual(len({tuple(w[:2]) for w in lines}), len(lines), "a test is listed twice")


if __name__ == "__main__":
    unittest.main()
