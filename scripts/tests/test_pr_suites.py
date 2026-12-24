#!/usr/bin/env python3
"""scripts/ci/pr_suites.py: `pr-suites` is green only when every suite it chose ran and passed at this head.

Pure Python standard library only (script-guards CI lane). Run: python3 scripts/tests/test_pr_suites.py
"""
import contextlib
import io
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "scripts" / "ci"), str(ROOT / "scripts" / "tests")]
import pr_suites as ps  # noqa: E402
from test_remote_suites import log  # noqa: E402

HEAD, OLD = "a" * 40, "b" * 40
ENGINE = ["rustkit-engine", "hiwave-app", "hiwave-mcp", "hiwave-smoke", "parity-capture"]


def select(crates, edited, tested=None, engine=("indexeddb_profile",)):
    p = {"suites": [{"crate": c} for c in crates], "edited": edited}
    return ps.select(p, set(crates) - {"hiwave-smoke"} if tested is None else tested, list(engine))


def crates(jobs):
    return [s["crate"] for j in jobs for s in j["suites"]]


class Choice(unittest.TestCase):
    def test_an_engine_change(self):
        s = select(ENGINE, ["rustkit-engine"])
        self.assertEqual(crates(s["linux"]), ["hiwave-mcp", "parity-capture"] + ["rustkit-engine"] * (1 + ps.rs.PARTS))
        self.assertEqual((s["aftermath"], s["later"], s["testless"]), ([], ["hiwave-app"], []))
        self.assertIn("--test indexeddb_profile", s["linux"][0]["suites"][-1]["args"])

    def test_a_mac_only_crate_is_left_to_aftermath_and_never_asked_of_a_hosted_machine(self):
        for edited in ["rustkit-engine"], ["rustkit-engine", "hiwave-app"], ["hiwave-app", "rustkit-viewhost"]:
            s = select(ENGINE + ["rustkit-viewhost"], edited)
            self.assertEqual((s["aftermath"], s["later"]), (sorted(set(edited) & ps.MAC_ONLY), sorted(ps.MAC_ONLY - set(edited))))
            self.assertNotIn("mac", s)
            self.assertFalse(ps.MAC_ONLY & set(crates(s["linux"])))
            self.assertFalse([x for j in s["linux"] for x in j["suites"] if x["id"].endswith("@mac")])

    def test_text_and_media_run_on_linux_and_their_mac_half_is_named(self):
        both = ["rustkit-media", "rustkit-text"]
        for edited, here, part in (["rustkit-css"], [], both), (["rustkit-text"], ["rustkit-text"], ["rustkit-media"]):
            s = select(both + ["rustkit-css"], edited, engine=())
            self.assertEqual((sorted(crates(s["linux"])), s["aftermath_part"], s["part"]), (["rustkit-css"] + both, here, part))

    def test_an_edited_crate_without_a_test_is_named(self):
        s = select(["hiwave-smoke"], ["hiwave-smoke"])
        self.assertEqual((s["linux"], s["aftermath"], s["testless"]), ([], [], ["hiwave-smoke"]))

    def test_every_crate_is_in_one_job_or_named(self):
        many = ["c%02d" % i for i in range(45)] + ENGINE + ["rustkit-viewhost"]
        s = select(many, ["c00"])
        got = [c for c in crates(s["linux"]) if c != "rustkit-engine"]
        self.assertEqual(sorted(got + s["later"]), sorted(set(many) - {"rustkit-engine", "hiwave-smoke"}))
        self.assertLessEqual(max(len(j["suites"]) for j in s["linux"]), ps.JOB_CRATES + 1)
        for key in "id", "log":
            names = [j[key] for j in s["linux"]]
            self.assertEqual(len(names), len(set(names)))

    def test_window_tests_are_not_asked_of_ubuntu(self):
        names = ps.engine_tests(ROOT / "crates" / "rustkit-engine")
        self.assertIn("indexeddb_profile", names)
        self.assertFalse([n for n in names if n.startswith("macos_")])

    def test_only_one_test_program_of_css_census_is_left_out(self):
        there = {f.stem for f in (ROOT / "trench/devtools/tools/css_census/tests").glob("*.rs")} - {"node_tools"}
        self.assertEqual(set(re.findall(r"--test (\S+)", ps.rs.ARGS["css-census"])), there)


def review(line, who="COLLABORATOR", state="COMMENTED", kind="User"):
    return {"body": line + "\nmore", "author_association": who, "state": state, "user": {"type": kind}}


class Asked(unittest.TestCase):
    def test_only_a_pass_at_this_head(self):
        good = review("R2 PASS @ " + HEAD)
        self.assertTrue(ps.passed_review([good], HEAD))
        for other in ([], [review("R2 PASS @ " + OLD)], [review("R1 CLEAR @ " + HEAD)], [good, review("R2 FAIL @ " + HEAD)],
                      [review("R2 PASS @ " + HEAD, who="NONE")], [review("R2 PASS @ " + HEAD, state="DISMISSED")],
                      [review("R2 PASS @ " + HEAD, kind="Bot")], [review("see below\nR2 PASS @ " + HEAD)]):
            self.assertFalse(ps.passed_review(other, HEAD), other)

    def test_a_strangers_and_a_cursor_review_start_nothing(self):
        line = "R2 PASS @ " + HEAD
        for who in "NONE", "CONTRIBUTOR", "FIRST_TIME_CONTRIBUTOR", "FIRST_TIMER", "MANNEQUIN", "":
            self.assertFalse(ps.passed_review([review(line, who=who)], HEAD), who)
        marked = review(line)
        marked["body"] += "\n<!-- CURSOR_AUTOMATION_ID: 1 -->"
        self.assertFalse(ps.passed_review([marked], HEAD))
        self.assertFalse(ps.passed_review([dict(review(line), user=None)], HEAD))
        # Nor can a stranger's FAIL stop what a reviewer of ours passed.
        self.assertTrue(ps.passed_review([review(line), review("R2 FAIL @ " + HEAD, who="NONE")], HEAD))

    def test_a_fork_starts_nothing(self):
        self.assertEqual(self.choose([], repo="stranger/hiwave-macos"), {"go": "false"})
        self.assertEqual(self.choose([])["go"], "true")

    def choose(self, checks, attempt="1", repo=ps.rs.REPO):
        out = tempfile.NamedTemporaryFile("r", suffix=".out")
        env = {"HEAD_REPO": repo, "HEAD_SHA": HEAD, "PR": "1", "GITHUB_RUN_ATTEMPT": attempt, "TREE": "/t", "BASE_SHA": OLD, "GITHUB_OUTPUT": out.name}
        plan = {"linux": [], "aftermath": [], "aftermath_part": [], "edited": [], "later": [], "part": [], "testless": [], "window": [], "node": False}
        with mock.patch.dict(ps.os.environ, env), mock.patch.object(ps, "read_plan", return_value=plan), mock.patch.object(
                ps, "pages", side_effect=lambda p, key="": checks if "check-runs" in p else [review("R2 PASS @ " + HEAD)]), \
                contextlib.redirect_stdout(io.StringIO()):
            ps.choose()
        return dict(line.split("=", 1) for line in Path(out.name).read_text().splitlines())

    def test_a_judged_head_repeats_its_result_and_a_rerun_does_not(self):
        def check(conclusion, at, app="github-actions"):
            return {"app": {"slug": app}, "name": "pr-suites", "conclusion": conclusion, "started_at": at, "html_url": "u"}
        self.assertIn('"before": "failure"', self.choose([check("success", "1"), check("failure", "2")])["plan"])
        self.assertNotIn("before", self.choose([check("failure", "2")], attempt="2")["plan"])
        for none in "cancelled", "skipped", None:
            self.assertNotIn("before", self.choose([check(none, "1")])["plan"])
        self.assertNotIn("before", self.choose([check("success", "1", app="other")])["plan"])


class Verdict(unittest.TestCase):
    PLAN = {"edited": ["rustkit-css"], "aftermath": [], "aftermath_part": [], "later": ["hiwave-app"], "part": [], "testless": [], "window": [], "node": False}

    def verdict(self, logs, crates_=("rustkit-css",), **plan):
        jobs = ps.rs.plan([c + "@linux" for c in crates_])["linux"]
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()):
            for i, text in enumerate(logs):
                (Path(d) / ("log-%d" % i)).mkdir()
                (Path(d) / ("log-%d" % i) / "x.txt").write_text(text)
            return ps.verdict(d, dict(self.PLAN, **plan), jobs, "777", HEAD)

    def one(self, *failing, crate="rustkit-css", head=HEAD, run="777", ran=("t",)):
        return log((head, failing), job=crate + "@linux", crate=crate, run=run, ran=ran)

    def test_green_needs_every_suite_of_this_run_at_this_head(self):
        self.assertTrue(self.verdict([self.one()])[0])
        both = ("rustkit-css", "rustkit-dom")
        self.assertTrue(self.verdict([self.one(), self.one(crate="rustkit-dom")], both)[0])
        for logs in ([], [self.one()], [self.one(), self.one("t", crate="rustkit-dom")],
                     [self.one(), self.one(crate="rustkit-dom", head=OLD)], [self.one(), self.one(crate="rustkit-dom", run="1")],
                     [self.one(), self.one(crate="rustkit-dom").split("##RS test")[0]]):
            self.assertFalse(self.verdict(logs, both)[0], logs)

    def test_no_suite_needed_is_green_and_says_so(self):
        ok, line, more = self.verdict([], (), later=[], testless=["hiwave-smoke"])
        self.assertEqual((ok, line, more), (True, "green: no suite needed", ["No test in hiwave-smoke."]))

    def test_the_line_names_what_runs_on_aftermath_and_the_linux_suites_alone_give_the_colour(self):
        app = " | hiwave-app: runs on aftermath, not here"
        self.assertEqual(self.verdict([], (), aftermath=["hiwave-app"], later=[])[:2], (True, "green: no suite needed here" + app))
        for logs, green in ([self.one()], True), ([self.one("t")], False), ([], False):
            ok, line, _ = self.verdict(logs, aftermath=["hiwave-app"], later=[])
            self.assertEqual((ok, line.startswith("green ")), (green, green), line)
            self.assertTrue(line.endswith(app), line)
        self.assertTrue(self.verdict([], aftermath=["hiwave-app"])[1].startswith("NO RESULT rustkit-css@linux"))  # a lost machine is no pass
        self.assertTrue(self.verdict([self.one()], aftermath=["hiwave-app", "rustkit-viewhost"], aftermath_part=["rustkit-text"])[1].endswith(
            " | hiwave-app, rustkit-viewhost, rustkit-text's macOS-only tests: run on aftermath, not here"))
        self.assertNotIn("aftermath", self.verdict([self.one()])[1])

    def test_an_earlier_result_is_repeated(self):
        self.assertTrue(ps.verdict("", {"before": "success", "url": "u"}, [], "777", HEAD)[0])
        self.assertFalse(ps.verdict("", {"before": "failure", "url": "u"}, [], "777", HEAD)[0])

    def test_what_linux_cannot_judge_is_counted_and_named_for_the_crates_of_the_pr(self):
        with mock.patch.object(ps.rs, "not_judged", return_value={"rustkit-css": {"font": True}, "rustkit-dom": {"other": True}}):
            ok, line, more = self.verdict([self.one("font", ran=("t", "font")), self.one("other", crate="rustkit-dom", ran=("t", "other"))],
                                          ("rustkit-css", "rustkit-dom"))
        self.assertTrue(ok, line)
        self.assertIn("2 tests not judged on Linux", line)
        self.assertIn("- rustkit-css (1): font", more)
        self.assertFalse([m for m in more if "other" in m])


class Reuse(unittest.TestCase):
    """A suite somebody ran at this head already is taken from that run's own logs, and only when it is the same one."""
    ASKED = [{"id": "rustkit-css@linux", "crate": "rustkit-css", "args": ""}]

    def folder(self, *texts):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        for i, text in enumerate(texts):
            (Path(d.name) / ("log-%d" % i)).mkdir()
            (Path(d.name) / ("log-%d" % i) / "x.txt").write_text(text)
        return d.name

    def text(self, *failing, head=HEAD, args="", **more):
        return log((head, failing), **more).replace("seed none\n", "seed none\n##RS args %s\n" % args)

    def test_only_the_same_suite_whole_and_at_this_head(self):
        self.assertEqual(ps.green_in(self.folder(self.text()), 777, HEAD, self.ASKED), {"rustkit-css@linux": []})
        self.assertEqual(ps.green_in(self.folder(self.text("t")), 777, HEAD, self.ASKED), {"rustkit-css@linux": None})
        for other in (self.text(head=OLD), self.text(filters="one"), self.text(crate="rustkit-dom"), self.text(system="macOS"),
                      self.text(args="--lib"), self.text(run="1"), log((HEAD, ()))):   # the last is from before the args line
            self.assertEqual(ps.green_in(self.folder(other), 777, HEAD, self.ASKED), {}, other)

    def already(self, runs, results):
        with mock.patch.object(ps, "pages", return_value=runs), mock.patch.object(ps.rs, "gh"), \
                mock.patch.object(ps, "green_in", side_effect=lambda d, run, *a: results[run]):
            return ps.already_green(HEAD, self.ASKED)

    @staticmethod
    def run_(n, **other):
        return dict({"id": n, "display_title": "remote-suites x sha=%s red=" % HEAD, "event": "workflow_dispatch", "head_branch": "develop",
                     "head_repository": {"full_name": ps.rs.REPO}, "path": ".github/workflows/remote-suites.yml"}, **other)

    def test_the_newest_run_decides(self):
        s = "rustkit-css@linux"
        self.assertEqual(self.already([self.run_(2), self.run_(1)], {1: {s: None}, 2: {s: []}}), {s: {"run": 2, "left": []}})
        self.assertEqual(self.already([self.run_(2), self.run_(1)], {1: {s: []}, 2: {s: None}}), {})

    def test_only_runs_of_develops_own_workflow(self):
        for other in ({"head_branch": "mine"}, {"event": "push"}, {"path": ".github/workflows/x.yml"},
                      {"head_repository": {"full_name": "stranger/hiwave-macos"}}, {"display_title": "remote-suites sha=%s red=" % OLD}):
            self.assertEqual(self.already([self.run_(1, **other)], {1: {"rustkit-css@linux": []}}), {}, other)

    def test_a_done_engine_suite_takes_all_its_parts_along(self):
        s = select(ENGINE, ["rustkit-engine"])
        left = ps.without(s["linux"], {"rustkit-engine@linux", "hiwave-mcp@linux"})
        self.assertEqual([[x["id"] for x in j["suites"]] for j in left], [["parity-capture@linux", "rustkit-engine-tests@linux"]])

    def test_the_verdict_names_what_was_not_run_again(self):
        plan = dict(Verdict.PLAN, done={"rustkit-css@linux": {"run": 5, "left": ["font"]}}, crates={"rustkit-css@linux": "rustkit-css"})
        ok, line, more = ps.verdict(self.folder(), plan, [], "777", HEAD)
        self.assertTrue(ok)
        self.assertIn("1 suites were green at this head before | 1 tests not judged on Linux", line)
        self.assertIn("- rustkit-css (1): font", more)
        self.assertTrue([m for m in more if "rustkit-css@linux (run 5)" in m])


class Workflow(unittest.TestCase):
    TEXT = (ROOT / ".github" / "workflows" / "pr-suites.yml").read_text()

    def test_it_only_reads(self):
        self.assertNotIn("write", self.TEXT)
        self.assertNotIn("secrets", re.sub(r"(?m)^ *#.*", "", self.TEXT))
        for uses in re.findall(r"uses: (\S+)", self.TEXT):
            self.assertRegex(uses, r"^\./|@[0-9a-f]{40}$")

    def test_who_may_start_it(self):
        asked = re.search(r"(?ms)^  choose:.*?^    if: >-\n(.*?)^    runs-on", self.TEXT).group(1)
        for words in ("github.event.pull_request.head.repo.full_name == github.repository",
                      """contains(fromJSON('["OWNER","MEMBER","COLLABORATOR"]'), github.event.review.author_association)""",
                      "!contains(github.event.review.body, 'CURSOR_AUTOMATION')"):
            self.assertIn(words, asked)

    def test_a_reviews_text_is_never_in_a_command(self):
        """It is only compared, in that `if` and in the group's name: not in an env, a run line or another expression."""
        asked = re.search(r"(?ms)^    if: >-\n(.*?)^    runs-on", self.TEXT).group(1)
        group = re.search(r"(?ms)^  group: >-\n(.*?)^  cancel", self.TEXT).group(1)
        self.assertNotIn("event.review", self.TEXT.replace(asked, "").replace(group, ""))
        for text in asked, group:
            for body in re.findall(r"\S*review\.body\S*", text):
                self.assertRegex(body, r"^\(*!?(startsWith|contains)\(")
            self.assertIn("author_association", text)
            self.assertIn("'CURSOR_AUTOMATION'", text)
        for run in re.findall(r"(?ms)^ +(?:- )?run: (.*?)(?=^ {0,8}\S|\Z)", self.TEXT):
            self.assertNotIn("${{", run)


if __name__ == "__main__":
    unittest.main()
