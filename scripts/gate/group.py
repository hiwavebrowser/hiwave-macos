#!/usr/bin/env python3
"""A group check: one full check (smoke.py, suites and window phase) for develop plus several reviewed PRs in one test tree.

    group.py cut g7 2152 2157 2272:test [--window --queue --post]     run from the tools checkout on the build machine
    group.py cut g8 2174 2199 --on g7 ...                    test it on develop plus g7, which waits, runs or is green and not merged yet
    group.py cut g8 2295 2296 --share PATH [--share PATH]    these two or more members may change this file; the group's file and statuses say who does
    group.py cut g9 2290 2301 --hosted-red-ok "2290=REASON"    a suite is red on a hosted machine there (Linux's fonts, say); the group's file keeps the reason
    group.py cut g8 2301 ...                                 one alone: a large or risky PR, tested on develop's tip and not at its own old base
    group.py back g7 [--post]                                its job is gone (killed): give the members their own checks back

`cut` keeps a PR out when its reviews or CI are not finished, it conflicts, or it touches a file a member before it touches (but see `exempt` and --share);
with --queue it queues the job and parks the members' own checks. A member whose own check was red may be in: it is found. A PR with a window or picture condition of its own is for
the caller to leave out; --window runs the whole real-window SMOKE set whatever the paths ask for. The job merges the members onto develop's tip in that order (a head that moved, or conflicts by now,
is out) and runs the check. The group merges whole, in order, or not at all:
  green   groups/green/<name>.json (base, tree, commit, members with full heads, files), then `aftermath-smoke` on each head;
  red     the failed tests alone run on smaller sets of members (`find`, a lane job of its own); the PRs that fail them alone,
          twice, are red, and the rest gets a new full check as g7b;
  else    (a red window phase, a crash, tests that pass on the second run, no single member to blame) nobody is judged:
          each member's own check goes back in the queue.
A repair of what was red needs no second whole check (`cut g7b ... --after g7`): the same commit of develop, the members' heads of
now, and of the suites only those run again that were red or that the difference between the two trees can change, by the rules every
PR's check goes by (paths.py: the changed crates and all that use them). A change to files under one crate's tests/ alone runs that
crate's suites. Startup and the window phase always run, on the new tree. The green file's `after` says what ran where, the statuses say "suites from g7".
A group cut on another (--on) may merge only after all of that one; when that one ends red, it is void, green or not: its members get their own checks back.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import paths  # noqa: E402
import smoke  # noqa: E402
import smoke_poll  # noqa: E402

NAME = re.compile(r"^g\d+[a-z]?$")
MOST = 5   # of one subject, so that a red group is read by one owner (2026-12-24)
KINDS = ("full", "squash", "test")   # for the merge tool: squash lands as one commit; test needs no r1-clear
AGAIN_S = 10   # before a green status that GitHub did not take is sent again
TESTS = re.compile(r"(^|/)tests?/|_tests?\.(rs|py)$|(^|/)test_[^/]*\.py$|^docs/")   # all that a PR:test may change
NEED = ["script-guards (%d)" % i for i in range(4)] + ["f1-test-compile"]
HOSTED = "hosted "   # how the names of remote_suites.py's statuses begin
FIELDS = """state isDraft isCrossRepository baseRefName headRefOid labels(first:50){nodes{name}} reviews(last:100){nodes{author{login} state body}} commits(last:1){nodes{commit{statusCheckRollup{
 contexts(first:100){pageInfo{hasNextPage} nodes{__typename ... on CheckRun{name conclusion status startedAt checkSuite{workflowRun{workflow{name}}}} ... on StatusContext{context state}}}}}}}"""


def folder() -> Path:
    return Path(os.environ.get("GATE_STATE_DIR") or Path.home() / "repos/gate-state") / "groups"


def write(path: Path, d: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name("%s.%d.tmp" % (path.name, os.getpid()))   # two groups' jobs may write one file at the same moment
    tmp.write_text(json.dumps(d, indent=1) + "\n")
    tmp.rename(path)


# ------------------------------------------------------------------ who may be in it

def our_r2(p: dict) -> str:
    """What our own reviewers' R2 says of this very head: "" (passed, and none failed it) or why not. The label is not asked: the
    stamp bot takes it off for reasons of its own. A review counts when its author can write here (`ask` looks), nobody dismissed it, and its first line names the head."""
    said = [(r["body"] or "").split("\n", 1)[0] for r in p["reviews"]["nodes"]
            if r["writes"] and r["state"] != "DISMISSED" and not (r["author"] or {"login": "cursor"})["login"].startswith("cursor")]
    said = [l for l in said if re.search(r"\bR2 (PASS|FAIL)\b", l) and p["headRefOid"][:7] in l]
    return "R2 FAIL at this head" if any("FAIL" in l for l in said) else "" if said else "no R2 PASS at this head"


def hosted_red(p: dict) -> list[str]:
    """What is red on Linux or a hosted Mac at this head: scripts/ci/remote_suites.py's suites (statuses "hosted <suite>") and `pr-suites`."""
    roll = (p["commits"]["nodes"][0]["commit"] or {}).get("statusCheckRollup") or {"contexts": {"nodes": []}}
    return sorted(c["context"][len(HOSTED):] for c in roll["contexts"]["nodes"]
                  if (c.get("context") or "").startswith(HOSTED) and c.get("state") in ("FAILURE", "ERROR")) + \
        ["pr-suites"] * (pr_suites(roll["contexts"]["nodes"]) == "FAILURE")


def of_pr_suites(c: dict) -> bool:
    return (((c.get("checkSuite") or {}).get("workflowRun") or {}).get("workflow") or {}).get("name") == "PR suites"


def pr_suites(checks: list) -> str:
    """The word of the newest `pr-suites` check at this head, "" when there is none: an older one, red or green, counts no more.
    A run nobody asked anything of leaves skipped jobs only. As pr_suites() in the merge tool."""
    mine = [c for c in checks if of_pr_suites(c) and (c["name"] == "pr-suites" or c.get("conclusion") != "SKIPPED")]
    if any(c.get("status") != "COMPLETED" or not c.get("startedAt") for c in mine):
        return "PENDING"
    last = max(mine, key=lambda c: (c["startedAt"], c["name"] != "pr-suites"), default=None)
    if last and last["name"] != "pr-suites":   # its verdict is still to come, or never comes
        return "CANCELLED" if last["conclusion"] == "CANCELLED" else "PENDING"
    return (last["conclusion"] or "PENDING") if last else ""


def unfinished(p: dict, kind: str, taken: list = ()) -> str:
    """Why this PR may not be in a group ("" when it may): the merge tool's own conditions, less the check itself. taken: the
    red hosted suites that somebody gave a reason for (--hosted-red-ok); the group's own run judges the same suites."""
    labels = {l["name"] for l in p["labels"]["nodes"]}
    roll = (p["commits"]["nodes"][0]["commit"] or {}).get("statusCheckRollup") or {"contexts": {"nodes": [], "pageInfo": {}}}
    if p["state"] != "OPEN" or p["isDraft"] or p["baseRefName"] != "develop" or p["isCrossRepository"]:
        return "not an open, ready PR on develop from this repository"
    if "no-check" in labels:
        return "is labelled no-check"
    why = our_r2(p) or ("no r1-clear" if kind != "test" and "r1-clear" not in labels else "")
    if why:
        return "reviews not finished (%s)" % why
    if roll["contexts"]["pageInfo"].get("hasNextPage"):
        return "more than 100 checks"
    by = {}
    for c in roll["contexts"]["nodes"]:
        name = c.get("name") or c.get("context")
        # not "draft:", a draft's placeholder (the real checks have their own names); "hosted" ones are looked at below
        if not name.startswith(("draft:", HOSTED)) and not of_pr_suites(c):
            by.setdefault(name, set()).add(c.get("conclusion") or c.get("state") or "PENDING")
    if "SUCCESS" in by.pop(smoke.CONTEXT, set()):
        return "has a green check already"
    by = {n: (v - {"SKIPPED", "CANCELLED"} or v) for n, v in by.items()}
    open_ = sorted(n for n, v in by.items() if v - {"SUCCESS", "NEUTRAL", "SKIPPED"}) + [n for n in NEED if "SUCCESS" not in by.get(n, set())]
    suites = pr_suites(roll["contexts"]["nodes"])
    if suites not in ("", "SUCCESS", "FAILURE"):   # a red one is among hosted_red
        open_.append("pr-suites (%s)" % suites)
    if open_:
        return "CI not green: %s" % ", ".join(dict.fromkeys(open_))
    red_ = [s for s in hosted_red(p) if s not in taken]
    return "red on a hosted machine: %s (--hosted-red-ok PR=REASON takes it)" % ", ".join(red_) if red_ else ""


def ask(prs: list[int]) -> dict:
    """{pr: its state on GitHub}; raises when GitHub does not answer."""
    owner, repo = smoke.REPO_SLUG.split("/")
    q = "query={repository(owner:\"%s\",name:\"%s\"){%s}}" % (owner, repo, " ".join("p%d:pullRequest(number:%d){%s}" % (n, n, FIELDS) for n in prs))
    r = subprocess.run(["gh", "api", "graphql", "-f", q], capture_output=True, text=True, timeout=120)
    if r.returncode:
        raise RuntimeError("GitHub did not answer: %s" % r.stderr.strip()[:100])
    d = json.loads(r.stdout)["data"]["repository"]
    said, may = [r for n in prs for r in d["p%d" % n]["reviews"]["nodes"]], {}
    for r in said:
        who = (r["author"] or {}).get("login")
        if who and "R2 " in (r["body"] or "").split("\n", 1)[0] and who not in may:
            may[who] = can_write(who)
        r["writes"] = may.get(who, False)
    return {n: d["p%d" % n] for n in prs}


def can_write(login: str) -> bool:
    """This person may push to the repository: anyone can review a public one, and COLLABORATOR may mean read only."""
    r = subprocess.run(["gh", "api", "repos/%s/collaborators/%s/permission" % (smoke.REPO_SLUG, login), "--jq", ".permission"], capture_output=True, text=True, timeout=60)
    if r.returncode and "404" not in r.stderr:   # 404: no such user, as for an app's name
        raise RuntimeError("GitHub did not answer: %s" % r.stderr.strip()[:100])
    return not r.returncode and r.stdout.strip() in ("admin", "maintain", "write")


def merge(wt: Path, onto: str, head: str) -> str | None:
    """The commit that merges head onto `onto` (in the object store only), or None on a conflict."""
    r = subprocess.run(["git", "-C", str(wt), "merge-tree", "--write-tree", onto, head], capture_output=True, text=True)
    if r.returncode not in (0, 1):
        raise RuntimeError("git merge-tree: %s" % r.stderr.strip()[:200])
    return None if r.returncode else smoke.git(wt, "-c", "user.name=group-check", "-c", "user.email=group-check@localhost", "commit-tree",
                                               r.stdout.split("\n", 1)[0], "-p", onto, "-p", head, "-m", "group check: %s" % head[:8])


NOTES = "third_party/boa_engine/PATCHES.md"        # the list of our changes to Boa: text, one entry each
MODULES = "crates/rustkit-engine/src/lib.rs"      # nearly every engine PR adds the `mod` line of its tests here
MOD = re.compile(r"^(pub(\([\w: ]+\))? )?mod \w+;( *//.*)?$")
CFG, TEST = re.compile(r"^#\[cfg\([^\[\]]*\)\]$"), re.compile(r"^#\[cfg\((test|all\(test, [^\[\]]*\))\)\]$")   # one attribute, nothing after it
PATH = re.compile(r'^#\[path = "tests/\w[\w/]*\.rs"\]$')


def without_mods(text: str, tests_only: bool = False) -> list[str]:
    """The lines that are left without blank lines, comments and the `mod x;` lines with their one-line #[cfg]s; a
    #[path = "tests/..."] is part of its `mod` when a #[cfg] that asks for `test` is there too. tests_only: only the `mod` lines that have such a #[cfg]."""
    out, attrs = [], []
    for l in text.splitlines():
        s = l.strip()
        if not s or s.startswith("//"):
            continue
        attrs.append(l)
        if s.startswith("#["):
            continue
        above = [a.strip() for a in attrs[:-1]]
        if not (MOD.match(s) and all(CFG.match(a) or PATH.match(a) for a in above)
                and (any(map(TEST.match, above)) or not (tests_only or any(map(PATH.match, above))))):
            out += attrs
        attrs = []
    return out + attrs


def exempt(wt: Path, base: str, head: str, file: str, tests_only: bool = False) -> bool:
    """The PR's change to this file is one that several members may make: a conflict in it still keeps one out. tests_only: it
    only registers tests."""
    if file != MODULES:
        return file == NOTES
    was, now = (smoke.git(wt, "show", "%s:%s" % (c, file), check=False) for c in (smoke.git(wt, "merge-base", base, head), head))
    return bool(was and now) and without_mods(was, tests_only) == without_mods(now, tests_only)


def choose(wt: Path, base: str, members: list[dict], state: dict, share: list = ()) -> tuple[list[dict], list[tuple[dict, str]], str]:
    """(the members that are in, [(member, why it is out)], the merged commit). `head` is filled in for a new member; one that
    has a head must still have it. share: the files that several members may change; a conflict in one still keeps the later member out."""
    ins, outs, at, taken = [], [], base, {}
    for m in members:
        p = state[m["pr"]]
        head = p["headRefOid"]
        why = "its head moved to %s" % head[:8] if m.get("head") not in (None, head) else unfinished(p, m["kind"], m.get("hosted_red", ()))
        if not why:
            smoke.git(wt, "fetch", "-q", "origin", "pull/%d/head" % m["pr"])
            if smoke.git(wt, "rev-parse", "FETCH_HEAD") != head:
                why = "its head moved just now"
        if not why:
            m = {**m, "head": head}
            files = paths.changed(wt, base, head)
            both = [(f, o["pr"]) for f in files for o in taken.get(f, []) if f not in share and not (exempt(wt, base, head, f) and exempt(wt, base, o["head"], f))]
            code = [f for f in files if m["kind"] == "test" and not (TESTS.search(f) or f == MODULES and exempt(wt, base, head, f, tests_only=True))]
            new = None if both or code else merge(wt, at, head)
            why = "is not tests only (%s): it needs r1-clear" % code[0] if code else "touches %s, as #%d does" % both[0] if both else "" if new else "conflicts with develop or a member before it"
        if why:
            outs.append((m, why))
            continue
        at = new
        for f in files:
            taken.setdefault(f, []).append(m)
        ins.append(m)
    return ins, outs, at


def unnamed(wt: Path, base: str, members: list[dict], share: list) -> dict:
    """{file: PRs}: every file that two of them change and that only --share would let in, also between members that are out."""
    by = {}
    for m in members:
        for f in paths.changed(wt, base, m["head"]):
            if f not in share:
                by.setdefault(f, []).append(m)
    return {f: sorted(m["pr"] for m in ms) for f, ms in by.items() if len(ms) > 1 and not all(exempt(wt, base, m["head"], f) for m in ms)}


def meet(wt: Path, base: str, members: list[dict], share: list) -> dict:
    """{a file of `share`: the members that change it}, where they are two or more"""
    by = {f: [m["pr"] for m in members if f in paths.changed(wt, base, m["head"])] for f in share}
    return {f: prs for f, prs in by.items() if len(prs) > 1}


def met(spec: dict) -> str:
    """For a status: "shared media.rs 2295+2296", or "" """
    return ", ".join("shared %s %s" % (f.rsplit("/", 1)[-1], "+".join(map(str, prs))) for f, prs in (spec.get("shared") or {}).items())


def beneath(wt: Path, name: str, started: bool = True) -> tuple[str, str, dict]:
    """For a group cut on group `name`: (develop's tip, that plus what is not merged yet of the group and of the one it stands on,
    what the green file says of them: {name, tree, members}, or {} once all are merged). Raises when it cannot stand on it."""
    f, green = folder() / (name + ".json"), folder() / "green" / (name + ".json")
    spec = json.loads(f.read_text()) if f.exists() else {"ended": "does not exist"}
    why = spec.get("ended") or ("" if green.exists() else "has no job any more" if not live(name) else "has not started" if started and "tree" not in spec else "")
    if why:
        raise RuntimeError("%s, which it stands on, %s" % (name, why))
    members = [{"pr": m["pr"], "head": m["head"]} for m in (json.loads(green.read_text()) if green.exists() else spec)["members"]]
    state = ask([m["pr"] for m in members])
    moved = ["#%d" % m["pr"] for m in members if state[m["pr"]]["headRefOid"] != m["head"] or state[m["pr"]]["state"] == "CLOSED"]
    if moved:
        raise RuntimeError("%s of %s, which it stands on, moved or was closed" % (", ".join(moved), name))
    if spec.get("on"):
        base, at, below = beneath(wt, spec["on"], started)
    else:   # after GitHub said what is merged: develop must have it
        smoke.git(wt, "fetch", "-q", "origin", "+develop:refs/remotes/origin/develop")
        base = at = smoke.git(wt, "rev-parse", "origin/develop")
        below = {}
    left = [m for m in members if state[m["pr"]]["state"] != "MERGED"]
    for m in left:
        smoke.git(wt, "fetch", "-q", "origin", "pull/%d/head" % m["pr"])
        at = merge(wt, at, m["head"])
        if not at:
            raise RuntimeError("#%d of %s, which it stands on, conflicts with develop" % (m["pr"], name))
    if not (left or below):
        return base, at, {}
    return base, at, {"name": name, "tree": smoke.git(wt, "rev-parse", at + "^{tree}"), "members": below.get("members", []) + members}


# ------------------------------------------------------------------ a repair, after a red (--after)

IN_TESTS = re.compile(r"^crates/([\w-]+)/tests/(?!macos_).+\.rs$")   # macos_*: they open a window
NO_CRATE_READS = re.compile(r"\.md$|^(scripts|\.github|trench)/")   # files that no crate's test reads, unless a source names them


def former(name: str) -> dict:
    """What a new group takes over from group `name`, whose suites all ran and were red here and there. Raises when it cannot."""
    a = Path(os.environ.get("GATE_ARTIFACT_DIR") or folder().parent / "artifacts")
    out = max((f.parent for f in a.glob("smoke%s-*/smoke.json" % name)), key=lambda p: (p / "smoke.json").stat().st_mtime, default=None)
    st = json.loads((out / "smoke.json").read_text()) if out else {}
    spec = st.get("group") or {}
    if not st.get("failed") or not spec.get("tree"):
        raise RuntimeError("%s has no check whose suites ran to the end with a red" % name)
    if spec.get("on") or spec.get("after"):
        raise RuntimeError("%s stands on another group" % name)
    suites = {r["step"]: r["step"][len("test-"):] for r in st["results"] if r["step"].startswith("test-")}
    red_ = {f: suites.get(f.split()[0]) or next((suites[r["step"]] for r in st["results"] if r.get("sharded") and f in r["failed"]), None) for f in st["failed"]}
    if None in red_.values():
        raise RuntimeError("%s was red for more than its tests: %s" % (name, ", ".join(f for f, c in red_.items() if not c)))
    return {"name": name, "tree": spec["tree"], "base": spec["base"], "under": spec["under"], "log": str(out / "logs"), "red": sorted(set(red_.values())),
            "members": [{"pr": m["pr"], "head": m["head"]} for m in spec["members"]],
            "suites": {suites[r["step"]]: r["tests"] for r in st["results"] if r["step"] in suites and suites[r["step"]] not in red_.values()},
            "settled": st.get("settled", []), "args": {s["crate"]: s["args"] for s in st["plan"]["suites"]}}


def rebuilt(wt: Path, a: dict) -> None:
    """Put the former group's tree in this checkout's object store: the same merges give the same tree."""
    at = a["under"]
    for m in a["members"]:
        smoke.git(wt, "fetch", "-q", "origin", m["head"])
        at = at and merge(wt, at, m["head"])
    if not at or smoke.git(wt, "rev-parse", at + "^{tree}") != a["tree"]:
        raise RuntimeError("%s's tree %s cannot be built again" % (a["name"], a["tree"][:8]))


def named(wt: Path, f: str, *less: str) -> bool:
    """Does a source file name this one, as an include or a path it reads? Also yes when git cannot say."""
    return subprocess.run(["git", "-C", str(wt), "grep", "-qF", f.rsplit("/", 1)[-1], "HEAD", "--", "*.rs", "*.toml", *less], capture_output=True).returncode != 1


def own_tests(wt: Path, files: list[str]) -> set:
    """The crates whose own tests/ hold every one of these files, when no other source names a file of them; else none."""
    at = [IN_TESTS.match(f) for f in files]
    if not files or not all(at):
        return set()
    return set() if any(named(wt, f, ":!crates/%s/tests" % m[1]) for f, m in zip(files, at)) else {m[1] for m in at}


def rest(pl: dict, wt: Path, md: dict) -> dict:
    """The whole plan `pl` less the suites that the former group's check showed green and the difference cannot change. The window phase stays."""
    a = smoke.GROUP["after"]
    delta = smoke.git(wt, "diff", "--name-only", "--no-renames", a["tree"], smoke.GROUP["tree"]).splitlines()
    if not delta:
        raise RuntimeError("nothing differs from %s: that would only run its red suite until it passes" % a["name"])
    own = own_tests(wt, delta)
    reach = {f: {s["crate"] for s in paths.plan([f], wt, metadata=md)["suites"]} for f in delta}
    odd = [] if own else [f for f, c in reach.items() if not c and (not NO_CRATE_READS.search(f) or named(wt, f))]   # test data in tools/, docs/, websuite/: many suites read it, the map names none
    crates = {s["crate"] for s in pl["suites"]} if odd else (own or set().union(*reach.values())) | set(a["red"])
    was = a.pop("args")
    suites = [s if s["crate"] in crates or s["crate"] not in a["suites"] or was.get(s["crate"]) != s["args"] else {**s, "args": None} for s in pl["suites"]]   # taken over: the very same command
    ran = [s["crate"] for s in suites if s["args"]]
    smoke.GROUP["after"] = {**a, "delta": delta, "tests_only": bool(own), "again": ran, "suites": {c: n for c, n in a["suites"].items() if c not in ran}}
    smoke.say("after %s, tree %s: %d changed files (%s); again: %s; from %s: %s" % (
        a["name"], a["tree"], len(delta), " ".join(delta[:5]), " ".join(ran), a["log"], " ".join(smoke.GROUP["after"]["suites"])))
    return {**pl, "suites": [s for s in suites if s["args"] or s["window_args"]]}


def taken(spec: dict) -> str:
    """For a status: "suites from g9, same tree but for 1 test file", or "" """
    a = spec.get("after") or {}
    return "suites from %s, same tree but for %d %sfile%s" % (
        a["name"], len(a["delta"]), "test " if a["tests_only"] else "", "" if len(a["delta"]) == 1 else "s") if a.get("suites") and "delta" in a else ""


def search_job(name: str) -> list[Path]:
    """The job that looks for the red member of this group, waiting or set aside."""
    return [f for f in lanes().glob("smk-%s-*-find.cmd*" % name) if f.name.endswith((".cmd", ".cmd.held"))]


def red(spec: dict) -> str:
    """Why the group this one stands on will not merge, or ""."""
    f = folder() / ("%s.json" % (spec.get("on") or {}).get("name"))
    return "void: %s, which it stands on, %s" % (f.stem, json.loads(f.read_text())["ended"]) if f.exists() and "ended" in json.loads(f.read_text()) else ""


def ended(name: str, why: str, enabled: bool) -> None:
    """This group will not merge as it is: a group that stands on it is void. One that waits or runs reads this at its start and at its
    end. This writes first and then looks for green files, `post` writes the green file first and reads this last: one of them sees the other."""
    f = folder() / (name + ".json")
    if f.exists():
        write(f, {**json.loads(f.read_text()), "ended": why})
    for g in sorted((folder() / "green").glob("g*.json")):
        try:
            d = json.loads(g.read_text())
        except FileNotFoundError:   # void already: it stood on one that was dropped just now, or its own end saw the mark
            continue
        if (d.get("on") or {}).get("name") == name:
            void(g, d, enabled)


def note_red(name: str, what: str) -> None:
    """The group's file says what is red as soon as it is."""
    f = folder() / (name + ".json")
    d = json.loads(f.read_text())
    write(f, {**d, "red": d.get("red", []) + [what]})


def void(green: Path, d: dict, enabled: bool) -> None:
    """A green group that stands on a red one: no green file, and the members get their own checks back. May run twice."""
    green.unlink(missing_ok=True)
    for m in d["members"]:
        try:
            single(m).with_suffix(".superseded").rename(single(m))
        except FileNotFoundError:   # it had none, or the other end did it
            pass
    back(d["members"], "%s is %s" % (green.stem, red(d)), enabled)
    ended(green.stem, "is void", enabled)


# ------------------------------------------------------------------ the queue

def lanes() -> Path:
    return smoke.qdir_of() / "lanes"


def single(m: dict) -> Path:
    return lanes() / (smoke_poll.job_name(m["pr"], m["head"]) + ".cmd")


def park(m: dict) -> float | None:
    """Take the member's own check out of the queue; its place (mtime), or None when it had none."""
    f = single(m)
    try:
        at = f.stat().st_mtime
        f.rename(f.with_name(f.name + ".grouped"))
        return at
    except FileNotFoundError:
        return None


def unpark(m: dict) -> bool:
    f = single(m)
    try:
        f.with_name(f.name + ".grouped").rename(f)
        return True
    except FileNotFoundError:
        return False


def drop_parked(m: dict) -> None:
    f = single(m)
    if f.with_name(f.name + ".grouped").exists():
        f.with_name(f.name + ".grouped").rename(f.with_suffix(".superseded"))


def live(name: str) -> bool:
    """A job of this group, or of the rest of it (g7b), waits or runs: its check, its search, or its window phase. A job
    in running/ counts even when its process is dead: after a reboot the lane runner queues it again or closes it (adopt), and only then it is gone.
    One held by hand counts too, for HELD_S (smoke_poll.holds)."""
    q, job = smoke.qdir_of(), re.compile(r"^(smk-|smoke)%s[a-z]?-.*\.cmd$" % re.escape(re.match(r"g\d+", name)[0]))
    if any(job.match(n + ".cmd") and age < smoke_poll.HELD_S for n, age in smoke_poll.holds(q).items()):
        return True
    return any(job.match(f.name) for d in (q, q / "lanes", q / "lanes/running") if d.is_dir() for f in d.iterdir())


def grouped() -> dict:
    """{pr: the group that has it now}"""
    out = {}
    for f in folder().glob("g*.json"):
        if live(f.stem):
            out.update({m["pr"]: f.stem for m in json.loads(f.read_text())["members"]})
    return out


def tell(m: dict, state: str, desc: str, enabled: bool) -> bool:
    """The member's status; False when GitHub did not take it. Never raises: one head must not keep the next from its own."""
    try:
        return smoke_poll.post_status(m["head"], state, desc, enabled) is not False
    except (OSError, subprocess.SubprocessError) as e:
        smoke.say("status for #%d not posted: %s" % (m["pr"], str(e)[:100]))
        return False


def back(members: list[dict], why: str, enabled: bool) -> None:
    """The members' own checks go back to their places in the queue, all of them before the first status; a member without
    one is red until someone queues it. May run twice."""
    for m in members:
        unpark(m)
    for m in members:
        has = single(m).exists() or (lanes() / "running" / single(m).name).exists()
        tell(m, *(("pending", "own check queued again; %s" % why) if has else ("error", "not checked, queue it by itself: %s" % why)), enabled)


def queue(spec: dict, develop: str, enabled: bool, at: float | None = None) -> str:
    """Queue the group's full check; the members' heads say so."""
    ids = hashlib.sha1("".join(m["head"] for m in spec["members"]).encode()).hexdigest()[:8]
    f = folder() / (spec["name"] + ".json")
    write(f, {k: spec[k] for k in ("name", "members", "window", "on", "after", "share", "subject") if spec.get(k)})
    name, prs = "smk-%s-%s" % (spec["name"], ids), " ".join("#%d" % m["pr"] for m in spec["members"])
    body = smoke_poll.lane_body(name, "one check for %s together (scripts/gate/group.py)" % prs, "--group %s" % shlex.quote(str(f)),
                                "smoke%s-%s" % (spec["name"], ids), [m["head"] for m in spec["members"]], develop, enabled,
                                undo="".join("\n  mv %s.grouped %s 2>/dev/null" % ((shlex.quote(str(single(m))),) * 2) for m in spec["members"]))
    tmp = lanes() / (name + ".cmd.tmp")
    tmp.write_text(body)
    if at:
        os.utime(tmp, (at, at))
    tmp.rename(lanes() / (name + ".cmd"))
    for m in spec["members"]:
        tell(m, "pending", "queued on aftermath in group %s: %s" % (spec["name"], prs), enabled)
    return name


def cut(a) -> int:
    wt = HERE.parents[1]
    if not NAME.match(a.name) or (folder() / (a.name + ".json")).exists():
        print("%s: a new name such as g7, please" % a.name)
        return 2
    members = [{"pr": int(n), "kind": k or "full"} for n, _, k in (x.partition(":") for x in a.members)]
    odd = [m["kind"] for m in members if m["kind"] not in KINDS]
    if odd:
        print("%s: a member is PR, or PR:%s" % (odd[0], ", PR:".join(KINDS)))
        return 2
    for said in a.hosted_red_ok:
        n, _, reason = said.partition("=")
        mine = [m for m in members if str(m["pr"]) == n]
        if not mine or not reason.strip():
            print("%s: PR=REASON, for a PR of this group" % said)
            return 2
        mine[0]["hosted_red_ok"] = reason.strip()   # goes with the member into the group's file and the green one
    after = None
    if a.on or a.after:
        try:
            if a.after:
                after = former(a.after)
                base, develop = after["under"], smoke.git(wt, "rev-parse", "HEAD")   # the check's tools: this checkout's own
            else:
                develop, base, _ = beneath(wt, a.on, started=False)
        except RuntimeError as e:
            print(e)
            return 2
    else:
        smoke.git(wt, "fetch", "-q", "origin", "+develop:refs/remotes/origin/develop")
        develop = base = smoke.git(wt, "rev-parse", "origin/develop")
    state = ask([m["pr"] for m in members])
    for m in members:
        if m.get("hosted_red_ok"):
            m["hosted_red"] = hosted_red(state[m["pr"]])   # the reason is for these: one that turns red later needs its own
            if not m["hosted_red"]:
                print("#%d has no red hosted suite: its reason is not kept" % m["pr"])
                del m["hosted_red_ok"], m["hosted_red"]
    ins, outs, _ = choose(wt, base, members, state, a.share)
    has = grouped()
    mine = {m["pr"] for m in after["members"]} if after else set()
    if after and any((lanes() / "running").glob("smk-%s-*" % a.after)):
        print("%s: a job of it still runs" % a.after)
        return 1
    if after and [m["head"] for m in after["members"]] == [m["head"] for m in ins]:
        print("nothing differs from %s: that would only run its red suite until it passes" % a.after)
        return 1
    for m in list(ins):
        why = "" if m["pr"] in mine and has.get(m["pr"], a.after) == a.after and not (lanes() / "running" / single(m).name).exists() else "is in %s" % has[m["pr"]] if m["pr"] in has else "its own check is running" if (lanes() / "running" / single(m).name).exists() else \
            "a group that is gone parked its own check: group.py back" if single(m).with_name(single(m).name + ".grouped").exists() else ""
        if why:
            ins.remove(m)
            outs.append((m, why))
    outs += [(m, "the group is full (%d)" % MOST) for m in ins[MOST:]]
    ins = ins[:MOST]
    for m in ins:
        print("IN   #%d %s%s" % (m["pr"], m["head"], " (%s; taken: %s)" % (
            "red on a hosted machine: " + ", ".join(m["hosted_red"]), m["hosted_red_ok"]) if m.get("hosted_red_ok") else ""))
        if bare := paths.testless(wt, m["head"], paths.changed(wt, base, m["head"])):
            print("WARNING #%d changes %s, which has no test: 0 tests ran is red, and then so is the whole group" % (m["pr"], ", ".join(bare)))
    for m, why in outs:
        print("OUT  #%d %s" % (m["pr"], why))
    shared = meet(wt, base, ins, a.share)
    for f in a.share:
        print("SHARED %s: %s" % (f, " ".join("#%d" % n for n in shared[f]) if f in shared else "by no two of them"))
    clash = [m for m, why in outs if why.startswith("touches ")]
    for f, prs in (unnamed(wt, base, ins + clash, a.share) if clash else {}).items():
        print("NEEDS --share %s: %s" % (f, " ".join("#%d" % n for n in prs)))
    if len(ins) < min(2, len(members)):   # one alone is a group when it was asked for alone
        print("fewer than two: no group" if len(members) > 1 else "no group")
        return 1
    if a.queue:
        try:
            places = [t for t in map(park, ins) if t]
            started = [m for m in ins if (lanes() / "running" / single(m).name).exists()]
            if not started:
                if after and a.post:   # its members are in this one now, so its search has nothing left to find, and will not clear up after itself
                    for f in search_job(a.after):
                        job = f.name.split("-find.cmd")[0]
                        f.rename(smoke.qdir_of() / "done" / (job + "-find.superseded"))
                        for part in ("-wt", "-target", "-tool"):
                            shutil.rmtree(Path(after["log"]).parents[1] / (job + part), ignore_errors=True)
                    for m in after["members"]:
                        if m["head"] not in [i["head"] for i in ins]:
                            drop_parked(m)
                    ended(a.after, "goes on as %s" % a.name, a.post)
                print("queued", queue({"name": a.name, "members": ins, "window": a.window, "on": a.on, "after": after, "share": sorted(shared), "subject": a.subject}, develop, a.post, 1 if after else min(places, default=None)))
                return 0
            print("#%d's own check started just now: nothing queued, run it again" % started[0]["pr"])
        finally:
            if not live(a.name):   # nothing was queued, whatever the reason: as it was
                for m in ins:
                    unpark(m)
                (folder() / (a.name + ".json")).unlink(missing_ok=True)
        return 1
    return 0


def give_back(a) -> int:
    f = folder() / (a.name + ".json")
    if not f.exists() or live(a.name):
        print("%s: %s" % (a.name, "a job of it still waits or runs" if f.exists() else "no such group"))
        return 2
    members = json.loads(f.read_text())["members"]
    parked = [m["pr"] for m in members if unpark(m)]   # all of them before GitHub is asked anything
    for m in members:
        if m["pr"] in parked:
            said = "back in the queue"
        elif single(m).exists() or (lanes() / "running" / single(m).name).exists():
            print("#%d has its own check" % m["pr"])
            continue
        else:
            try:
                now = (smoke_poll.status_of(m["head"]) or {}).get("state", "pending")
            except Exception as e:   # noqa: BLE001  (gh, its answer, a time-out): the next member still gets its turn
                now = "unknown (%s)" % str(e)[:80]
            if now != "pending":
                print("#%d has no check in the queue; its status is %s" % (m["pr"], now))
                continue
            said = "had no check of its own: queue one"
        back([m], "%s's job is gone" % a.name, a.post)
        print("#%d %s" % (m["pr"], said))
    if not (folder() / "green" / (a.name + ".json")).exists():
        ended(a.name, "is gone", a.post)
    return 0


# ------------------------------------------------------------------ the check (called by smoke.py)

def open_(a, wt: Path) -> None:
    """Read the group: from here on an exception reaches every member (smoke.guarded)."""
    spec = json.loads(Path(a.group).read_text())
    a.pr = spec["name"]
    a.posted_sha = spec["commit"] = "group %s" % spec["name"]
    smoke.GROUP.update(spec, wt=str(wt))


def start(a, wt: Path) -> tuple[str, str] | None:
    """(the merged commit, what it stands on: develop's tip, or that plus the group below) for `smoke.py lane --group`, or None when no member is left."""
    spec = dict(smoke.GROUP)
    base = under = smoke.git(wt, "rev-parse", "origin/develop")
    if spec.get("on"):
        base, under, smoke.GROUP["on"] = beneath(wt, spec["on"])
    if spec.get("after"):
        base, under = spec["after"]["base"], spec["after"]["under"]
        rebuilt(wt, spec["after"])
    ins, outs, commit = choose(wt, under, spec["members"], ask([m["pr"] for m in spec["members"]]), spec.get("share") or [])
    for m, why in outs:
        smoke.say("OUT #%d: %s" % (m["pr"], why))
        back([m], "left %s: %s" % (spec["name"], why), a.post)
    if not ins:
        a.posted_sha = None
        return None
    smoke.GROUP.update(members=ins, commit=commit, base=base, under=under, shared=meet(wt, under, ins, spec.get("share") or []), tree=smoke.git(wt, "rev-parse", commit + "^{tree}"),
                       files=[f for f in paths.changed(wt, under, commit) if not all(   # what must not have changed on develop at the merge
                           f not in paths.changed(wt, under, m["head"]) or exempt(wt, under, m["head"], f) for m in ins)],
                       dropped=[{"pr": m["pr"], "why": why} for m, why in outs])
    write(Path(a.group), {**{k: spec[k] for k in ("name", "window", "on", "after", "share", "subject") if spec.get(k)}, "members": ins, "tree": smoke.GROUP["tree"]})
    smoke.say("%s: develop %s%s + %s = tree %s%s" % (spec["name"], base[:8], " + " + spec["on"] if smoke.GROUP.get("on") else "", label(smoke.GROUP), smoke.GROUP["tree"],
                                                    "; " + met(smoke.GROUP) if met(smoke.GROUP) else ""))
    return commit, under


def label(spec: dict) -> str:
    return " ".join("%d@%s" % (m["pr"], m["head"][:7]) for m in spec["members"])


def post(spec: dict, state: str, desc: str, enabled: bool) -> None:
    """A status on the test commit, for every member. A red that judges nobody gives each member its own check back."""
    if state == "success":
        wt = Path(spec["wt"])
        now = {m["pr"]: smoke.git(wt, "ls-remote", "origin", "refs/pull/%d/head" % m["pr"]).split("\t")[0] for m in spec["members"]}
        moved = ["#%d" % m["pr"] for m in spec["members"] if now[m["pr"]] != m["head"]]
        on = (spec.get("on") or {}).get("name")
        if moved:
            state, desc = "failure", "%s moved while the group ran, and it merges whole or not at all" % ", ".join(moved)
        elif red(spec):
            state, desc = "failure", red(spec)
    if state in ("failure", "error"):
        desc = "%s%s" % (met(spec) + "; " if met(spec) else "", desc)
        back(spec["members"], "%s: %s" % (spec["name"], desc), enabled)
        ended(spec["name"], "is not green", enabled)
        return
    if state == "success":
        green = {"group": spec["name"], **{k: spec[k] for k in ("base", "tree", "commit", "members", "files", "dropped", "on", "after", "shared", "subject") if k not in ("on", "after", "shared", "subject") or spec.get(k)},
                 "said": desc, "at": time.strftime("%Y-%m-%dT%H:%M:%S%z")}
        over = {c: n for c, n in ((spec.get("after") or {}).get("suites") or {}).items() if n and c not in spec.get("ran", {})}
        green["suites"] = {**over, **spec.get("ran", {})}   # crate: tests, all green; a crate not here did not run
        if over:
            green["suites_from"] = {c: spec["after"]["name"] for c in over}
        f = folder() / ("green" if enabled else "trial") / (spec["name"] + ".json")
        write(f, green)
        if not enabled:   # a trial decides nothing
            back(spec["members"], "%s was a trial" % spec["name"], enabled)
            return
        desc = "%s tree %s %s; %s%s%s" % (spec["name"], spec["tree"][:8], label(spec), "on %s; " % on if on else "", "".join(s + "; " for s in (taken(spec), met(spec)) if s), desc)
        try:
            for m in spec["members"]:
                if not any(tell(m, state, desc, enabled) or time.sleep(AGAIN_S) for _ in range(3)):
                    raise RuntimeError("GitHub did not take the status for #%d" % m["pr"])
        except BaseException:   # not every head says green: then none is (smoke.guarded posts the failure)
            f.unlink()
            raise
        for m in spec["members"]:
            drop_parked(m)
        if red(spec):   # since the look above
            void(f, spec, enabled)
        return
    desc = "%s, %d members: %s%s" % (spec["name"], len(spec["members"]), taken(spec) + "; " if taken(spec) else "", desc)
    for m in spec["members"]:
        tell(m, state, desc, enabled)


# ------------------------------------------------------------------ red: which member

def probes(st: dict, out: Path) -> list[dict] | None:
    """What failed, as things that can run again on another tree: [{"crate", "tests"}], [{"crate"}] for a test build, [{}] for
    the app's; None when something failed that no list of tests explains (a crash, no tests, a cut log)."""
    got = []
    for f in st["failed"]:
        step = f.split()[0]
        log = out / "logs" / (step + ".log")
        shard = next((r["step"][len("test-"):] for r in st["results"] if r.get("sharded") and f in r["failed"]), None)
        built = re.match(r"build-(window-)?([\w-]+)$", step)
        if step == "app":
            got.append({})
        elif built:
            got.append({"crate": built[2]})
        elif " (0 tests ran)" in f or not log.exists():
            return None
        else:
            text = log.read_text(errors="replace")
            tests = smoke.failed_tests(text, cargo=not shard)
            if not tests and (shard or not re.search(r"^error: could not compile", text, re.M)):
                return None
            got.append({"crate": shard or step[len("test-"):], **({"tests": tests} if tests else {})})
    return got or None


def search(prs: list[int], fails) -> tuple[list[int], str]:
    """(the members that fail by themselves, "") or ([], why nobody can be named). fails(prs) runs the failed tests on develop
    plus those members: "ok", "fail", or "no build" when the tests cannot be built there."""
    if fails(prs) != "fail":
        return [], "what failed passes on the second run"
    if fails([]) != "ok":
        return [], "it fails on develop too"
    left, bad = list(prs), []
    while fails(left) == "fail":
        part = left
        while len(part) > 1:
            half = [part[:len(part) // 2], part[len(part) // 2:]]
            said = [fails(half[0])]
            if said[0] == "ok":
                said.append(fails(half[1]))
            if said[-1] != "fail":
                return [], "no single member fails it"
            part = half[len(said) - 1]
        bad.append(part[0])
        left = [p for p in left if p != part[0]]
    return (bad, "") if fails(left) == "ok" else ([], "the rest does not build without #%d" % bad[-1])


def queue_find(a, out: Path, st: dict) -> bool:
    """After a red lane phase: a lane job that looks for the member, on this check's checkout and target. False: it cannot."""
    st["probes"] = probes(st, out)
    if not st["probes"]:
        return False
    smoke.save(out, st)
    name = "smk-%s-find" % out.name[len("smoke"):]
    body = "#!/bin/bash\n# %s: which member of the group fails (scripts/gate/group.py)\nexport PATH=%s\ncd %s && exec %s %s find --out %s --wt %s%s%s\n" % (
        name, shlex.quote(os.environ.get("PATH", "")), *map(shlex.quote, (str(a.wt), sys.executable, str(HERE / "group.py"), str(out), str(a.wt))),
        " --post" if a.post else "", "".join(" --remove-after %s" % shlex.quote(r) for r in (getattr(a, "remove_after", None) or [])))
    tmp = lanes() / (name + ".cmd.tmp")
    tmp.write_text(body)
    os.utime(tmp, (0, 0))   # first in line: it holds a build
    tmp.rename(lanes() / (name + ".cmd"))
    a.window_queued = True   # that job removes the --remove-after paths
    smoke.post(st["sha"], "pending", "red, looking for the member: %s" % ", ".join(st["failed"]), a.post)
    return True


def find(a) -> int:
    out, wt, t0 = Path(a.out), Path(a.wt), time.time()
    st = json.loads((out / "smoke.json").read_text())
    spec = st["group"]
    smoke.GROUP.update(spec)
    a.posted_sha = spec["commit"]
    env, seen, by = smoke.build_env(a, wt, st.get("target")), {}, {m["pr"]: m for m in spec["members"]}

    def cargo(what: str, args: list) -> int:
        left = smoke.LANE_DEADLINE_S - (time.time() - t0)
        if left <= 0:
            raise smoke.Deadline("lane deadline %ds passed while looking for the member" % smoke.LANE_DEADLINE_S)
        return smoke.run(["nice", "-n", "10", "cargo", *args], out / "logs" / ("find-%d-%s.log" % (len(seen), what)), wt, env, int(left))[0]

    def once(prs: list) -> str:
        at = spec.get("under", spec["base"])
        for n in prs:
            at = at and merge(wt, at, by[n]["head"])
        if not at:
            return "no build"
        smoke.git(wt, "checkout", "-q", "--detach", at)
        md = smoke.metadata(wt, env)
        for p in st["probes"]:
            if not p:
                if cargo("app", shlex.split(smoke.APP_BUILD)):
                    return "fail"
                continue
            for s in paths.suite_cmds({p["crate"]} & {k["name"] for k in md["packages"]}, paths.load(), md):   # not there: a member adds it
                for args in filter(None, (s["args"], None if "tests" in p else s["window_args"])):
                    if cargo("build-" + p["crate"], shlex.split(args) + ["--no-run"]):
                        return "no build" if "tests" in p else "fail"
                if "tests" in p and s["args"] and cargo("test-" + p["crate"], shlex.split(s["args"]) + ["--no-fail-fast", "--", "--exact", *p["tests"]]):
                    return "fail"
        return "ok"

    def fails(prs: list) -> str:
        if tuple(prs) not in seen:
            said = once(prs)
            seen[tuple(prs)] = said
            smoke.say("develop %s: %s" % ("".join("+ #%d " % n for n in prs) or "alone", said))
        return seen[tuple(prs)]

    what = ", ".join(st["failed"])
    bad, why = search(list(by), fails)
    for prs, want in [([n], "fail") for n in bad] + ([([], "ok")] if bad else []):   # once more before anyone is named
        said = once(prs)
        smoke.say("again, develop %s: %s" % ("".join("+ #%d " % n for n in prs) or "alone", said))
        if said != want:
            bad, why = [], "it fails only sometimes"
            break
    st["find"] = {"bad": bad, "why": why, "runs": [[list(k), v] for k, v in seen.items()]}
    smoke.save(out, st)
    if not bad:
        smoke.post(spec["commit"], "failure", "%s; %s" % (why, what), a.post)
        return 1
    on = (spec.get("on") or {}).get("name")
    ended(spec["name"], "is not green", a.post)
    rest = [m for m in spec["members"] if m["pr"] not in bad]
    if rest:   # first: should this fail, every member's own check still goes back
        name = spec["name"] + "b" if spec["name"][-1].isdigit() else spec["name"][:-1] + chr(ord(spec["name"][-1]) + 1)
        smoke.say("queued %s" % queue({"name": name, "members": rest, "window": spec.get("window", False), "on": on, "share": spec.get("share"), "subject": spec.get("subject")}, smoke.git(HERE, "rev-parse", "HEAD"), a.post, 1))
    a.posted_sha = None   # each member hears its own result from here on
    for n in bad:
        tell(by[n], "failure", "FAIL, found in group %s and fails on develop%s with this PR alone: %s" % (spec["name"], " + " + on if on else "", what), a.post)
        drop_parked(by[n])
    return 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("cut")
    c.add_argument("name")
    c.add_argument("members", nargs="+", metavar="PR[:KIND]", help="full (the default), squash, or test: a tests-only PR, which needs no r1-clear")
    c.add_argument("--window", action="store_true", help="the whole real-window SMOKE set, also when no member's paths ask for it")
    c.add_argument("--on", metavar="NAME", help="on top of this group, which waits, runs or is green and not merged yet")
    c.add_argument("--after", metavar="NAME", help="on the commit of develop that this red group was tested on: run again only what differs from its tree, and what was red")
    c.add_argument("--share", metavar="PATH", action="append", default=[], help="a file that several members may change, by its full path; once per file")
    c.add_argument("--hosted-red-ok", metavar="PR=REASON", action="append", default=[], help="take this PR although a hosted suite is red at its head; once per PR. "
                   "The reason is kept in the group's file")
    c.add_argument("--subject", help="what the members have in common, kept in the group's file: layout and paint, network and privacy, app and window, HTML and script, SG engine")
    c.add_argument("--queue", action="store_true", help="queue the check (else only say who would be in)")
    c.add_argument("--post", action="store_true", help="post the statuses; without it a green group goes to groups/trial/")
    b = sub.add_parser("back")
    b.add_argument("name")
    b.add_argument("--post", action="store_true")
    f = sub.add_parser("find")
    f.add_argument("--out", required=True)
    f.add_argument("--wt", required=True)
    f.add_argument("--post", action="store_true")
    f.add_argument("--remove-after", action="append")
    a = ap.parse_args(argv)
    if a.cmd == "cut":
        return cut(a)
    if a.cmd == "back":
        return give_back(a)
    smoke.stop_on_sigterm()
    return smoke.guarded(find, a)


if __name__ == "__main__":
    sys.modules["group"] = sys.modules["__main__"]   # smoke.py imports it by name
    sys.exit(main())
