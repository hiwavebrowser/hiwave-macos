#!/usr/bin/env python3
"""Which merge made a test red on develop's tip (owner 2026-12-24: the full tests run on the tip, so a red test has to find its merge).

    tip_search.py [RUN]      after a RED tip run (tip.py's job calls it; the newest run without RUN): one line per red test

For the tests that stayed red when they ran again by themselves (flaky.rerun_on_tip): the last tip whose run had that suite green is
the good end, the tip of this run the bad one, and only those tests run on the merges in between, by halves. A test counts as failing at a
commit when it fails there once, as good when it passes every run or is not there yet: RUNS runs, more for one that passed some of
its reruns (runs_for), so that a broken commit passes for good once in a hundred times at most. Before a merge is named, it and the
commit before it are tried once more. No merge is named when the test fails at the good end too, when the second try says otherwise,
when what lies between does not build, or when SEARCH_S is over: then the merges that are left are listed.
Result: "search" in the run's tip.json, its report, the `tip-gate` status and a line per test in $GATE_STATE_DIR/red.log. It reverts nothing.
"""
from __future__ import annotations

import fcntl
import json
import math
import re
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import config  # noqa: E402
import flaky  # noqa: E402
import parse  # noqa: E402
import runner  # noqa: E402
import stages  # noqa: E402
import tip  # noqa: E402
from store import Store  # noqa: E402

RUNS, RUNS_MAX = 5, 40
SEARCH_S = 45 * 60  # the lanes are closed while this runs
OK, BAD, NO_BUILD = "ok", "fails", "does not build"


class TimeUp(Exception):
    pass


def halves(n: int, at) -> tuple[int | None, tuple[int, int], str]:
    """The first bad one of commits 0..n-1, n-1 known bad and what comes before 0 known good: (its index or None, the (last good,
    first bad) that is left, why). at(i): OK, BAD or NO_BUILD; one that does not build is passed over for its neighbours."""
    lo, hi = -1, n - 1
    try:
        while hi - lo > 1:
            mid = (lo + hi) // 2
            for i in sorted(range(lo + 1, hi), key=lambda i: abs(i - mid)):
                said = at(i)
                if said != NO_BUILD:
                    break
            else:
                return None, (lo, hi), "what lies between does not build"
            lo, hi = (i, hi) if said == OK else (lo, i)
    except TimeUp:
        return None, (lo, hi), "the time was up"
    return hi, (lo, hi), ""


def last_good(store, wt, number: int, suite: str, head: str) -> tuple[str, int] | None:
    """(commit, run) of the newest earlier tip run that had `suite` green, on this tip's own line; else the accepted base."""
    runs = sorted((int(p.name[5:]) for p in (store.root / "runs").glob("batch*") if p.name[5:].isdigit()), reverse=True)
    for n in (n for n in runs if tip.FIRST_TIP <= n < number):
        try:
            done, at = json.loads((store.run_dir(n) / "state.json").read_text())["done"], json.loads((store.run_dir(n) / "tip.json").read_text())["head"]
        except (OSError, ValueError, KeyError):
            continue
        if suite in done and at != head and on_line(wt, at, head):
            return at, n
    st = json.loads((store.root / "tip.json").read_text())
    return (st["good_sha"], st["good"]) if on_line(wt, st["good_sha"], head) else None


def on_line(wt, at: str, head: str) -> bool:
    try:
        return at in tip.git(wt, "rev-list", "--first-parent", head).split()
    except RuntimeError:
        return False


def named(wt, sha: str) -> str:
    subj, _, body = tip.git(wt, "log", "-1", "--format=%s%x1f%b", sha).partition("\x1f")
    m = re.search(r"#(\d+)", subj)
    return "#%s %s" % (m[1], (body.strip().splitlines() or [subj])[0][:80]) if m else "%s %s" % (sha[:9], subj[:80])


def runs_for(passed: int, of: int) -> int:
    """How often a test must pass at a commit before the commit counts as good: one that failed `of - passed` of `of` reruns at the
    tip shows its failure in that many runs with 99 %."""
    if not 0 < passed < of:
        return RUNS
    return min(RUNS_MAX, max(RUNS, math.ceil(math.log(0.01) / math.log(passed / of))))


class Probe:
    """The failed tests of one suite at a commit: {test: OK or BAD}, or NO_BUILD for all."""

    def __init__(self, ctx, suite: str, tests: dict, until: float):   # tests: {name: how many runs it needs}
        self.ctx, self.suite, self.tests, self.until, self.seen, self.n = ctx, suite, tests, until, {}, 0
        self.args = flaky.flags_only(next(a for n, a, _ in stages.SUITES if n == suite)) + " --no-fail-fast"

    def cargo(self, args: str) -> tuple[int, str]:
        left = int(self.until - time.time())
        if left <= 0:
            raise TimeUp
        self.n += 1
        log = "search-%s-%d" % (self.suite, self.n)
        rc = self.ctx.cargo(log, args, timeout_s=left)
        if time.time() >= self.until:   # cut off: its result is no result
            raise TimeUp
        return rc, self.ctx.logtext(log)

    def run(self, sha: str) -> dict:
        tip.git(self.ctx.wt, "checkout", "-q", "--detach", sha)
        if self.cargo(self.args + " --no-run")[0]:
            return dict.fromkeys(self.tests, NO_BUILD)
        out = dict.fromkeys(self.tests, OK)
        for i in range(max(self.tests.values())):
            left = [t for t, runs in self.tests.items() if out[t] == OK and runs > i]
            if not left:
                break
            for t in self.fail(left):
                out[t] = BAD
        return out

    def fail(self, tests: list) -> list:
        """Those of `tests` that fail in one run. A program that ends in the middle: whatever has no `ok` may have done it, or was only
        in the same program, or is not there yet: each of them runs by itself then."""
        rc, text = self.cargo("%s -- --exact %s" % (self.args, " ".join(tests)))
        failed = parse.failed_tests(text)
        bad = [t for t in tests if t in failed]
        if rc and (not failed or parse.cut_short(text)):
            open_ = [t for t in tests if t not in bad and not parse.named_ok(text, t)]
            bad += open_ if len(tests) == 1 else [t for t in open_ if self.fail([t])]
        return bad

    def at(self, sha: str, again: bool = False) -> dict:
        if again or sha not in self.seen:
            self.seen[sha] = self.run(sha)
            self.ctx.note("SEARCH %s at %s: %s" % (self.suite, sha[:9], ", ".join("%s %s" % (t, r) for t, r in self.seen[sha].items())))
        return self.seen[sha]


def search(ctx, store, info: dict, until: float) -> dict:
    """{suite: {test: {"found": "#12 title", "sha"} or {"why", "left": [merges]}, both with "good" and "good_run"}}"""
    out, wt = {}, ctx.wt
    for suite in info["red"]:
        passed = (tip.again(ctx.dir, suite), json.loads((ctx.dir / "logs" / (suite + ".again.json")).read_text())) if tip.again(ctx.dir, suite) else None
        tests = {t: runs_for(n, passed[1]["runs"]) for t, n in passed[1]["passed"].items() if n < passed[1]["runs"]} if passed else {}
        sometimes = [t for t in tests if passed[1]["passed"][t]]
        good = last_good(store, wt, info["number"], suite, info["head"]) if tests else None
        if not good:
            continue
        line = tip.git(wt, "rev-list", "--first-parent", "--reverse", "%s..%s" % (good[0], info["head"])).split()
        probe, res = Probe(ctx, suite, tests, until), {}
        try:
            first = probe.at(good[0])
        except TimeUp:
            first = dict.fromkeys(tests, None)
        for t in tests:
            if first[t] == OK:
                i, (lo, hi), why = halves(len(line), lambda i, t=t: probe.at(line[i])[t])
            else:
                i, lo, hi, why = None, -1, len(line) - 1, {BAD: "it fails at that commit too, where the suite was green", None: "the time was up"}.get(first[t], "that commit does not build now")
            if i is not None:
                try:
                    if (probe.at(line[i], True)[t], probe.at(line[i - 1] if i else good[0], True)[t]) != (BAD, OK):
                        i, why = None, "a second try said otherwise: it fails only sometimes"
                except TimeUp:
                    i, why = None, "the time was up before the second try"
            res[t] = {"good": good[0], "good_run": good[1], **({"found": named(wt, line[i]), "sha": line[i], **({"sometimes": True} if t in sometimes else {})} if i is not None else
                                                               {"why": why, "left": [named(wt, s) for s in line[lo + 1:hi + 1]]})}
        out[suite] = res
    return out


def words(found: dict) -> list[str]:
    """One line per red test, for the report and red.log."""
    return ["%s %s: %s" % (suite, t, "%ssince %s" % ("fails only sometimes, probably " if r.get("sometimes") else "", r["found"]) if "found" in r else
                           "no merge named, %s; %d left since %s (run %d)" % (r["why"], len(r["left"]), r["good"][:9], r["good_run"]))
            for suite, res in found.items() for t, r in res.items()]


def newest(store) -> int | None:
    runs = [int(p.parent.name[5:]) for p in (store.root / "runs").glob("batch*/tip.json") if p.parent.name[5:].isdigit()]
    return max(runs, default=None)


def short(found: dict) -> str:
    """For the status: "since #7, probably #9"."""
    named_ = [(r["found"].split()[0], bool(r.get("sometimes"))) for res in found.values() for r in res.values() if "found" in r]
    prs = [p if (p, False) in named_ else "probably " + p for p in sorted({p for p, _ in named_})]
    return "since " + ", ".join(prs) if prs else "no merge named"


def main(argv=None) -> int:
    argv, store = sys.argv[1:] if argv is None else argv, Store()
    number = int(argv[0]) if argv else newest(store)
    if number is None:
        return 0
    rd = store.run_dir(number)
    info = json.loads((rd / "tip.json").read_text())
    if info["result"] != "RED" or "search" in info or not any(tip.again(rd, s) for s in info["red"]):
        tip.say("nothing to search: run %d is %s" % (number, info["result"]))
        return 0
    with open(tip.state_dir() / "tip.lock", "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            tip.say("no search: another tip run holds the checkout")
            return 1
        broke = ""
        try:
            ctx = runner.Ctx(config.load(store.config(number)), store, rd)
            found = search(ctx, store, info, time.time() + SEARCH_S)
        except Exception as e:  # noqa: BLE001 - the run's own result stands; that nobody looked must show
            found, broke = {}, "the search broke: %s: %s" % (type(e).__name__, str(e)[:200])
    info["search"], info["search_broke"] = found, broke
    (rd / "tip.json").write_text(json.dumps(info, indent=1))
    text = tip.report(rd, tip.checkout(), info, info["solo"])
    (rd / "report.md").write_text(text)
    (tip.state_dir() / "tip-latest.md").write_text(text)
    said = words(found) + ([broke] if broke else [])
    print("\n".join(said))
    with open(tip.state_dir() / "red.log", "a") as f:
        f.writelines("%s TIP %d %s\n" % (time.strftime("%F %T"), number, w) for w in said)
    if "--no-post" not in argv:
        tip.post_status(info["head"], "failure", "RED: %s; %s" % (", ".join(info["red"]), "the search broke" if broke else short(found)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
