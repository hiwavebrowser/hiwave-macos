#!/usr/bin/env python3
"""The check `pr-suites`: which crate suites a pull request needs on hosted machines, and whether they all passed.

  pr_suites.py choose            in .github/workflows/pr-suites.yml: is this head asked for, and which suites (outputs)
  pr_suites.py verdict <logs>    there too: exit 0 only when every chosen suite ran and passed; the line names what it did not ask for
  pr_suites.py plan <base> <head> [--repo DIR]     the same choice for any two commits, to look at

The crates are the pre-merge smoke's: those the diff touches and every crate that depends on one (scripts/gate/paths.py).
What is left out here runs in the full check of develop's tip, and the check's summary names it.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "gate")]
import paths  # noqa: E402
import remote_suites as rs  # noqa: E402

CHECK = "pr-suites"
# No hosted Mac is asked: on 2026-12-24 five of twelve such jobs never got a machine. What needs macOS runs on aftermath.
# MAC_ONLY: nothing of it runs on Linux. MAC_PART: some of its tests exist only on macOS, Linux runs the others.
MAC_ONLY = {"hiwave-app", "rustkit-viewhost"}
MAC_PART = {"rustkit-media", "rustkit-text"}
JOB_CRATES = 14  # suites that share one ubuntu machine and its build


def read_plan(repo, base, head):
    """paths.py's plan for the diff, with `linux` (jobs for remote-suites.yml) and what they leave out."""
    # A toolchain of the runner's own: the PR's rust-toolchain.toml would have rustup install one only to read manifests.
    md = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps"], cwd=repo, check=True, text=True,
                                   stdout=subprocess.PIPE, env=dict(os.environ, RUSTUP_TOOLCHAIN="stable")).stdout)
    p = paths.plan(paths.changed(repo, base, head), repo, metadata=md, revs=paths.span(repo, base, head))
    home = {x["name"]: Path(x["manifest_path"]).parent for x in md["packages"]}
    return select(p, {c for c in home if has_tests(home[c])}, engine_tests(home.get("rustkit-engine")))


def has_tests(folder):
    return any(re.search(paths.A_TEST, f.read_text(encoding="utf-8", errors="replace"))
               for f in [*folder.rglob("*.rs"), folder / "Cargo.toml"])


def engine_tests(folder):
    """The engine's integration tests that open no window: remote_suites.py runs only its library's tests."""
    return sorted(f.stem for f in (folder / "tests").glob("*.rs") if not f.stem.startswith("macos_")) if folder else []


def select(p, tested, engine):
    crates = {s["crate"] for s in p["suites"]}
    edited = set(p["edited"])
    run = crates & tested
    small = sorted(run - MAC_ONLY - {"rustkit-engine"})
    groups = [small[i::-(-len(small) // JOB_CRATES)] for i in range(-(-len(small) // JOB_CRATES))]
    if "rustkit-engine" in run and not groups:
        groups = [[]]
    linux = []
    for n, group in enumerate(groups):
        jobs = rs.plan([c + "@linux" for c in group])["linux"] if group else [
            {"id": "", "log": "", "draws": False, "suites": []}]
        for j in jobs:
            if n == 0 and engine and "rustkit-engine" in run:
                j["suites"].append({"id": "rustkit-engine-tests@linux", "crate": "rustkit-engine", "filter": "",
                                    "args": " ".join(["--features headless"] + ["--test " + t for t in engine])})
                j["draws"] = True
            linux.append(dict(j, id="small-%d" % (n + 1), log="small-%d" % (n + 1)))
    if "rustkit-engine" in run:
        linux += rs.plan(["rustkit-engine@linux"])["linux"]
    return {"linux": linux, "edited": sorted(edited), "aftermath": sorted(run & MAC_ONLY & edited), "aftermath_part": sorted(run & MAC_PART & edited),
            "later": sorted((run & MAC_ONLY) - edited), "part": sorted((run & MAC_PART) - edited), "testless": sorted((crates & edited) - tested),
            "node": "css-census" in run,
            "window": sorted(edited & {"rustkit-engine", "rustkit-viewhost"})}


def passed_review(reviews, head):
    """Whether a reviewer of ours passed this very head and none failed it: the text, never the label (scripts/gate/group.py).
    Anyone can review a public repository's PR: only the repository's own people count, and no automation's review."""
    said = [(r["body"] or "").split("\n", 1)[0] for r in reviews if r["state"] != "DISMISSED"
            and r["author_association"] in ("OWNER", "MEMBER", "COLLABORATOR") and (r["user"] or {}).get("type") == "User"
            and "CURSOR_AUTOMATION" not in (r["body"] or "")]
    said = [s for s in said if re.search(r"\bR2 (PASS|FAIL)\b", s) and head[:7] in s]
    return bool(said) and not any("FAIL" in s for s in said)


def pages(path, key=""):
    """A list from GitHub, all pages. No answer ends the job: the check is then missing or red, never green."""
    return [json.loads(x) for x in rs.gh("api", "--paginate", path, "--jq", ".%s[]|@json" % key).splitlines()]


def left_out(r):
    """The tests of this result that Linux could not judge."""
    return sorted(set(r["unjudged"]) | set(r["absent"]))


def green_in(folder, run, head, asked):
    """{suite id: tests not judged} of the suites of `asked` that this run's logs show green at `head`, whole and with
    the same arguments; None for one it ran with another result."""
    out = {}
    for name, text in rs.read_logs(folder).items():
        runs = rs.parse(text) if text.startswith("##RS run %s job " % run) else []
        about = re.search(r"\A.*\n##RS os (\S+) crate (\S+)\n##RS filter *\n", text)
        for s in asked if about and runs and runs[-1]["commit"] == head else []:
            said = re.findall(r"(?m)^##RS args (.*)$", text.rpartition("\n##RS commit ")[2])
            system = "macOS" if s["id"].endswith("@mac") else "Linux"
            if about.groups() == (system, s["crate"]) and said and {" ".join(x.split()) for x in said} == {s["args"]}:
                out[s["id"]] = left_out(runs[-1]) if rs.in_words(name, text, run, [r["commit"] for r in runs])[0] else None
    return out


def already_green(head, asked):
    """{suite id: {run, left}} of the suites somebody ran at this head with remote_suites.py, when the newest such run is
    green. Neither a status nor a review is believed: the run must be one of develop's own workflow, which only people
    who can write here can start, and its logs are judged again."""
    since = time.strftime("%Y-%m-%d", time.gmtime(time.time() - 4 * 86400))  # logs are kept for five days
    runs = [r for r in pages("repos/%s/actions/workflows/%s/runs?event=workflow_dispatch&branch=develop&status=completed"
                             "&created=%%3E%%3D%s&per_page=100" % (rs.REPO, rs.WORKFLOW, since), "workflow_runs")
            if " sha=%s " % head in r["display_title"] and r["event"] == "workflow_dispatch" and r["head_branch"] == "develop"
            and r["head_repository"]["full_name"] == rs.REPO and r["path"].split("@")[0] == ".github/workflows/" + rs.WORKFLOW]
    out = {}
    for r in sorted(runs, key=lambda r: r["id"]):
        with tempfile.TemporaryDirectory() as d:
            rs.gh("run", "download", str(r["id"]), "-R", rs.REPO, "-p", "log-*", "-D", d, fatal=False)
            for suite, left in green_in(d, r["id"], head, asked).items():
                out.pop(suite, None)
                if left is not None:
                    out[suite] = {"run": r["id"], "left": left}
    return out


def without(jobs, done):
    """The jobs less the suites that are done; an engine suite in parts is one suite."""
    jobs = [dict(j, suites=[s for s in j["suites"] if rs.suite_of(s["id"]) not in done]) for j in jobs]
    return [j for j in jobs if j["suites"]]


def output(**values):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as f:
        for k, v in values.items():
            f.write("%s=%s\n" % (k, v))


def choose():
    e = os.environ
    head, pr = e["HEAD_SHA"], e["PR"]
    if e["HEAD_REPO"] != rs.REPO:
        print("the head is in another repository: nothing to run")
        return output(go="false")
    if not passed_review(pages("repos/%s/pulls/%s/reviews?per_page=100" % (rs.REPO, pr)), head):
        print("no R2 PASS at %s: nothing to run" % head[:9])
        return output(go="false")
    # Once per head: a second pass or a change out of draft repeats the result. `gh run rerun` is a wish to run again.
    before = [c for c in pages("repos/%s/commits/%s/check-runs?check_name=%s&filter=all&per_page=100" % (rs.REPO, head, CHECK),
                                "check_runs")
              if c["app"]["slug"] == "github-actions" and c["name"] == CHECK and c["conclusion"] in ("success", "failure")]
    if before and e["GITHUB_RUN_ATTEMPT"] == "1":
        last = max(before, key=lambda c: c["started_at"])
        print("already judged at this head: %s %s" % (last["conclusion"], last["html_url"]))
        return output(go="true", linux="[]", plan=json.dumps({"before": last["conclusion"], "url": last["html_url"]}))
    p = read_plan(Path(e["TREE"]), e["BASE_SHA"], head)
    asked = {rs.suite_of(s["id"]): dict(s, id=rs.suite_of(s["id"])) for j in p["linux"] for s in j["suites"]}
    p["done"] = already_green(head, asked.values()) if asked else {}
    p["crates"] = {n: s["crate"] for n, s in asked.items() if n in p["done"]}
    p["linux"] = without(p["linux"], p["done"])
    print(json.dumps(p, indent=1))
    output(go="true", linux=json.dumps(p.pop("linux")), plan=json.dumps(p))


def elsewhere(plan):
    """What of the PR's own crates only aftermath can run: the end of the line, "" when nothing."""
    names = plan["aftermath"] + ["%s's macOS-only tests" % c for c in plan["aftermath_part"]]
    runs = "runs" if len(names) == 1 and plan["aftermath"] else "run"
    return " | %s: %s on aftermath, not here" % (", ".join(names), runs) if names else ""


def verdict(folder, plan, linux, run, head):
    """(green?, the line, the summary's other lines)"""
    if "before" in plan:
        return plan["before"] == "success", "%s: judged before at this head, %s" % (plan["before"], plan["url"]), []
    more = ["No test in %s." % ", ".join(plan["testless"])] if plan["testless"] else []
    if plan["later"]:
        more.append("Only in the full check of develop: the suites of %s (macOS, not changed here)." % ", ".join(plan["later"]))
    if plan["part"]:
        more.append("Only in the full check of develop: the macOS-only tests of %s (not changed here)." % ", ".join(plan["part"]))
    if plan["node"]:
        more.append("Only in the full check of develop: css-census's node_tools test (needs Playwright's Chromium).")
    if plan["window"]:
        more.append("Only in the full check of develop: the window tests of %s." % ", ".join(plan["window"]))
    done = plan.get("done", {})
    if not linux and not done:
        return True, "green: no suite needed" + (" here" + elsewhere(plan) if elsewhere(plan) else ""), more
    line = rs.judge(folder, linux, [], run, [head]) if linux else "green nothing left to run"
    if done:
        line += " | %d suites were green at this head before" % len(done)
        more.append("Not run again, green at this head before: %s." % ", ".join("%s (run %s)" % (n, d["run"]) for n, d in sorted(done.items())))
    left = [(plan["crates"][n], d["left"]) for n, d in done.items()]
    for _, text in sorted(rs.read_logs(folder).items()):
        crate = re.search(r"(?m)^##RS os \S+ crate (\S+)", text)
        left += [(crate.group(1) if crate else "", left_out(r)) for r in rs.parse(text)[-1:]]
    own, others = {}, 0
    for crate, names in left:
        if crate in plan["edited"]:
            own.setdefault(crate, []).extend(names)
        else:
            others += len(names)
    count = others + sum(map(len, own.values()))
    if count:
        more.append("Linux cannot judge %d tests of these suites: only the full check of develop does. %d belong to crates "
                    "this PR changes:" % (count, count - others))
        more += ["- %s (%d): %s" % (c, len(t), " ".join(t)) for c, t in sorted(own.items()) if t]
    return line.startswith("green "), line + (" | %d tests not judged on Linux" % count if count else "") + elsewhere(plan), more


def main():
    what = sys.argv[1:2]
    if what == ["choose"]:
        choose()
        return 0
    if what == ["verdict"]:
        e = os.environ
        ok, line, more = verdict(sys.argv[2], json.loads(e["PLAN"]), json.loads(e["LINUX"]), e["GITHUB_RUN_ID"], e["HEAD_SHA"])
        with open(e["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write("\n\n".join([("**%s**" % line)] + [m for m in more if not m.startswith("- ")]
                                + ["\n".join(m for m in more if m.startswith("- "))]) + "\n")
        print("\n".join(more))
        print(("::notice::" if ok else "::error::") + line)  # shown on the check's page
        return 0 if ok else 1
    if what == ["plan"] and len(sys.argv) in (4, 6):
        print(json.dumps(read_plan(Path(sys.argv[5] if len(sys.argv) == 6 else "."), *sys.argv[2:4]), indent=1))
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
