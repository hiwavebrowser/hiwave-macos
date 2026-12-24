#!/usr/bin/env python3
"""A group check: one full check (smoke.py, suites and window phase) for develop plus several reviewed PRs in one test tree.

    group.py cut g7 2152 2157 2272:test [--queue --post]     run from the tools checkout on the build machine

`cut` keeps a PR out when its reviews or CI are not finished, it conflicts, or it touches a file a member before it touches (but see `apart`);
with --queue it queues the job and parks the members' own checks. A PR with a window or picture condition of its own is for
the caller to leave out. The job merges the members onto develop's tip in that order (a head that moved, or conflicts by now,
is out) and runs the check. The group merges whole, in order, or not at all:
  green   groups/green/<name>.json (base, tree, commit, members with full heads, files), then `aftermath-smoke` on each head;
  red     the failed tests alone run on smaller sets of members (`find`, a lane job of its own); the PRs that fail them alone
          are red, and the rest gets a new full check as g7b;
  else    (a red window phase, a crash, tests that pass on the second run, no single member to blame) nobody is judged:
          each member's own check goes back in the queue.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shlex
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
MOST = 6
NEED = ["script-guards (%d)" % i for i in range(4)] + ["f1-test-compile"]
FIELDS = """state isDraft baseRefName headRefOid labels(first:50){nodes{name}} commits(last:1){nodes{commit{statusCheckRollup{
 contexts(first:100){pageInfo{hasNextPage} nodes{__typename ... on CheckRun{name conclusion} ... on StatusContext{context state}}}}}}}"""


def folder() -> Path:
    return Path(os.environ.get("GATE_STATE_DIR") or Path.home() / "repos/gate-state") / "groups"


def write(path: Path, d: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(json.dumps(d, indent=1) + "\n")
    tmp.rename(path)


# ------------------------------------------------------------------ who may be in it

def unfinished(p: dict, kind: str) -> str:
    """Why this PR may not be in a group ("" when it may): the merge tool's own conditions, less the check itself."""
    labels = {l["name"] for l in p["labels"]["nodes"]}
    roll = (p["commits"]["nodes"][0]["commit"] or {}).get("statusCheckRollup") or {"contexts": {"nodes": [], "pageInfo": {}}}
    if p["state"] != "OPEN" or p["isDraft"] or p["baseRefName"] != "develop":
        return "not an open, ready PR on develop"
    if "r2-fail" in labels or "r2-pass" not in labels or (kind != "test" and "r1-clear" not in labels):
        return "reviews not finished (%s)" % (", ".join(sorted(l for l in labels if l.startswith("r"))) or "no label")
    if roll["contexts"]["pageInfo"].get("hasNextPage"):
        return "more than 100 checks"
    by = {}
    for c in roll["contexts"]["nodes"]:
        name = c.get("name") or c.get("context")
        if not name.startswith("draft:"):   # a draft's placeholder; the real checks have their own names
            by.setdefault(name, set()).add(c.get("conclusion") or c.get("state") or "PENDING")
    if "SUCCESS" in by.pop(smoke.CONTEXT, set()):
        return "has a green check already"
    by = {n: (v - {"SKIPPED", "CANCELLED"} or v) for n, v in by.items()}
    open_ = sorted(n for n, v in by.items() if v - {"SUCCESS", "NEUTRAL", "SKIPPED"}) + [n for n in NEED if "SUCCESS" not in by.get(n, set())]
    return "CI not green: %s" % ", ".join(dict.fromkeys(open_)) if open_ else ""


def ask(prs: list[int]) -> dict:
    """{pr: its state on GitHub}; raises when GitHub does not answer."""
    owner, repo = smoke.REPO_SLUG.split("/")
    q = "query={repository(owner:\"%s\",name:\"%s\"){%s}}" % (owner, repo, " ".join("p%d:pullRequest(number:%d){%s}" % (n, n, FIELDS) for n in prs))
    r = subprocess.run(["gh", "api", "graphql", "-f", q], capture_output=True, text=True, timeout=120)
    if r.returncode:
        raise RuntimeError("GitHub did not answer: %s" % r.stderr.strip()[:100])
    d = json.loads(r.stdout)["data"]["repository"]
    return {n: d["p%d" % n] for n in prs}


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
CFG = re.compile(r"^#\[cfg\(.*\)\]$")


def only_mod_lines(wt: Path, base: str, head: str, file: str) -> bool:
    """Every line the PR adds to or takes from the file is a `mod x;` line, a comment, blank, or a one-line #[cfg] of a `mod`."""
    diff = smoke.git(wt, "diff", "-U0", "--no-color", "--no-ext-diff", "%s...%s" % (base, head), "--", file).splitlines()
    text = {"-": smoke.git(wt, "show", "%s:%s" % (smoke.git(wt, "merge-base", base, head), file), check=False).splitlines(),
            "+": smoke.git(wt, "show", "%s:%s" % (head, file), check=False).splitlines()}
    at, hunks = {}, 0
    for l in diff:
        h = re.match(r"@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@", l)
        if h:
            at, hunks = {"-": int(h[1]), "+": int(h[2])}, hunks + 1
        elif hunks and l[:1] in at:
            line, after = l[1:].strip(), text[l[0]][at[l[0]]:]
            at[l[0]] += 1
            if CFG.match(line):   # what it applies to: the next line that is no attribute and no comment
                line = next((a.strip() for a in after if a.strip() and not CFG.match(a.strip()) and not a.strip().startswith("//")), "?")
                if not MOD.match(line):
                    return False
            elif line and not line.startswith("//") and not MOD.match(line):
                return False
    return hunks > 0


def apart(wt: Path, base: str, file: str, head: str, other: str) -> bool:
    """Two members may both change this file: a conflict in it still keeps one out."""
    return file == NOTES or (file == MODULES and only_mod_lines(wt, base, head, file) and only_mod_lines(wt, base, other, file))


def choose(wt: Path, base: str, members: list[dict], state: dict) -> tuple[list[dict], list[tuple[dict, str]], str]:
    """(the members that are in, [(member, why it is out)], the merged commit). `head` is filled in for a new member; one that
    has a head must still have it."""
    ins, outs, at, taken = [], [], base, {}
    for m in members:
        p = state[m["pr"]]
        head = p["headRefOid"]
        why = "its head moved to %s" % head[:8] if m.get("head") not in (None, head) else unfinished(p, m["kind"])
        if not why:
            smoke.git(wt, "fetch", "-q", "origin", "pull/%d/head" % m["pr"])
            if smoke.git(wt, "rev-parse", "FETCH_HEAD") != head:
                why = "its head moved just now"
        if not why:
            m = {**m, "head": head}
            files = paths.changed(wt, base, head)
            both = [(f, o["pr"]) for f in files for o in taken.get(f, []) if not apart(wt, base, f, head, o["head"])]
            new = None if both else merge(wt, at, head)
            why = "touches %s, as #%d does" % both[0] if both else "" if new else "conflicts with develop or a member before it"
        if why:
            outs.append((m, why))
            continue
        at = new
        for f in files:
            taken.setdefault(f, []).append(m)
        ins.append(m)
    return ins, outs, at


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


def back(m: dict, why: str, enabled: bool) -> None:
    """The member's own check goes back to its place in the queue; without one, the member is red until someone queues it."""
    f = single(m)
    try:
        f.with_name(f.name + ".grouped").rename(f)
        state, say = "pending", "own check queued again; %s" % why
    except FileNotFoundError:
        state, say = "error", "not checked, queue it by itself: %s" % why
    smoke_poll.post_status(m["head"], state, say, enabled)


def queue(spec: dict, develop: str, enabled: bool, at: float | None = None) -> str:
    """Queue the group's full check; the members' heads say so."""
    ids = hashlib.sha1("".join(m["head"] for m in spec["members"]).encode()).hexdigest()[:8]
    f = folder() / (spec["name"] + ".json")
    write(f, {k: spec[k] for k in ("name", "members")})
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
        smoke_poll.post_status(m["head"], "pending", "queued on aftermath in group %s: %s" % (spec["name"], prs), enabled)
    return name


def cut(a) -> int:
    wt = HERE.parents[1]
    if not NAME.match(a.name) or (folder() / (a.name + ".json")).exists():
        print("%s: a new name such as g7, please" % a.name)
        return 2
    members = [{"pr": int(n), "kind": k or "full"} for n, _, k in (x.partition(":") for x in a.members)]
    smoke.git(wt, "fetch", "-q", "origin", "+develop:refs/remotes/origin/develop")
    base = smoke.git(wt, "rev-parse", "origin/develop")
    ins, outs, _ = choose(wt, base, members, ask([m["pr"] for m in members]))
    for m in list(ins):
        if (lanes() / "running" / single(m).name).exists():
            ins.remove(m)
            outs.append((m, "its own check is running"))
    outs += [(m, "the group is full (%d)" % MOST) for m in ins[MOST:]]
    ins = ins[:MOST]
    for m in ins:
        print("IN   #%d %s" % (m["pr"], m["head"]))
    for m, why in outs:
        print("OUT  #%d %s" % (m["pr"], why))
    if len(ins) < 2:
        print("fewer than two: no group")
        return 1
    if a.queue:
        places = [t for t in map(park, ins) if t]
        started = [m for m in ins if (lanes() / "running" / single(m).name).exists()]
        if started:   # the runner took one while this chose
            for m in ins:
                if m not in started and single(m).with_name(single(m).name + ".grouped").exists():
                    single(m).with_name(single(m).name + ".grouped").rename(single(m))
            print("#%d's own check started just now: nothing queued, run it again" % started[0]["pr"])
            return 1
        print("queued", queue({"name": a.name, "members": ins}, base, a.post, min(places, default=None)))
    return 0


# ------------------------------------------------------------------ the check (called by smoke.py)

def start(a, wt: Path) -> tuple[str, str] | None:
    """(the merged commit, develop's tip) for `smoke.py lane --group`, or None when no member is left."""
    spec = json.loads(Path(a.group).read_text())
    a.pr = spec["name"]
    a.posted_sha = spec["commit"] = "group %s" % spec["name"]   # from here on an exception reaches every member
    smoke.GROUP.update(spec, wt=str(wt))
    base = smoke.git(wt, "rev-parse", "origin/develop")
    ins, outs, commit = choose(wt, base, spec["members"], ask([m["pr"] for m in spec["members"]]))
    for m, why in outs:
        smoke.say("OUT #%d: %s" % (m["pr"], why))
        back(m, "left %s: %s" % (spec["name"], why), a.post)
    if not ins:
        a.posted_sha = None
        return None
    smoke.GROUP.update(members=ins, commit=commit, base=base, tree=smoke.git(wt, "rev-parse", commit + "^{tree}"),
                       files=paths.changed(wt, base, commit), dropped=[{"pr": m["pr"], "why": why} for m, why in outs])
    smoke.say("%s: develop %s + %s = tree %s" % (spec["name"], base[:8], label(smoke.GROUP), smoke.GROUP["tree"]))
    return commit, base


def label(spec: dict) -> str:
    return " ".join("%d@%s" % (m["pr"], m["head"][:7]) for m in spec["members"])


def post(spec: dict, state: str, desc: str, enabled: bool) -> None:
    """A status on the test commit, for every member. A red that judges nobody gives each member its own check back."""
    if state == "success":
        wt = Path(spec["wt"])
        now = {m["pr"]: smoke.git(wt, "ls-remote", "origin", "refs/pull/%d/head" % m["pr"]).split("\t")[0] for m in spec["members"]}
        moved = ["#%d" % m["pr"] for m in spec["members"] if now[m["pr"]] != m["head"]]
        if moved:
            state, desc = "failure", "%s moved while the group ran, and it merges whole or not at all" % ", ".join(moved)
    if state in ("failure", "error"):
        for m in spec["members"]:
            back(m, "%s: %s" % (spec["name"], desc), enabled)
        return
    if state == "success":
        green = {"group": spec["name"], **{k: spec[k] for k in ("base", "tree", "commit", "members", "files", "dropped")},
                 "said": desc, "at": time.strftime("%Y-%m-%dT%H:%M:%S%z")}
        write(folder() / ("green" if enabled else "trial") / (spec["name"] + ".json"), green)
        desc = "%s tree %s %s; %s" % (spec["name"], spec["tree"][:8], label(spec), desc)
    else:
        desc = "%s, %d members: %s" % (spec["name"], len(spec["members"]), desc)
    for m in spec["members"]:
        smoke_poll.post_status(m["head"], state, desc, enabled)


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
        at = spec["base"]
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
    st["find"] = {"bad": bad, "why": why, "runs": [[list(k), v] for k, v in seen.items()]}
    smoke.save(out, st)
    if not bad:
        smoke.post(spec["commit"], "failure", "%s; %s" % (why, what), a.post)
        return 1
    rest = [m for m in spec["members"] if m["pr"] not in bad]
    if rest:   # first: should this fail, every member's own check still goes back
        name = spec["name"] + "b" if spec["name"][-1].isdigit() else spec["name"][:-1] + chr(ord(spec["name"][-1]) + 1)
        smoke.say("queued %s" % queue({"name": name, "members": rest}, smoke.git(HERE, "rev-parse", "HEAD"), a.post, 1))
    a.posted_sha = None   # each member hears its own result from here on
    for n in bad:
        smoke_poll.post_status(by[n]["head"], "failure", "FAIL, found in group %s and fails on develop with this PR alone: %s" % (spec["name"], what), a.post)
        f = single(by[n])
        if f.with_name(f.name + ".grouped").exists():
            f.with_name(f.name + ".grouped").rename(f.with_suffix(".superseded"))
    return 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("cut")
    c.add_argument("name")
    c.add_argument("members", nargs="+", metavar="PR[:test]", help=":test = a tests-only PR, which needs no r1-clear")
    c.add_argument("--queue", action="store_true", help="queue the check (else only say who would be in)")
    c.add_argument("--post", action="store_true", help="post the statuses; without it a green group goes to groups/trial/")
    f = sub.add_parser("find")
    f.add_argument("--out", required=True)
    f.add_argument("--wt", required=True)
    f.add_argument("--post", action="store_true")
    f.add_argument("--remove-after", action="append")
    a = ap.parse_args(argv)
    if a.cmd == "cut":
        return cut(a)
    smoke.stop_on_sigterm()
    return smoke.guarded(find, a)


if __name__ == "__main__":
    sys.modules["group"] = sys.modules["__main__"]   # smoke.py imports it by name
    sys.exit(main())
