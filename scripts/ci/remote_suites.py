#!/usr/bin/env python3
"""Run crate suites of a pushed commit on GitHub-hosted runners, wait, and print the results.

  remote_suites.py <branch|sha> <crate>[@mac][:<test filter>] ...    one job per item
  remote_suites.py <branch|sha> --red <rev> <crate>:<test> ...       must FAIL at <rev>, then pass at the branch
  remote_suites.py --attach <run id>                                 wait for / reprint an earlier run

Exit 0: every suite passed (with --red: each also failed at <rev>). 1: a failure. 2: no result for something.
3: started and not waited for (--no-wait). Logs go to a new folder per call, inside --out if given. See .github/workflows/remote-suites.yml.
"""
import argparse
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

REPO = "hiwavebrowser/hiwave-macos"
WORKFLOW = "remote-suites.yml"
# The gate's arguments for crates whose plain `cargo test -p` is not the suite (scripts/gate/stages.py).
ARGS = {"rustkit-engine": "--features headless --lib", "hiwave-app": "--features rustkit",
        "rustkit-flight": "--features enabled"}
MAC = {"hiwave-app", "hiwave-smoke", "rustkit-text", "rustkit-renderer", "rustkit-viewhost", "rustkit-compositor",
       "rustkit-media", "parity-capture"}
# Tests that fail on ubuntu, on a develop that is green on macOS (measured 2026-12-21). Reported apart
# and not counted: ubuntu cannot judge them. By their names it is the fonts; a_system_face_is_probed_off_the_layout_thread
# fails only in some runs, cause unknown. Tests under cfg(macos) do not exist there at all. Use <crate>@mac.
UBUNTU_CANNOT_JUDGE = {"rustkit-layout": {
    "inline_float_tests::a_long_first_run_keeps_its_last_line_open_for_the_next_sibling",
    "inline_float_tests::a_selects_baseline_is_its_centred_text_line_not_its_bottom_less_the_descent",
    "inline_float_tests::bare_control_widths_match_chrome",
    "inline_float_tests::justified_wrapped_lines_fill_the_container_except_the_last",
    "paint_list_tests::one_declared_side_does_not_drop_the_ua_part_of_the_other_sides",
    "paint_list_tests::test_a_styled_drop_down_composes_its_arrow_well_with_author_padding",
    "paint_list_tests::test_an_emoji_label_lifts_a_styled_buttons_line",
    "paint_list_tests::test_negative_half_leading_inline_keeps_the_line_baseline",
    "text::tests::apple_system_is_an_unknown_family_as_in_chrome",
    "text::tests::the_initial_family_is_chromes_default_font",
    "text_relayout_memo_tests::each_key_field_changed_alone_misses_and_answers_as_uncached",
    "word_shape_cache_tests::a_run_longer_than_core_text_kerns_is_shaped_whole",
    "word_shape_cache_tests::a_system_face_is_probed_off_the_layout_thread",
    "word_shape_cache_tests::a_web_face_is_probed_off_the_layout_thread_with_this_threads_fonts",
    "word_shape_cache_tests::a_web_font_under_a_family_name_has_its_own_words",
}}
POLL_S = 120  # every worker shares one API quota (5,000 calls an hour)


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
    mac = where == "mac" or (not at and crate in MAC)
    return mac, {"id": re.sub(r"[^A-Za-z0-9_.-]+", "-", spec), "crate": crate, "args": ARGS.get(crate, ""),
                 "filter": filt}


def parse(text):
    """[{commit, build_rc, build_s, test_rc, test_s, passed, failed, ignored, names, detail}] per tested commit."""
    out = []
    skip = set()
    if "##RS os Linux" in text:
        crate = re.search(r"(?m)^##RS os Linux crate (\S+)", text)
        skip = UBUNTU_CANNOT_JUDGE.get(crate.group(1), set())
    for part in re.split(r"(?m)^##RS commit ", text)[1:]:
        head, _, body = part.partition("\n")
        r = {"commit": head.split()[0], "seed": head.split()[-1], "build_rc": None, "test_rc": None, "build_s": 0,
             "test_s": 0}
        for k, rc, s in re.findall(r"(?m)^##RS (build|test) rc=(\d+) s=(\d+)", body):
            r[k + "_rc"], r[k + "_s"] = int(rc), int(s)
        sums = re.findall(r"(?m)^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", body)
        r["passed"], r["failed"], r["ignored"] = (sum(int(x[i]) for x in sums) for i in range(3))
        r["names"] = sorted(set(re.findall(r"(?m)^test (\S+)(?: - .*)? \.\.\. FAILED", body)))
        # Only when every failure is a named test: a crash or an abort beside them is still RED.
        r["unjudged"] = [n for n in r["names"] if n in skip]
        r["names"] = [n for n in r["names"] if n not in skip]
        complete = r["failed"] == len(r["unjudged"]) and "process didn't exit successfully" not in body
        if r["test_rc"] and r["unjudged"] and not r["names"] and complete:
            r["test_rc"] = 0
        blocks = re.findall(r"(?ms)^---- .*? ----\n.*?(?=^---- |^failures:$)", body)
        blocks = [b for b in blocks if b.split()[1] not in skip]
        if r["build_rc"]:
            blocks = re.findall(r"(?ms)^error.*?(?=^$|^##RS)", body)
        elif r["test_rc"] and not blocks:  # aborted, crashed or did not compile a doctest
            blocks = ["\n".join(body.splitlines()[-25:])]
        r["detail"] = ["\n".join(b.rstrip().splitlines()[:25]) for b in blocks]
        out.append(r)
    return out


def verdict(r):
    if r["build_rc"] is None:
        return "DID NOT RUN"
    if r["build_rc"]:
        return "COMPILE ERROR"
    if r["test_rc"] is None:
        return "TIMED OUT"
    if r["test_rc"]:
        return "RED"
    return "green" if r["passed"] else "DID NOT RUN (no test matched)"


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
        if r["unjudged"]:
            print("    NOT JUDGED: %d tests that also fail on ubuntu on a green develop; use @mac for them" %
                  len(r["unjudged"]))
        for d in r["detail"][:show]:
            print("    | " + d.replace("\n", "\n    | "))
        if len(r["detail"]) > show:
            print("    ... %d more in the log" % (len(r["detail"]) - show))
    if len(runs) < len(want) or verdict(runs[-1]).startswith(("DID", "TIMED")):
        print("%-34s NO RESULT: %d of %d commits ran to the end" % (
            name, sum(verdict(r)[:3] not in ("DID", "TIM") for r in runs), len(want)))
        return 2
    if red:
        ok = verdict(runs[0]) == "RED" and runs[0]["names"] and verdict(runs[1]) == "green"
        print("%-34s red-then-green: %s" % (name, "PROVEN" if ok else "NOT PROVEN"))
        return 0 if ok else 1
    return 0 if verdict(runs[-1]) == "green" else 1


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("target", nargs="?")
    p.add_argument("suites", nargs="*")
    p.add_argument("--red", help="commit where the named tests must fail")
    p.add_argument("--attach", help="run id")
    p.add_argument("--no-wait", action="store_true")
    p.add_argument("--show", type=int, default=10, help="failures printed in full per suite")
    p.add_argument("--out", help="folder for the logs; each call makes its own inside")
    p.add_argument("--ref", default=os.environ.get("REMOTE_SUITES_REF", "develop"), help="branch the workflow is read from")
    a = p.parse_intermixed_args()
    expected = set()
    if a.attach:
        run = a.attach
    else:
        if not a.target or not a.suites:
            p.error("a branch and at least one crate")
        sha = lambda rev: gh("api", "repos/%s/commits/%s" % (REPO, rev), "--jq", ".sha").strip()  # noqa: E731
        items = [item(s) for s in a.suites]
        if a.red and not all(i["filter"] for _, i in items):
            p.error("--red needs <crate>:<test>")
        expected = {i["id"] for _, i in items}
        tag = "%s %s" % (a.target[:60], uuid.uuid4().hex[:8])
        head, red = sha(a.target), sha(a.red) if a.red else ""
        have = gh("api", "repos/%s/actions/caches?key=rs1-&per_page=100" % REPO, "--jq",
                  '.actions_caches[]|select(.ref=="refs/heads/%s")|.key' % a.ref)
        seed = [name for name, system, mac in (("linux", "Linux", False), ("mac", "macOS", True))
                if any(m == mac for m, _ in items)
                and not re.search(r"(?m)^rs1-%s-.*-%s$" % (system, time.strftime("%Y%m%d", time.gmtime())), have)]
        gh("workflow", "run", WORKFLOW, "-R", REPO, "--ref", a.ref, "-f", "sha=" + head, "-f", "red=" + red,
           "-f", "tag=" + tag, "-f", "seed=" + " ".join(seed), *(x for name, mac in (("linux", False), ("mac", True)) for x in (
               "-f", name + "=" + json.dumps([i for m, i in items if m == mac], separators=(",", ":")))), tries=1)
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
                                 "--jq", ".jobs[]|[.name,.status,.conclusion]|@json").splitlines()
                for j in [json.loads(line)] if not j[0].startswith("seed") and j[2] != "skipped"]
        if jobs and expected <= {j[0] for j in jobs} and all(j[1] == "completed" for j in jobs):
            break
        missing = sorted(expected - {j[0] for j in jobs})
        if missing or not jobs:
            if gh("api", "repos/%s/actions/runs/%s" % (REPO, run), "--jq", ".status").strip() == "completed":
                print("DID NOT RUN: %s" % (", ".join(missing) or "no suite job in this run"))
                return 2
        time.sleep(POLL_S)
    if a.out:
        Path(a.out).mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix="remote-suites-%s-" % run, dir=a.out))  # always new: never an older run's log
    gh("run", "download", run, "-R", REPO, "-D", str(out), fatal=False)  # a log that is missing is reported below
    worst = 0
    for name, _, conclusion in sorted(jobs):
        log = out / ("log-" + name) / "log.txt"
        if not log.exists():
            print("%-34s DID NOT RUN (job %s; see the run)" % (name, conclusion))
            worst = 2
            continue
        worst = max(worst, report(name, log.read_text(errors="replace"), run, want, a.show))
    print("logs: %s" % out)
    return worst


if __name__ == "__main__":
    sys.exit(main())
