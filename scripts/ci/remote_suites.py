#!/usr/bin/env python3
"""Run crate suites of a pushed commit on GitHub-hosted runners, wait, and print the results.

  remote_suites.py <branch|sha> <crate>[@mac][:<test filter>] ...    all in one job per system
  remote_suites.py <branch|sha> --red <rev> <crate>:<test> ...       must FAIL at <rev>, then pass at the branch
  remote_suites.py --attach <run id>                                 wait for / reprint an earlier run

Exit 0: every suite passed (with --red: each also failed at <rev>). 1: a failure. 2: no result for something.
3: started and not waited for (--no-wait). Hosted runners are shared with the PR checks: a new run cancels your
branch's older queued run of the same suites, a branch has at most two runs queued, nothing starts while
a PR check waits for an ubuntu runner or more than 10 suite runs are queued with a suite to run, and a suite on macOS needs --mac-reason. Logs go to a new folder per call, inside --out if given. See .github/workflows/remote-suites.yml.
A job GitHub never found a machine for ("not acquired") is NO MACHINE, not a failure; it is started again once.
"""
import argparse
import calendar
import hashlib
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

from test_programs import cut_short

REPO = "hiwavebrowser/hiwave-macos"
WORKFLOW = "remote-suites.yml"
# The gate's arguments for crates whose plain `cargo test -p` is not the suite (scripts/gate/stages.py).
ARGS = {"rustkit-engine": "--features headless --lib", "hiwave-app": "--features rustkit",
        "rustkit-flight": "--features enabled",
        # Not its node_tools test: that starts Playwright's Chromium, which hosted machines do not have, and never ends.
        "css-census": "--lib --bins --test generator"}
MAC = {"hiwave-app", "hiwave-smoke", "rustkit-text", "rustkit-renderer", "rustkit-viewhost", "rustkit-compositor",
       "rustkit-media", "parity-capture"}
# Tests ubuntu cannot judge; the file says why. Reported apart and not counted. Tests under cfg(macos) do not exist
# there at all. Use <crate>@mac.
NOT_JUDGED = Path(__file__).with_name("ubuntu_not_judged.txt")
# A media test that finds no decoder in its build fails with these words (`needs_decoder` in
# crates/rustkit-engine/src/tests/media_fetch_tests.rs). On ubuntu that is no judgement either, and needs no list.
NO_DECODER = "NO MEDIA DECODER IN THIS BUILD"


def not_judged():
    """{crate: {test: fails on every run?}} from NOT_JUDGED: `<crate> <test> [sometimes]` a line, # comments."""
    out = {}
    for line in NOT_JUDGED.read_text(encoding="utf-8").splitlines():
        words = line.split("#")[0].split()
        if words:
            out.setdefault(words[0], {})[words[1]] = words[2:] != ["sometimes"]
    return out


PARTS = 3  # a full engine suite needs more than one machine: this many jobs share it
PART = re.compile(r"\.(\d)of(\d)$")  # the end of a part's id
DRAWS = {"rustkit-engine", "parity-capture", "rustkit-renderer", "rustkit-compositor"}  # need a (software) GPU on ubuntu
MAX_QUEUED, MAX_BRANCH_QUEUED, AUDIT_WAIT_MIN = 10, 2, 3
POLL_S = 120  # every worker shares one API quota (5,000 calls an hour)
ASK_AGAIN_S = 600  # so a queued run is asked for its jobs only this often
NO_SUITE = ("seed", "judge", "VERDICT")  # jobs that fill the cache, and two that runs from before 2026-12-26 have


def gh(*args, tries=5, fatal=True):
    n = 0
    while n < tries:
        r = subprocess.run(["gh", *args], capture_output=True, text=True)
        if r.returncode == 0:
            return r.stdout
        if "rate limit" in r.stderr:  # shared by every worker: wait for it, however long, and do not all return at once
            left = subprocess.run(["gh", "api", "rate_limit", "--jq", ".resources.core.reset"], capture_output=True, text=True)
            wait = int(left.stdout) - time.time() if left.stdout.strip().isdigit() else 0
            wait = max(60, wait) + random.uniform(5, 60)
            print("GitHub's API quota is used up; waiting %d s" % wait, file=sys.stderr, flush=True)
            time.sleep(wait)
            continue
        if re.search(r"HTTP 4(0[0-9]|2)", r.stderr):
            break
        n += 1
        time.sleep(5 * n)
    if not fatal:
        return ""
    die("gh %s: %s" % (" ".join(args)[:200], r.stderr.strip()[:500]))


def die(why):
    print(why, file=sys.stderr)
    sys.exit(2)


def item(spec):
    crate, _, filt = spec.partition(":")
    crate, at, where = crate.partition("@")
    if at and where not in ("mac", "linux"):
        die("%s: only @mac or @linux" % spec)
    if "|" in filt:  # the workflow's separator: the rest of the filter would be lost
        die("%s: no | in a filter" % spec)
    mac = where == "mac" or (not at and crate in MAC)
    return mac, {"id": re.sub(r"[^A-Za-z0-9_.@-]+", "-", spec), "crate": crate, "args": ARGS.get(crate, ""),
                 "filter": filt}


def plan(specs):
    """{system: [job]}: every suite of a system in one job, where they share one build; filters of one crate
    in one suite. A full engine suite has jobs of its own: on ubuntu each runs one part of its tests."""
    jobs = {"linux": [], "mac": []}
    suites = {"linux": [], "mac": []}
    for mac, i in (item(s) for s in specs):
        name = "mac" if mac else "linux"
        same = [s for s in suites[name] if i["filter"] and s["filter"] and s["crate"] == i["crate"]]
        if i in suites[name]:
            continue
        if same:
            same[0]["filter"] += " " + i["filter"]
            same[0]["id"] = (same[0]["id"] + "+" + re.sub(r"[^A-Za-z0-9_.-]+", "-", i["filter"]))
        else:
            suites[name].append(i)
    for name, all_ in suites.items():
        for s in all_:  # the id names a file and a status: short, and never the same for other filters
            if len(s["id"]) > 120:
                s["id"] = s["id"][:111] + "-" + hashlib.sha1(s["filter"].encode()).hexdigest()[:8]
        big = [s for s in all_ if s["crate"] == "rustkit-engine" and not s["filter"]]
        parts = [s if name == "mac" else dict(s, id="%s.%dof%d" % (s["id"], k, PARTS), part="%d/%d" % (k, PARTS))
                 for s in big for k in range(1, 2 if name == "mac" else PARTS + 1)]
        for n, group in enumerate([[s for s in all_ if s not in big]] + [[s] for s in parts]):
            if group:
                jobs[name].append({"id": "%s-%d %s" % (name, n, " ".join(s["id"] for s in group)[:80]),
                                   "log": "%s-%d" % (name, n), "draws": any(s["crate"] in DRAWS for s in group),
                                   "suites": group})
    return jobs


def suite_of(part):
    """The id of the suite that this id, of a suite or of a part of one, belongs to."""
    return PART.sub("", part)


def join(parts):
    """One log of a suite whose parts ran in jobs of their own, or "" if a part is missing or is of another run or
    commit. `lists` keeps how many tests each part's test program says it has and a checksum of their names, for
    parse() to compare."""
    heads = [re.match(r"##RS run (\S+) job (\S+)\.(\d)of(\d)\n(##RS os .*\n##RS filter .*\n)", t) for t in parts]
    if not all(heads) or len({h.group(1, 2, 4, 5) for h in heads}) > 1 or (
            sorted(int(h.group(3)) for h in heads) != list(range(1, int(heads[0].group(4)) + 1))):
        return ""
    out = "##RS run %s job %s\n%s" % heads[0].group(1, 2, 5)
    commits = [re.split(r"(?m)^##RS commit ", t)[1:] for t in parts]
    if len({tuple(c.split()[0] for c in part) for part in commits}) > 1:
        return ""
    for bodies in zip(*commits):
        out += "##RS commit " + bodies[0].partition("\n")[0] + "\n"
        # A part that crashed goes last: the end of the log is what is shown of a crash. Cargo then prints the whole
        # command, every test's name in it, and the signal after that.
        for b in sorted(bodies, key=lambda b: "process didn't exit successfully" in b):
            out += "".join((line if len(line) <= 1000 else line[:600] + " ... " + line[-400:]) + "\n" for line in b.splitlines()[1:]
                           if not line.startswith(("##RS build ", "##RS test ", "##RS lists ", "##RS names ")))
        for step in "build", "test":
            ends = [re.search(r"(?m)^##RS %s rc=(\d+) s=(\d+)" % step, b) for b in bodies]
            if all(ends):
                codes = [int(e.group(1)) for e in ends]
                out += "##RS %s rc=%d s=%d\n" % (step, max(codes, key=lambda c: (c not in (0, 101), c)),
                                                max(int(e.group(2)) for e in ends))
        for word in "lists", "names":  # a line each: a script from before the checksum knows only the first
            out += "##RS %s %s\n" % (word, " ".join((re.findall(r"(?m)^##RS %s (\d+)$" % word, b) or ["none"])[0] for b in bodies))
    return out


def read_logs(folder):
    """{suite: its log} from a run's downloaded logs."""
    logs, parts = {}, {}
    for log in sorted(Path(folder).glob("log-*/*.txt")):
        text = log.read_text(encoding="utf-8", errors="replace")
        named = re.search(r"\A##RS run \S+ job (\S+)\n", text)
        name = named.group(1) if named else log.parent.name + "/" + log.name
        if PART.search(name):
            parts.setdefault(suite_of(name), []).append(text)
        else:
            logs[name] = text
    for name, texts in parts.items():
        logs[name] = join(texts)
        if not logs[name]:
            print("%-34s a part of it is missing" % name)
    return logs


def queued_suites():
    """[(run id, label, key, needs a Mac?, --red?)] of the queued runs this script started, oldest first."""
    out = []
    for line in gh("run", "list", "-R", REPO, "-w", WORKFLOW, "-e", "workflow_dispatch", "-s", "queued", "-L", "100",
                   "--json", "databaseId,displayTitle", "--jq", ".[]|[.databaseId,.displayTitle]|@json").splitlines():
        run, title = json.loads(line)
        m = re.match(r"remote-suites (.+) [0-9a-f]{8} k=([0-9a-f]{8})( mac: .*)? sha=\S* red=([0-9a-f]*)\s*$", title)
        if m:
            out.append((run, m.group(1), m.group(2), bool(m.group(3)), bool(m.group(4))))
    return sorted(out)


def suites_ended(run, asked):
    """Whether every suite of this queued run has ended, so that only another job of it (a build cache) still waits.
    `asked`: {run: (the answer, when)}. A yes stays one."""
    ended, when = asked.get(run, (False, None))
    if when is None or not ended and time.time() - when > ASK_AGAIN_S:
        jobs = [j for line in gh("api", "repos/%s/actions/runs/%s/jobs?per_page=100" % (REPO, run), "--jq",
                                 ".jobs[]|[.name,.status,.conclusion]|@json").splitlines()
                for j in [json.loads(line)] if not j[0].startswith(NO_SUITE) and j[2] != "skipped"]
        ended = bool(jobs) and all(j[1] == "completed" for j in jobs)
        asked[run] = ended, time.time()
    return ended


def wait_for_room(label, key):
    said, asked = None, {}
    while True:
        # Baseline Audit runs on every ready PR's push and only on ubuntu: one queued for minutes means PR checks wait
        # for the runners a suite would take. (One is always queued for a moment.)
        since = time.time() - AUDIT_WAIT_MIN * 60
        audits = sum(calendar.timegm(time.strptime(t, "%Y-%m-%dT%H:%M:%SZ")) < since for t in gh(
            "api", "repos/%s/actions/workflows/baseline-audit.yml/runs?status=queued&per_page=100" % REPO, "--jq",
            ".workflow_runs[].created_at").split())
        runs = queued_suites()
        # A run stays queued for hours when only its macOS job waits: that takes no ubuntu runner.
        ubuntu = [run for run, _, _, mac, _ in runs if not mac]
        # develop is everybody's, and the run this one replaces does not count.
        mine = [run for run, at, k, _, red in runs if at == label != "develop" and not red and k != key]
        # A run whose suites have all ended needs no room. Asked only where it can change the answer.
        ubuntu = len(ubuntu) if len(ubuntu) <= MAX_QUEUED else sum(not suites_ended(run, asked) for run in ubuntu)
        mine = len(mine) if len(mine) < MAX_BRANCH_QUEUED else sum(not suites_ended(run, asked) for run in mine)
        why = ("PR checks are waiting for an ubuntu runner (%d queued for over %d min)" % (audits, AUDIT_WAIT_MIN)
               if audits else
               "%d suite runs wait for ubuntu (limit %d)" % (ubuntu, MAX_QUEUED) if ubuntu > MAX_QUEUED else
               "%s has %d runs queued (limit %d)" % (label, mine, MAX_BRANCH_QUEUED) if mine >= MAX_BRANCH_QUEUED else None)
        if not why:
            return
        if why != said:
            print("waiting to start: " + why, flush=True)
            said = why
        time.sleep(POLL_S + random.uniform(0, 60))


def cancel_replaced(label, key, new):
    for run, at, k, _, red in queued_suites() if label != "develop" else []:
        if red or (at, k) != (label, key) or run >= int(new):
            continue
        started = gh("api", "repos/%s/actions/runs/%s/jobs?per_page=100" % (REPO, run), "--jq",
                     '[.jobs[]|select(.status=="in_progress" or (.status=="completed" and .conclusion!="skipped" and .conclusion!="cancelled"))]|length')
        if started.strip() == "0":
            gh("run", "cancel", str(run), "-R", REPO, fatal=False)
            print("cancelled your older queued run %s of the same suites" % run, flush=True)


def no_machine(job):
    """Whether GitHub gave this finished job up because no machine was free. It calls that `cancelled`, as it does a
    job somebody stopped; only the annotation tells them apart."""
    return job[2] != "success" and "not acquired by Runner" in gh(
        "api", "repos/%s/check-runs/%s/annotations" % (REPO, job[3]), "--jq", ".[].message", fatal=False)


def start_again(run, jobs):
    """The ids of the jobs started again: those no machine took, once a run, and only if nothing else went wrong (a
    rerun takes every job that did not succeed, and one that reached its tests is never repeated). None: not yet,
    GitHub reruns only a run that has ended, and a cache job may still go on."""
    lost = [j for j in jobs if j[2] != "success"]
    if not lost or not all(no_machine(j) for j in lost):
        return set()
    attempt, status = gh("api", "repos/%s/actions/runs/%s" % (REPO, run), "--jq", '"\\(.run_attempt) \\(.status)"').split()
    if attempt != "1":
        return set()
    if status != "completed":
        return None
    r = subprocess.run(["gh", "run", "rerun", str(run), "--failed", "-R", REPO], capture_output=True, text=True)
    if r.returncode:
        print("NO MACHINE for %s, and it could not be started again: %s" % (
            ", ".join(j[0] for j in lost), r.stderr.strip()[:200]), flush=True)
        return set()
    print("NO MACHINE for %s: GitHub had none free, no test ran. Started again, once." % ", ".join(j[0] for j in lost),
          flush=True)
    return {j[3] for j in lost}


def listed(text):
    """The not-judged tests of this log's crate, {test: fails on every run?}; none for a macOS log."""
    crate = re.search(r"(?m)^##RS os Linux crate (\S+)", text)
    return not_judged().get(crate.group(1), {}) if crate else {}


def undecoded(body):
    """The failed tests of this output whose own panic is NO_DECODER: said by the test's thread, not by another."""
    return {b.split()[1] for b in re.findall(r"(?ms)^---- .*? ----\n.*?(?=^---- |^failures:$)", body)
            if re.search(r"(?m)^thread '%s' .*panicked at .*:\n%s: " % (re.escape(b.split()[1]), NO_DECODER), b)}


def parse(text):
    """[{commit, build_rc, build_s, test_rc, test_s, passed, failed, ignored, names, detail}] per tested commit."""
    out = []
    known, linux = listed(text), re.search(r"(?m)^##RS os Linux ", text)
    filters = " ".join(re.findall(r"(?m)^##RS filter (.*)$", text)[:1]).split()
    for part in re.split(r"(?m)^##RS commit ", text)[1:]:
        head, _, body = part.partition("\n")
        r = {"commit": head.split()[0], "seed": head.split()[-1], "build_rc": None, "test_rc": None, "build_s": 0,
             "test_s": 0}
        for k, rc, s in re.findall(r"(?m)^##RS (build|test) rc=(\d+) s=(\d+)", body):
            r[k + "_rc"], r[k + "_s"] = int(rc), int(s)
        sums = re.findall(r"(?m)^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", body)
        r["passed"], r["failed"], r["ignored"] = (sum(int(x[i]) for x in sums) for i in range(3))
        r["names"] = sorted(set(re.findall(r"(?m)^test (\S+)(?: - .*)? \.\.\. FAILED", body)))
        # The workflow stopped the tests itself. Of those that ran then, the ones cargo had already called slow come first.
        r["stopped"] = (re.findall(r"(?m)^##RS stopped after \d+ s: (.*)$", body) or [""])[0]
        then = [n for names in re.findall(r"(?m)^##RS running (.*)$", body) for n in names.split()]
        slow = set(re.findall(r"(?m)^test (\S+) has been running for over ", body))
        r["running"] = [n for n in then if n in slow] or then
        r["undecoded"] = sorted(undecoded(body) & set(r["names"])) if linux else []
        skip = {**known, **dict.fromkeys(r["undecoded"], True)}
        # A test that skipped itself passed nothing. For want of a GPU it is a fault of the machine on Linux, where the
        # workflow installs a driver, and the suite is not green.
        r["skipped"] = dict(re.findall(r"(?m)^##RS skipped (\S+) (.*)$", body))
        # Only when every failure is a named test (101 is cargo's code for that) and every test program that started
        # reported its result: a crash, an abort, a kill or a doctest that does not build beside them is still RED.
        r["unjudged"] = [n for n in r["names"] if n in skip]
        r["listed_passes"] = sorted(n for n in re.findall(r"(?m)^test (\S+) \.\.\. ok$", body) if known.get(n) and n not in r["skipped"])
        r["names"] = [n for n in r["names"] if n not in skip]
        ran = set(re.findall(r"(?m)^test (\S+)(?: - .*)? \.\.\. (?:ok|FAILED)", body)) - set(r["skipped"])
        # The list is of the library's tests: a run of integration tests alone misses none of them.
        r["absent"] = sorted(n for n in known if n not in ran and re.search(r"(?m)^ +Running unittests ", body) and (not filters or any(f in n for f in filters)))
        started = len(re.findall(r"(?m)^ +(?:Running (?:unittests |tests/|benches/|examples/)|Doc-tests )", body))
        complete = (r["failed"] == len(r["unjudged"]) and "process didn't exit successfully" not in body
                    and started == len(sums))
        if r["test_rc"] == 101 and r["unjudged"] and not r["names"] and complete:
            r["test_rc"] = 0
        # A suite in parts: every test its program lists ran in one of them, or was ignored there.
        lists, r["short"] = re.findall(r"(?m)^##RS lists (.*)$", body), ""
        ran = r["passed"] + r["failed"] + r["ignored"]
        if lists and r["test_rc"] is not None:
            numbers, sums = sorted(set(lists[-1].split())), re.findall(r"(?m)^##RS names (.*)$", body)[-1].split()
            if numbers != [str(ran)]:
                r["short"] = "the parts ran %d tests, the list has %s" % (ran, " and ".join(numbers))
            elif len(set(sums)) > 1:
                r["short"] = "the parts had different lists of %d tests" % ran
        # A program that ended with exit code 0 before its result: cargo reports success, with tests missing.
        r["short"] = "; ".join([r["short"]] * bool(r["short"]) + cut_short(body) * (r["test_rc"] is not None))
        r["passed"] -= len(r["skipped"])
        no_gpu = [n for n, why in r["skipped"].items() if re.search(r"(?i)gpu|adapter|no engine", why)]
        if linux and no_gpu and not r["short"]:
            r["short"] = "%d tests found no GPU and skipped themselves" % len(no_gpu)
        if r["short"] and r["test_rc"] is not None:
            r["test_rc"] = r["test_rc"] or 1
        blocks = re.findall(r"(?ms)^---- .*? ----\n.*?(?=^---- |^failures:$)", body)
        blocks = [b for b in blocks if b.split()[1] not in skip]
        if r["build_rc"]:
            blocks = re.findall(r"(?ms)^error.*?(?=^$|^##RS)", body)
        elif r["test_rc"] and not blocks:  # aborted, crashed or did not compile a doctest
            blocks = ["\n".join(body.splitlines()[-25:])]
        r["detail"] = [r["short"]] * bool(r["short"]) + ["\n".join(b.rstrip().splitlines()[:25]) for b in blocks]
        out.append(r)
    return out


def verdict(r):
    if r["build_rc"] is None:
        return "DID NOT RUN"
    if r["build_rc"]:
        return "COMPILE ERROR"
    if r["test_rc"] is None:
        return r["stopped"].upper() or "TIMED OUT"
    if r["test_rc"]:
        return "RED"
    return "green" if r["passed"] else "DID NOT RUN (no test matched)"


def aside(r):
    """What a suite's verdict leaves out, in words: listed tests that failed, or that did not run at all."""
    failed, absent = len(r["unjudged"]), len(r["absent"])
    return ", ".join(["%d known Linux failure%s not judged" % (failed, "s" * (failed != 1))] * bool(failed)
                     + ["%d listed test%s did not run" % (absent, "s" * (absent != 1))] * bool(absent))


def unmatched(text, commit):
    """The filters of this log that ran no test at `commit`, or none that ubuntu can judge: one filter's tests must
    not stand in for another's."""
    filters = re.search(r"(?m)^##RS filter (.*)$", text)
    body = text.partition("##RS commit " + commit)[2].partition("##RS commit ")[0]
    skip = set(listed(text)) | (undecoded(body) if "\n##RS os Linux " in text else set())
    itself = set(re.findall(r"(?m)^##RS skipped (\S+) ", body))
    ran = [n for n, rest in re.findall(r"(?m)^test (?!result:)(\S+)(.*)$", body)
           if not rest.endswith("ignored") and "... ignored," not in rest and n not in itself and not (n in skip and rest.endswith("FAILED"))]
    return [f for f in (filters.group(1).split() if filters else []) if not any(f in n for n in ran)]


def report(name, text, run, want, show):
    """Print one job's log; return 0, 1 or 2. Only a log of this run, this job and these commits is a result."""
    named = re.search(r"(?m)\A##RS run (\S+) job (\S+)$", text)
    if not named or named.groups() != (str(run), name):
        print("%-34s NO RESULT: the log is not of this run and job (%s)" % (
            name, " ".join(named.groups()) if named else "it names none"))
        return 2
    runs, red = parse(text), len(want) > 1
    if any(r["commit"] != c for r, c in zip(runs, want)) or len(runs) > len(want):
        print("%-34s NO RESULT: tested %s, asked for %s" % (
            name, " ".join(r["commit"][:9] for r in runs), " ".join(c[:9] for c in want)))
        return 2
    for r in runs:
        print("%-34s %-10s %s: %d passed, %d failed, %d ignored  (build %ds, tests %ds%s)" % (
            name, r["commit"][:9], verdict(r), r["passed"], r["failed"], r["ignored"], r["build_s"], r["test_s"],
            "" if r["seed"] != "none" else ", cold"))
        for n in r["names"]:
            print("    FAILED " + n)
        if r["stopped"]:
            print("    STOPPED, %s; running then: %s" % (r["stopped"], " ".join(r["running"]) or "not known"))
        if r["unjudged"]:
            print("    NOT JUDGED: %d tests ubuntu cannot run (%d for want of a media decoder, %d on the list); use @mac"
                  " for them" % (len(r["unjudged"]), len(r["undecoded"]), len(r["unjudged"]) - len(r["undecoded"])))
        if r["absent"] and r["test_rc"] is not None:
            print("    LISTED BUT DID NOT RUN, see scripts/ci/%s: %d tests: %s" % (NOT_JUDGED.name, len(r["absent"]), " ".join(
                r["absent"][:5]) + (" ..." if len(r["absent"]) > 5 else "")))
        if r["skipped"]:
            print("    SKIPPED THEMSELVES, not counted as passed: %d tests: %s" % (len(r["skipped"]), "; ".join(
                "%s (%s)" % kv for kv in list(r["skipped"].items())[:5]) + (" ..." if len(r["skipped"]) > 5 else "")))
        if r["listed_passes"]:
            print("    LISTED BUT PASSED, take off scripts/ci/%s: %s" % (NOT_JUDGED.name, " ".join(r["listed_passes"])))
        for d in r["detail"][:show]:
            print("    | " + d.replace("\n", "\n    | "))
        if len(r["detail"]) > show:
            print("    ... %d more in the log" % (len(r["detail"]) - show))
    ended = [r["build_rc"] or (r["build_rc"] == 0 and r["test_rc"] is not None and not verdict(r).startswith("DID")) for r in runs]
    if len(runs) < len(want) or not ended[-1]:
        print("%-34s NO RESULT: %d of %d commits ran to the end" % (name, sum(map(bool, ended)), len(want)))
        return 2
    if not runs[-1]["build_rc"] and unmatched(text, want[-1]):
        print("%-34s NO RESULT: no test ran, or none ubuntu can judge, for %s" % (name, ", ".join(unmatched(text, want[-1]))))
        return 2
    if red:
        filters = re.search(r"(?m)^##RS filter (.*)$", text)
        failed = [f for f in filters.group(1).split() if any(f in n for n in runs[0]["names"])] if filters else []
        ok = (verdict(runs[0]) == "RED" and filters and failed == filters.group(1).split()
              and verdict(runs[1]) == "green")
        print("%-34s red-then-green: %s" % (name, "PROVEN" if ok else "NOT PROVEN"))
        return 0 if ok else 1
    return 0 if verdict(runs[-1]) == "green" else 1


NOT_JUDGED_WORDS = ("no ", "did not run")  # how in_words() begins when it cannot say pass or fail


def in_words(name, text, run, want):
    """(did the suite pass at the last commit of `want`?, what became of it there, in a few words)"""
    runs = parse(text) if text and text.startswith("##RS run %s job %s\n" % (run, name)) else []
    if [r["commit"] for r in runs] != want:
        return False, "no result"
    last, what = runs[-1], verdict(runs[-1])
    also = "; " + aside(last) if aside(last) else ""
    if last["stopped"]:
        return False, last["stopped"] + ("; running then: " + " ".join(last["running"]) if last["running"] else "")
    if what == "RED":
        return False, ("%d failed" % len(last["names"]) if last["names"] else last["short"] or "failed") + also
    if what == "green" and unmatched(text, want[-1]):
        return False, "no test judged"
    return what == "green", what.lower() + also * (what == "green")


def judge(folder, linux, mac, run, want):
    """One line for all suites of a run, from its logs: what the check `pr-suites` (pr_suites.py) says of them.
    RED when a suite failed; NO RESULT when none did but one was not judged (GitHub had no machine, or its log is lost)."""
    logs = read_logs(folder)
    bad, good, red = [], [], False
    # A job without `suites` is a request from a script older than 2026-12-22: it is the suite.
    for name, asked in {suite_of(s["id"]): s.get("filter") or "" for j in linux + mac for s in j.get("suites") or [j]}.items():
        text = logs.get(name)
        if text and asked not in re.findall(r"(?m)^##RS filter (.*)$", text)[:1]:
            bad.append(("%s: ran other tests than asked" % name, ""))
            red = True
            continue
        if text and not report(name, text, run, want, 0):
            good.append((name, in_words(name, text, run, want)[1].partition("; ")[2]))
            continue
        ok, what = in_words(name, text, run, want)
        what, _, also = what.partition("; ")
        bad.append(("%s: %s" % (name, "red-then-green not proven" if ok else what), also))
        red = red or ok or not what.startswith(NOT_JUDGED_WORDS)
    word, between, said = ("RED" if red else "NO RESULT", "; ", bad) if bad else ("green", ", ", good)
    if not said:
        return "NO RESULT nothing ran"
    line = word + " " + between.join(suite + (" (%s)" % also if also else "") for suite, also in said)
    if len(line) > 200:  # the suites come first: one number for all of them instead of each one's words
        left_out = sum(int(n) for _, also in said for n in re.findall(r"(\d+) (?:known|listed) ", also))
        line = word + (" (%d listed tests not judged) " % left_out if left_out else " ") + between.join(suite for suite, _ in said)
    return line if len(line) <= 200 else line[:197] + "..."


def status_name(text):
    """"hosted rustkit-css", "hosted rustkit-css on macOS", "hosted rustkit-css: one two": what this log is of. Other
    tests or another system never share a name; the order of the filters makes no difference. scripts/gate/group.py knows
    these statuses by their first word."""
    system, crate, asked = re.search(r"\A.*\n##RS os (\S+) crate (\S+)\n##RS filter (.*)", text).groups()
    asked = " ".join(sorted(set(asked.split())))
    name = "hosted " + crate + (" on macOS" if system == "macOS" else "") + (": " + asked if asked else "")
    return name if len(name) <= 200 else name[:191] + " " + hashlib.sha1(asked.encode()).hexdigest()[:8]


def post(sha, name, text, run, want):
    """The suite's verdict as a commit status on the commit it is about, where the merge tool sees it. The run's own
    checks hang on develop's tip, whatever it tested. A later run of the same tests replaces it. Nothing is said of a
    commit that was not judged: no test ran, or the log is lost or cut short before the build ended."""
    ok, what = in_words(name, text, run, want)
    if what.startswith(NOT_JUDGED_WORDS):
        return
    context = status_name(text)
    # An older run that is read late must not replace a newer one's.
    newer = [u for u in gh("api", "--paginate", "repos/%s/commits/%s/statuses?per_page=100" % (REPO, sha), "--jq",
                           ".[]|[.context,.target_url]|@json", fatal=False).splitlines()
             for c, u in [json.loads(u)] if c == context and int((re.findall(r"/runs/(\d+)", u or "") or [0])[0]) > int(run)]
    if newer:
        print("%-34s not posted on %s: a newer run of the same tests has" % (name, sha[:9]))
        return
    told = gh("api", "-X", "POST", "repos/%s/statuses/%s" % (REPO, sha), "-f", "state=" + ("success" if ok else "failure"),
              "-f", "context=" + context, "-f", "description=" + what[:140],
              "-f", "target_url=https://github.com/%s/actions/runs/%s" % (REPO, run), "--jq", ".state", fatal=False)
    if not told:
        print("%-34s its verdict could not be posted on %s" % (name, sha[:9]))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("target", nargs="?")
    p.add_argument("suites", nargs="*")
    p.add_argument("--red", help="commit where the named tests must fail")
    p.add_argument("--attach", help="run id")
    p.add_argument("--no-wait", action="store_true")
    p.add_argument("--mac-reason", help="why a suite needs a macOS runner; required for one")
    p.add_argument("--show", type=int, default=10, help="failures printed in full per suite")
    p.add_argument("--out", help="folder for the logs; each call makes its own inside")
    p.add_argument("--ref", default=os.environ.get("REMOTE_SUITES_REF", "develop"), help="branch the workflow is read from")
    a = p.parse_intermixed_args()
    expected = set()
    job_of, again = {}, set()  # {suite: its job}; the ids of jobs that were started again and so have a newer one
    if a.attach:
        run = a.attach
    else:
        if not a.target or not a.suites:
            p.error("a branch and at least one crate")
        sha = lambda rev: gh("api", "repos/%s/commits/%s" % (REPO, rev), "--jq", ".sha").strip()  # noqa: E731
        jobs = plan(a.suites)
        job_of = {suite_of(s["id"]): j["id"] for js in jobs.values() for j in js for s in j["suites"]}
        expected = set(job_of)
        if a.red and not all(s["filter"] for js in jobs.values() for j in js for s in j["suites"]):
            p.error("--red needs <crate>:<test>")
        if jobs["mac"] and not a.mac_reason:
            p.error("%s would run on macOS, the scarcest runners, which the PR checks need: give --mac-reason, or use "
                    "@linux, a test filter or Aftermath" % ", ".join(s["id"] for j in jobs["mac"] for s in j["suites"]))
        label = a.target
        if re.fullmatch(r"[0-9a-f]{7,40}", label):  # a commit that is a branch's head counts as that branch
            at = gh("api", "repos/%s/commits/%s/branches-where-head" % (REPO, label), "--jq", ".[].name").split()
            label = at[0] if len(at) == 1 else label
        label = label[:60]
        key = hashlib.sha1(json.dumps(sorted(expected)).encode()).hexdigest()[:8]
        wait_for_room(label, None if a.red else key)
        tag = "%s %s k=%s%s" % (label, uuid.uuid4().hex[:8], key, " mac: " + re.sub(r"[^\w .,:-]", "", a.mac_reason)[:60]
                                if jobs["mac"] else "")
        head, red = sha(a.target), sha(a.red) if a.red else ""
        have = gh("api", "repos/%s/actions/caches?key=rs1-&per_page=100" % REPO, "--jq",
                  '.actions_caches[]|select(.ref=="refs/heads/%s")|.key' % a.ref)
        seed = [name for name, system in (("linux", "Linux"), ("mac", "macOS"))
                if jobs[name]
                and not re.search(r"(?m)^rs1-%s-.*-%s$" % (system, time.strftime("%Y%m%d", time.gmtime())), have)]
        gh("workflow", "run", WORKFLOW, "-R", REPO, "--ref", a.ref, "-f", "sha=" + head, "-f", "red=" + red,
           "-f", "tag=" + tag, "-f", "seed=" + " ".join(seed), *(x for name in jobs for x in (
               "-f", name + "=" + json.dumps(jobs[name], separators=(",", ":")))), tries=1)
        run = ""
        for _ in range(20):
            time.sleep(3)
            run = gh("run", "list", "-R", REPO, "-w", WORKFLOW, "-e", "workflow_dispatch", "-L", "30", "--json",
                     "databaseId,displayTitle", "--jq",
                     '.[]|select(.displayTitle|contains("%s"))|.databaseId' % tag).strip()
            if run:
                break
        if not run:
            die("the run did not appear; look for '%s' in the Actions tab" % tag)
        print("%s at %s: https://github.com/%s/actions/runs/%s" % (a.target, head[:9], REPO, run), flush=True)
        if not red:
            cancel_replaced(label, key, run)
        if a.no_wait:
            return 3
    title = gh("api", "repos/%s/actions/runs/%s" % (REPO, run), "--jq", ".display_title")
    named = re.search(r" sha=([0-9a-f]{40}) red=([0-9a-f]{40})?\s*$", title)
    if not named:
        die("run %s does not name the commit it tests" % run)
    want = [c for c in (named.group(2), named.group(1)) if c]
    if not a.attach and want != [c for c in (red, head) if c]:
        die("run %s tests %s, not what was asked for" % (run, " ".join(want)))
    while True:
        jobs = [j for line in gh("api", "--paginate", "repos/%s/actions/runs/%s/jobs?per_page=100" % (REPO, run),
                                 "--jq", ".jobs[]|[.name,.status,.conclusion,.id]|@json").splitlines()
                for j in [json.loads(line)] if not j[0].startswith(NO_SUITE) and j[2] != "skipped"]
        if jobs and all(j[1] == "completed" and j[3] not in again for j in jobs):
            new = set() if again else start_again(run, jobs)
            if new == set():
                break
            again = new or set()
        if not jobs and gh("api", "repos/%s/actions/runs/%s" % (REPO, run), "--jq", ".status").strip() == "completed":
            print("DID NOT RUN: %s" % (", ".join(sorted(expected)) or "no suite job in this run"))
            return 2
        time.sleep(POLL_S)
    if a.out:
        Path(a.out).mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix="remote-suites-%s-" % run, dir=a.out))  # always new: never an older run's log
    gh("run", "download", run, "-R", REPO, "-D", str(out), fatal=False)  # a log that is missing is reported below
    worst = 0
    unserved = {j[0] for j in jobs if no_machine(j)}
    logs = read_logs(out)
    for name in sorted(expected | set(logs)):
        if expected and name not in expected:
            print("%-34s NO RESULT: a log nobody asked for" % name)
            worst = 2
        elif name in logs:
            worst = max(worst, report(name, logs[name], run, want, a.show))
            post(want[-1], name, logs[name], run, want)
        else:
            print("%-34s %s" % (name, "NO MACHINE: it never started" if job_of.get(name) in unserved
                                else "DID NOT RUN (see the run)"))
            worst = 2
    if unserved:
        print("NO MACHINE for %s: GitHub had none free. Not a failure and not a pass: run it later or on aftermath" %
              ", ".join(sorted(unserved)))
        worst = 2
    # With --attach the suites asked for are not known here.
    lost = [j[0] for j in jobs if j[2] != "success" and j[0] not in unserved]
    folders = {d.name for d in out.glob("log-*")} - {"log-judge", "log-verdict"}  # no suite's log; runs from before 2026-12-26 have them
    if lost or len(folders) < len(jobs) - len(unserved):
        print("NO RESULT from every job: %s" % (", ".join(lost) or "a log is missing"))
        worst = 2
    print("logs: %s" % out)
    return worst


if __name__ == "__main__":
    sys.exit(main())
