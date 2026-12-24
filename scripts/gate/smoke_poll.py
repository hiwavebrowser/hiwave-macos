#!/usr/bin/env python3
"""The pre-merge smoke's per-PR trigger: one poll, run by launchd every few minutes (docs/GATES.md, Pre-merge smoke).

Each run queues a smoke lane job (smoke.py lane) for every new head of an open, non-draft, same-repository PR on
develop that has no `aftermath-smoke` status yet, reviewed PRs first, then the longest since a smoke, up to the cap; a PR whose newer head arrives while
its older job still waits in the queue gets the old job replaced. It exits at once when another poll holds its lock.

    smoke_poll.py [--post] [--dry-run]

Install (not installed by default): scripts/gate/smoke_poll.plist and docs/GATES.md, "Pre-merge smoke trigger".
"""
from __future__ import annotations

import argparse
import calendar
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
sys.path.insert(0, str(HERE))
import chrome_rule  # noqa: E402
import cleanup  # noqa: E402
import limits  # noqa: E402
REPO_SLUG = os.environ.get("SMOKE_REPO", "hiwavebrowser/hiwave-macos")
CONTEXT = "aftermath-smoke"
CAP = int(os.environ.get("SMOKE_POLL_CAP", "2"))              # smoke lane jobs queued or running at once
PREFIX = "smk-pr"
JOB = re.compile(r"^smk-pr(\d+)-[0-9a-f]{8}$")   # this poller's job names only; other smk-* jobs are not ours
WINDOW = re.compile(r"^smoke(\d+)-[0-9a-f]{8}-w\d*$")   # smoke.py's window phase (serial queue), any smoke's
IN_GROUP = re.compile(r"^(?:queued on aftermath in group )?(g\d+[a-z]?)[:,] ")   # a pending that a group check (group.py) put there
LOST_S = int(os.environ.get("SMOKE_POLL_LOST_S", "900"))   # a pending this old with no live job behind it is lost
HELD_S = int(os.environ.get("SMOKE_POLL_HELD_S", str(6 * 3600)))   # a job held by hand (.cmd.held) this long is lost too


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


def slot_order(p: dict, last: dict) -> tuple:
    """Closest to landing first (r2-pass and r1-clear, then either; r2-fail counts as unreviewed), then the PR whose
    last smoke is longest ago (`last`; never smoked first), then the oldest PR. Newest-update-first let every push to
    a PR still in review go ahead of finished ones: on 2026-12-21 two waited over an hour that way."""
    labels = set(p["labels"])
    reviewed = 0 if "r2-fail" in labels else len({"r2-pass", "r1-clear"} & labels)
    return (-reviewed, last.get(p["number"], 0.0), p["number"])


def last_smokes(q: Path) -> dict:
    """{pr: when its latest lane job of this poller ended}, from done/."""
    out = {}
    for f in (q / "done").glob(PREFIX + "*.log"):
        m = JOB.match(f.name[:-4])
        if m:
            n = int(m.group(1))
            out[n] = max(out.get(n, 0.0), f.stat().st_mtime)
    return out


def open_prs(gh=gh_json) -> list[dict]:
    """Open PRs on develop, by number: {number, sha, draft, fork, labels, updated}."""
    out, page = [], 1
    while True:
        rows = gh("repos/%s/pulls?state=open&base=develop&per_page=100&page=%d" % (REPO_SLUG, page))
        for p in rows:
            out.append({"number": p["number"], "sha": p["head"]["sha"], "draft": bool(p.get("draft")),
                        "fork": (p["head"].get("repo") or {}).get("full_name") != REPO_SLUG,
                        "labels": [l["name"] for l in p.get("labels", [])], "updated": p.get("updated_at", "")})
        if len(rows) < 100:
            return sorted(out, key=lambda p: p["number"])
        page += 1


def status_of(sha: str, gh=gh_json) -> dict | None:
    """The head's `aftermath-smoke` status ({state, updated_at, ...}) or None: the combined status has one row per
    context, every page read, so a busy commit cannot hide it."""
    page = 1
    while True:
        rows = gh("repos/%s/commits/%s/status?per_page=100&page=%d" % (REPO_SLUG, sha, page)).get("statuses", [])
        for r in rows:
            if r.get("context") == CONTEXT:
                return r
        if len(rows) < 100:
            return None
        page += 1


def clone_source() -> str:
    """Where a job clones from: the poller's own checkout (a dedicated one, kept on develop), never another
    checkout on the machine, whose state can change under the job. SMOKE_POLL_SOURCE overrides it. Refused
    (ValueError): a relative path (a job would resolve it in the lane runner's directory), a path with no git
    repo, and the gate's checkout (GATE_CHECKOUT, default ~/repos/hiwave-macos), as when run by hand from there."""
    src = os.environ.get("SMOKE_POLL_SOURCE") or str(HERE.parents[1])
    gate = os.environ.get("GATE_CHECKOUT") or str(Path.home() / "repos/hiwave-macos")
    if not os.path.isabs(src):
        raise ValueError("clone source %r is not an absolute path" % src)
    if not (Path(src) / ".git").exists():
        raise ValueError("clone source %s holds no git repo" % src)
    if Path(src).resolve() == Path(gate).resolve():
        raise ValueError("clone source %s is the gate's checkout" % src)
    return src


def job_name(pr: int, sha: str) -> str:
    return "%s%d-%s" % (PREFIX, pr, sha[:8])


def alive(pid_file: Path) -> bool:
    """A running lane job is live unless its pid file names a dead pid (no pid file yet: just started)."""
    try:
        pid = int(pid_file.read_text().split()[1])
    except FileNotFoundError:
        return True
    except (OSError, IndexError, ValueError):
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        pass
    return True


def ours(q: Path) -> tuple[dict, set]:
    """{pr: queued job paths} of this poller's lane jobs not yet started, and the names of every smoke that holds
    a slot: this poller's live lane jobs plus any smoke's window phase, queued or running (it keeps its target)."""
    waiting, running = {}, set()
    for f in sorted((q / "lanes").glob(PREFIX + "*.cmd")):
        m = JOB.match(f.name[:-4])
        if m:
            waiting.setdefault(int(m.group(1)), []).append(f)
    for f in (q / "lanes" / "running").glob(PREFIX + "*.cmd"):
        if JOB.match(f.name[:-4]) and alive(f.with_suffix(".pid")):
            running.add(f.name[:-4])
    for f in q.glob("smoke*-w*.cmd"):   # the serial runner runs a job in place and moves it to done/ after EXIT
        if WINDOW.match(f.name[:-4]):
            running.add(f.name[:-4])
    return waiting, running


def holds(q: Path) -> dict:
    """{job name: seconds} of the queued jobs someone set aside as .cmd.held. By ctime, which the rename sets: the mtime is the place in the queue."""
    out = {}
    for f in [*q.glob("*.cmd.held"), *(q / "lanes").glob("*.cmd.held")]:
        try:
            out[f.name.removesuffix(".cmd.held")] = time.time() - f.stat().st_ctime
        except FileNotFoundError:   # back in the queue just now
            pass
    return out


def window_name(pr: int, sha: str) -> str:
    return "smoke%d-%s-w" % (pr, sha[:8])


def plan(prs: list[dict], status_of, waiting: dict, running: set, cap: int) -> tuple[list[dict], list[Path]]:
    """(PRs to queue, waiting jobs to drop). Skipped: drafts, forks (their code would run on the gate machine),
    `no-check`, heads that have a status or a job already. A newer head drops its PR's waiting older job;
    while the older job runs (lane or window phase) the newer head waits, so one PR never holds two slots."""
    queue, drop = [], []
    busy = {int(m.group(1)) for m in (JOB.match(n) or WINDOW.match(n) for n in running) if m}
    room = cap - len(running) - sum(len(v) for v in waiting.values())
    for p in prs:
        if p["draft"] or p["fork"] or "no-check" in p["labels"]:
            continue
        name = job_name(p["number"], p["sha"])
        old = waiting.get(p["number"], [])
        if name in running or any(f.name == name + ".cmd" for f in old):
            continue
        if status_of(p["sha"]) or p["number"] in busy:
            continue
        stale = [f for f in old if f.name != name + ".cmd"]
        if room <= 0 and not stale:   # a job for an old head gives its place to the new one's, also when more wait than the cap (put there by hand)
            continue
        drop += stale
        queue.append(p)
        room += len(stale) - 1
    return queue, drop


def job_body(pr: int, sha: str, develop: str, post: bool, source: str | None = None) -> str:
    """One PR's lane job."""
    return lane_body(job_name(pr, sha), "pre-merge smoke for #%d at %s (queued by scripts/gate/smoke_poll.py)" % (pr, sha[:8]),
                     "--pr %d --sha %s" % (pr, shlex.quote(sha)), "smoke%d-%s" % (pr, sha[:8]), [sha], develop, post, source)


def lane_body(name: str, what: str, args: str, out: str, heads: list[str], develop: str, post: bool, source: str | None = None,
              undo: str = "") -> str:
    """A lane job: its own tool copy (develop at queue time), checkout and target, removed after its last phase."""
    q = shlex.quote
    return """#!/bin/bash
# {name}: {what}
export PATH=$HOME/.venvs/gate/bin:/opt/homebrew/bin:/opt/homebrew/opt/rustup/bin:$PATH GIT_TERMINAL_PROMPT=0
A=$GATE_ARTIFACT_DIR; J="$A/{name}"; URL=https://github.com/{slug}.git
fail() {{   # the poller posted pending: a job that cannot start says so, or the head stays pending for good
  echo "smoke job could not start: $1"
  {fail_post}
  rm -rf "$J-tool" "$J-wt" "$J-target"
  exit 4
}}
rm -rf "$J-tool" "$J-wt" "$J-target"   # a run a restart ended may have left them
# local clones (hard links) of the poller's own checkout, pointed at the https remote (ssh has no key here)
for d in "$J-tool" "$J-wt"; do
  git clone -q --no-checkout {source} "$d" && git -C "$d" remote set-url origin "$URL" || fail clone
done
git -C "$J-tool" fetch -q origin develop && git -C "$J-tool" checkout -q --detach {develop} || fail "tool checkout"
cp -cR "$A/lane-target-$LANE_SLOT" "$J-target" 2>/dev/null || mkdir -p "$J-target" || fail target
cd "$J-wt" || fail cd
exec python "$J-tool/scripts/gate/smoke.py" lane {args} --wt "$J-wt" --out "$A/{out}" \\
  --target "$J-target"{post} --remove-after "$J-wt" --remove-after "$J-target" --remove-after "$J-tool" \\
  --remove-after "$A/{out}/bins"
""".format(name=name, what=what, args=args, out=out, develop=q(develop), slug=REPO_SLUG, source=q(source or clone_source()),
           post=" --post" if post else "",
           fail_post="\n  ".join('gh api -X POST repos/%s/statuses/%s -f state=error -f context=%s '
                      '-f "description=smoke job could not start: $1" >/dev/null || true' % (REPO_SLUG, q(sha), CONTEXT) for sha in heads)
           + undo if post else ":" + undo)


def post_status(sha: str, state: str, desc: str, enabled: bool) -> bool:
    """False when GitHub did not take it."""
    say("STATUS %s %s %s: %s" % (sha[:8], CONTEXT, state, desc))
    return not enabled or subprocess.run(["gh", "api", "-X", "POST", "repos/%s/statuses/%s" % (REPO_SLUG, sha), "-f", "state=" + state,
                                          "-f", "context=" + CONTEXT, "-f", "description=" + desc[:140]], capture_output=True, timeout=60).returncode == 0


def sweep(prs: list[dict], status: dict, q: Path, running: set, waiting: dict, post: bool, dry: bool, now: float,
          gh=gh_json, grouped: dict | None = None) -> None:
    """A head left `pending` by a job lost to a reboot or a kill: no lane job or window phase behind it, this
    poller's job did start (done/ has it), and nothing changed for LOST_S. It gets `error`. The job snapshot
    (`running`, `waiting`) is older than `status`, and the status is read again right before the post: a job that
    finished during the poll has posted its result, which must not be overwritten. `grouped`, {pr: group}, are the members
    of the groups with a live job (of that same snapshot): theirs stands for the PR's own. A member of a group whose job is gone gets its own check back.
    A job held by hand is not lost before HELD_S; it takes no slot meanwhile."""
    import group
    for p in prs:
        st = status.get(p["sha"])
        if not st or st.get("state") != "pending":
            continue
        name, w = job_name(p["number"], p["sha"]), window_name(p["number"], p["sha"])
        if name in running or any(re.fullmatch(re.escape(w) + r"\d*", r) for r in running) or any(f.name == name + ".cmd" for f in waiting.get(p["number"], [])):
            continue
        if p["number"] in (grouped or {}):
            continue
        of = IN_GROUP.match(st.get("description") or "")
        own = re.compile(r"(smk-|smoke)%s-.*" % re.escape(of[1]) if of else r"%s|%s\d*" % (re.escape(name), re.escape(w)))
        held = [age for n, age in holds(q).items() if own.fullmatch(n)]
        back = [*q.glob("smoke*-w*.cmd"), *(q / "lanes").glob("*.cmd"), *(f for f in (q / "lanes/running").glob("*.cmd") if alive(f.with_suffix(".pid")))]
        if any(age < HELD_S for age in held) or any(own.fullmatch(f.name[:-4]) for f in back):   # or let go since the snapshot
            continue
        if not (of or held) and not (q / "done" / (name + ".log")).exists():
            continue   # not this poller's job
        try:
            age = now - calendar.timegm(time.strptime(st.get("updated_at", ""), "%Y-%m-%dT%H:%M:%SZ"))
        except ValueError:
            continue
        if age < LOST_S:
            continue
        again = status_of(p["sha"], gh)
        if not again or again.get("state") != "pending" or again.get("description") != st.get("description"):
            continue
        say("%s: pending %d min with no live job behind it%s" % (name, age // 60, "; it was held by hand for %.1f h (limit %.0f)" % (max(held) / 3600, HELD_S / 3600) if held else ""))
        if of and not dry:
            group.back([{"pr": p["number"], "head": p["sha"]}], "the job of %s is gone" % of[1], post)
        elif not dry:
            post_status(p["sha"], "error", "smoke job lost (no live job behind this pending); remove the status to rerun", post)


def poll(post: bool, dry: bool, gh=gh_json, develop: str | None = None, now: float | None = None) -> int:
    import group   # it imports this module
    try:
        source = clone_source()
    except ValueError as e:
        say("not polling: %s" % e)
        return 2
    q = qdir()
    grouped = group.grouped()
    waiting, running = ours(q)   # before the statuses: a job not live now cannot start during this poll (the lock)
    every = open_prs(gh)
    if post and not dry:
        try:
            cleanup.mark_old_heads({p["number"]: p["sha"] for p in every})
            if cleanup.sweep_early():
                say("disk %d GB free: a sweep started now" % cleanup.free_gb())
        except Exception as e:  # noqa: BLE001 - the checks go on without it
            say("disk: %s: %s" % (type(e).__name__, str(e)[:200]))
    mine = [p for p in every if not p["fork"]]   # a draft or no-check PR may still carry a pending of ours
    status = {p["sha"]: status_of(p["sha"], gh) for p in mine}
    sweep(mine, status, q, running, waiting, post, dry, now or time.time(), gh, grouped)
    prs = [p for p in mine if not (p["draft"] or "no-check" in p["labels"])]
    free = shutil.disk_usage(q).free // (1 << 30)
    floor = limits.get("DISK_SMOKE_MIN_GB")   # above the build floor: a smoke grows its target by ~7 GB
    if free < floor:
        say("disk %d GB free < %d: nothing queued" % (free, floor))
        return 0
    develop = develop or gh("repos/%s/commits/develop" % REPO_SLUG)["sha"]
    last = last_smokes(q)
    prs.sort(key=lambda p: slot_order(p, last))
    queue, drop = plan(prs, lambda sha: status[sha] is not None, waiting, running, CAP)
    started = set()   # PRs whose old job a lane started before the drop: that job holds the slot instead
    for f in ([] if dry else drop):
        held = f.with_name(f.name + ".dropped")
        try:
            f.rename(held)   # atomic against the lane runner's mv of the same file: exactly one of them wins
        except FileNotFoundError:
            started.add(int(JOB.match(f.name[:-4]).group(1)))
            continue
        m = re.search(r"--sha ([0-9a-f]{40})", held.read_text())
        held.unlink()
        say("dropped %s: a newer head replaces it" % f.name)
        if m:   # its `pending` would otherwise stay on the old head
            post_status(m.group(1), "error", "superseded by a newer head; not run", post)
    for p in queue:
        name = job_name(p["number"], p["sha"])
        if p["number"] in started:
            say("not queuing %s: a lane started its old job first" % name)
            continue
        if dry:
            say("would queue %s" % name)
            continue
        tmp = q / "lanes" / (name + ".cmd.tmp")
        tmp.write_text(job_body(p["number"], p["sha"], develop, post, source))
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
        try:
            for name in [] if a.dry_run else chrome_rule.look():
                say("held %s: it would start Chrome without the keychain switches (its log says where)" % name)
        except Exception as e:   # a look that fails must not cost the poll
            say("chrome_rule: %s: %s" % (type(e).__name__, e))
        return poll(a.post, a.dry_run)


if __name__ == "__main__":
    sys.exit(main())
