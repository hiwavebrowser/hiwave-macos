#!/usr/bin/env python3
"""The pre-merge smoke's per-PR trigger: one poll, run by launchd every few minutes (docs/GATES.md, Pre-merge smoke).

Each run queues a smoke lane job (smoke.py lane) for every new head of an open, non-draft, same-repository PR on
develop that has no `aftermath-smoke` status yet, newest first, up to the cap; a PR whose newer head arrives while
its older job still waits in the queue gets the old job replaced. It exits at once when another poll holds its lock.

    smoke_poll.py [--post] [--dry-run]

Install (not installed by default): scripts/gate/smoke_poll.plist and docs/GATES.md, "Pre-merge smoke trigger".
"""
from __future__ import annotations

import argparse
import fcntl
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
REPO_SLUG = os.environ.get("SMOKE_REPO", "hiwavebrowser/hiwave-macos")
CONTEXT = "aftermath-smoke"
CAP = int(os.environ.get("SMOKE_POLL_CAP", "2"))              # smoke lane jobs queued or running at once
DISK_FLOOR_GB = int(os.environ.get("SMOKE_POLL_DISK_GB", "170"))   # a smoke grows its target by ~7 GB; floor 150
PREFIX = "smk-pr"
JOB = re.compile(r"^smk-pr(\d+)-[0-9a-f]{8}$")   # this poller's job names only; other smk-* jobs are not ours


def state_dir() -> Path:
    return Path(os.environ.get("GATE_STATE_DIR", Path.home() / "repos/gate-state"))


def qdir() -> Path:
    return Path(os.environ.get("GATE_QUEUE_DIR") or state_dir() / "queue")


def say(msg: str) -> None:
    print("[%s] %s" % (time.strftime("%F %T"), msg), flush=True)


def gh_json(*args):
    r = subprocess.run(["gh", "api", *args], capture_output=True, text=True, timeout=120)
    if r.returncode:
        raise RuntimeError("gh api %s: %s" % (args[0], r.stderr.strip()[:200]))
    return json.loads(r.stdout)


def open_prs(gh=gh_json) -> list[dict]:
    """Open PRs on develop, newest update first: {number, sha, draft, fork, labels, updated}."""
    out, page = [], 1
    while True:
        rows = gh("repos/%s/pulls?state=open&base=develop&per_page=100&page=%d" % (REPO_SLUG, page))
        for p in rows:
            out.append({"number": p["number"], "sha": p["head"]["sha"], "draft": bool(p.get("draft")),
                        "fork": (p["head"].get("repo") or {}).get("full_name") != REPO_SLUG,
                        "labels": [l["name"] for l in p.get("labels", [])], "updated": p.get("updated_at", "")})
        if len(rows) < 100:
            return sorted(out, key=lambda p: p["updated"], reverse=True)
        page += 1


def has_status(sha: str, gh=gh_json) -> bool:
    st = gh("repos/%s/commits/%s/statuses?per_page=100" % (REPO_SLUG, sha))
    return any(s.get("context") == CONTEXT for s in st)


def job_name(pr: int, sha: str) -> str:
    return "%s%d-%s" % (PREFIX, pr, sha[:8])


def ours(q: Path) -> tuple[dict, set]:
    """This poller's lane jobs: {pr: queued job path} not yet started, and the names of those running."""
    waiting, running = {}, set()
    for f in sorted((q / "lanes").glob(PREFIX + "*.cmd")):
        m = JOB.match(f.name[:-4])
        if m:
            waiting.setdefault(int(m.group(1)), []).append(f)
    for f in (q / "lanes" / "running").glob(PREFIX + "*.cmd"):
        if JOB.match(f.name[:-4]):
            running.add(f.name[:-4])
    return waiting, running


def plan(prs: list[dict], status_of, waiting: dict, running: set, cap: int) -> tuple[list[dict], list[Path]]:
    """(PRs to queue, waiting jobs to drop). Skipped: drafts, forks (their code would run on the gate machine),
    `no-check`, heads that have a status or a job already. A newer head drops its PR's waiting older job."""
    queue, drop = [], []
    room = cap - len(running) - sum(len(v) for v in waiting.values())
    for p in prs:
        if p["draft"] or p["fork"] or "no-check" in p["labels"]:
            continue
        name = job_name(p["number"], p["sha"])
        old = waiting.get(p["number"], [])
        if name in running or any(f.name == name + ".cmd" for f in old):
            continue
        if status_of(p["sha"]):
            continue
        stale = [f for f in old if f.name != name + ".cmd"]
        room += len(stale)
        if room <= 0:
            continue
        drop += stale
        queue.append(p)
        room -= 1
    return queue, drop


def job_body(pr: int, sha: str, develop: str, post: bool) -> str:
    """A lane job: its own tool copy (develop at queue time), checkout and target, removed after its last phase."""
    name = job_name(pr, sha)
    q = shlex.quote
    return """#!/bin/bash
# {name}: pre-merge smoke for #{pr} at {sha8} (queued by scripts/gate/smoke_poll.py)
export PATH=$HOME/.venvs/gate/bin:/opt/homebrew/bin:/opt/homebrew/opt/rustup/bin:$PATH GIT_TERMINAL_PROMPT=0
A=$GATE_ARTIFACT_DIR; J="$A/{name}"; URL=https://github.com/{slug}.git
rm -rf "$J-tool" "$J-wt"
# local clones (hard links) of the gate's checkout, pointed at the https remote (ssh has no key here)
for d in "$J-tool" "$J-wt"; do
  git clone -q --no-checkout ~/repos/hiwave-macos "$d" && git -C "$d" remote set-url origin "$URL" || exit 4
done
git -C "$J-tool" fetch -q origin develop && git -C "$J-tool" checkout -q --detach {develop} || exit 4
cp -cR "$A/lane-target-$LANE_SLOT" "$J-target" 2>/dev/null || mkdir -p "$J-target"
cd "$J-wt" || exit 4
exec python "$J-tool/scripts/gate/smoke.py" lane --pr {pr} --sha {sha} --wt "$J-wt" --out "$A/smoke{pr}-{sha8}" \\
  --target "$J-target"{post} --remove-after "$J-wt" --remove-after "$J-target" --remove-after "$J-tool" \\
  --remove-after "$A/smoke{pr}-{sha8}/bins"
""".format(name=name, pr=int(pr), sha=q(sha), sha8=sha[:8], develop=q(develop), slug=REPO_SLUG,
           post=" --post" if post else "")


def post_status(sha: str, state: str, desc: str, enabled: bool) -> None:
    say("STATUS %s %s %s: %s" % (sha[:8], CONTEXT, state, desc))
    if enabled:
        subprocess.run(["gh", "api", "-X", "POST", "repos/%s/statuses/%s" % (REPO_SLUG, sha), "-f", "state=" + state,
                        "-f", "context=" + CONTEXT, "-f", "description=" + desc[:140]], capture_output=True, timeout=60)


def poll(post: bool, dry: bool, gh=gh_json, develop: str | None = None) -> int:
    q = qdir()
    free = shutil.disk_usage(q).free // (1 << 30)
    if free < DISK_FLOOR_GB:
        say("disk %d GB free < %d: nothing queued" % (free, DISK_FLOOR_GB))
        return 0
    develop = develop or gh("repos/%s/commits/develop" % REPO_SLUG)["sha"]
    waiting, running = ours(q)
    queue, drop = plan(open_prs(gh), lambda sha: has_status(sha, gh), waiting, running, CAP)
    for f in ([] if dry else drop):
        try:
            m = re.search(r"--sha ([0-9a-f]{40})", f.read_text())
            f.unlink()   # still waiting: no lane took it (a started job moved to running/ and is left alone)
        except FileNotFoundError:
            continue
        say("dropped %s: a newer head replaces it" % f.name)
        if m and not dry:   # its `pending` would otherwise stay on the old head
            post_status(m.group(1), "error", "superseded by a newer head; not run", post)
    for p in queue:
        name = job_name(p["number"], p["sha"])
        if dry:
            say("would queue %s" % name)
            continue
        tmp = q / "lanes" / (name + ".cmd.tmp")
        tmp.write_text(job_body(p["number"], p["sha"], develop, post))
        tmp.rename(q / "lanes" / (name + ".cmd"))
        post_status(p["sha"], "pending", "queued on aftermath", post)   # so the next poll skips this head
        say("queued %s" % name)
    return 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--post", action="store_true", help="queue jobs that post the status (and post `pending` now)")
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args(argv)
    with open(state_dir() / "smoke_poll.lock", "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)   # launchd may start a poll while the last one runs
        except BlockingIOError:
            return 0
        return poll(a.post, a.dry_run)


if __name__ == "__main__":
    sys.exit(main())
