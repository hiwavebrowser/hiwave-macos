#!/usr/bin/env python3
"""CI jobs that ran inside a time window, read from the CI runners' own job records (CI-OVERLAP-DETECT).

    HIWAVE_CI_DIAG="<runner>/_diag:<runner>/_diag" python3 tools/stress/ci_windows.py --from <epoch> --to <epoch>

A timed run must not share the machine with a CI job. A watcher that samples for CI processes every few seconds
misses a short job (a 7 s compile inside a 20 s run went unseen twice on 2026-12-17). This reads what the
runners themselves wrote instead: a GitHub Actions runner writes one `_diag/Worker_<YYYYMMDD-HHMMSS>-utc.log`
per job, named for the job's start (UTC, to the second) and last written when the job ends. A job counts
when its [start, end] meets the window at all, edges included (both are whole seconds). A job still running
counts until now (its runner's newest record, recently written, without its closing line). On a runner with the pre-job hook (`job-started.sh`, which holds a job
while a timed run holds gate.busy), the job's work starts when the hook process finishes, as its Worker log
records: a job held until the run ended did not run beside it. A hook that cannot be shown to be holding the job
(its process gone, no finish line) does not excuse it: the job counts from its arrival.

HIWAVE_CI_DIAG lists the runners' `_diag` folders (separated by ':'; each may be a glob). Unset, naming a
folder that is missing, empty, or cannot be listed and searched, a glob that finds none, a record that cannot be
inspected or has no real date in its name, or any other error: the check cannot tell and says so (NotChecked;
exit 2). "No CI" is only ever said of records that
were all read.

Exit code: 0 no CI job in the window, 1 one or more (one line each), 2 the records could not be read.
"""
import argparse
import calendar
import glob
import os
import re
import sys
import time

ENV = "HIWAVE_CI_DIAG"
WORKER = re.compile(r"^Worker_(\d{8}-\d{6})-utc\.log$")
HOOK = os.environ.get("HIWAVE_CI_HOOK", "job-started.sh")  # the pre-job hook's file name
STAMP = r"^\[(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})Z "


class NotChecked(Exception):
    """The runners' records could not be read, so nothing can be said about CI in the window."""


def folders(spec=None):
    """The `_diag` folders to read: `spec` (a list of paths or globs), else HIWAVE_CI_DIAG. Every path named, and
    every folder a glob finds, must be one this process can list and search: anything else is NotChecked, never
    a folder quietly left out (R2 on #2002)."""
    if spec is None:
        raw = os.environ.get(ENV, "")
        if not raw.strip():
            raise NotChecked("%s is not set: no runner records to read" % ENV)
        spec = [p for p in raw.split(":") if p.strip()]
    if not spec:
        raise NotChecked("no runner records folder named")
    found = set()
    for pattern in spec:
        matches = glob.glob(pattern) if glob.has_magic(pattern) else [pattern]
        if not matches:
            raise NotChecked("%s names no runner records folder" % pattern)
        for d in matches:
            if not os.path.isdir(d) or not os.access(d, os.R_OK | os.X_OK):
                raise NotChecked("runner records folder %s cannot be read" % d)
            found.add(d)
    return sorted(found)


def _text(path, tail=None):
    """A record's text (its last `tail` bytes if given); NotChecked when it cannot be read."""
    try:
        with open(path, "rb") as f:
            if tail is not None:
                f.seek(0, os.SEEK_END)
                f.seek(max(0, f.tell() - tail))
            return f.read().decode("utf-8", "replace")
    except OSError as e:
        raise NotChecked("runner record %s cannot be read (%s)" % (path, e))


def _alive(pid):
    # Known limit (delta R2 on #2002): a hook process id the system has since given to another process reads as
    # alive, and that job is skipped as held. Not handled here; see the review.
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True  # another account's process (the runner's): it exists
    except OSError:
        return False
    return True


def hook_state(path):
    """The job's pre-job hook, from its Worker log: ("none", None) without one, ("released", t) when the hook
    process finished at t (epoch seconds), ("held", None) while that process is alive. A hook that started but
    cannot be shown to be holding the job (no process line, or its process is gone with no finish line) is
    ("unknown", None): the job counts from its arrival (fail closed, R2 on #2002)."""
    text = _text(path)
    at = text.find("/%s'" % HOOK)
    if at < 0:
        return "none", None
    started = re.compile(r"Process started with process id (\d+)").search(text, at)
    if not started:
        return "unknown", None
    done = re.compile(STAMP + r"INFO ProcessInvokerWrapper\] Finished process %s " % started.group(1), re.M).search(
        text, started.end())
    if done:
        return "released", calendar.timegm(time.strptime(done.group(1), "%Y-%m-%d %H:%M:%S"))
    return ("held", None) if _alive(int(started.group(1))) else ("unknown", None)


# A running job's Worker log is written about every 10 s (R2 on #2002: the longest gap in 1,387 logs was 11 s), so
# its last write can be that old. A runner's newest record without its closing line, written within this many
# seconds, is a job still running: it counts until now. Older than that, it was cut off (a runner that died), and
# its last write is its end.
RUNNING_FRESH_S = 120
COMPLETED = "Job completed."


def jobs(diag, now=None):
    """[(start, end, file name)] for every job record in one runner's `_diag` folder, in epoch seconds."""
    now = time.time() if now is None else now
    try:
        names = os.listdir(diag)
    except OSError as e:
        raise NotChecked("runner records folder %s cannot be listed (%s)" % (diag, e))
    if not names:
        # A live runner always keeps its listener log here: an empty folder is not a runner's records.
        raise NotChecked("runner records folder %s is empty" % diag)
    out = []
    for name in names:
        m = WORKER.match(name)
        if not m:
            continue
        try:
            start = calendar.timegm(time.strptime(m.group(1), "%Y%m%d-%H%M%S"))
        except ValueError:
            raise NotChecked("runner record %s has no real date in its name" % name)
        try:
            end = int(os.stat(os.path.join(diag, name)).st_mtime)
        except OSError as e:
            raise NotChecked("runner record %s cannot be inspected (%s)" % (name, e))
        out.append([start, max(start, end), name])
    if out:
        newest = max(out, key=lambda j: j[0])
        if now - newest[1] <= RUNNING_FRESH_S and COMPLETED not in _text(os.path.join(diag, newest[2]), tail=4096):
            newest[1] = max(newest[1], int(now + 0.999))
    return [tuple(j) for j in out]


def overlapping(spec, t0, t1):
    """Every CI job whose [start, end] meets [t0, t1] (epoch seconds), as dicts: runner, log, start, end.
    NotChecked when any of the runners' records cannot be read."""
    t0, t1 = int(t0), int(t1 + 0.999)  # the window out to whole seconds, as the records are
    hits = []
    for diag in folders(spec):
        runner = os.path.basename(os.path.dirname(os.path.abspath(diag)))
        for start, end, name in jobs(diag):
            if not (start <= t1 and end >= t0):
                continue
            # A job the pre-job hook held: its work starts when the hook let it go (read only for jobs that
            # met the window, so a check reads a few logs, not every one).
            state, released = hook_state(os.path.join(diag, name))
            if state == "held":
                continue  # the hook's process is alive: nothing of the job has run
            if state == "released":
                if released > t1:
                    continue
                start = max(start, released)
            hits.append({"runner": runner, "log": name, "start": start, "end": end})
    return sorted(hits, key=lambda h: (h["start"], h["runner"]))


def describe(hit):
    fmt = lambda t: time.strftime("%H:%M:%S", time.localtime(t))  # noqa: E731
    return "CI job on %s %s-%s (%d s; %s)" % (hit["runner"], fmt(hit["start"]), fmt(hit["end"]),
                                              hit["end"] - hit["start"], hit["log"])


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--from", dest="t0", type=float, required=True, help="window start, epoch seconds")
    ap.add_argument("--to", dest="t1", type=float, required=True, help="window end, epoch seconds")
    args = ap.parse_args()
    try:
        hits = overlapping(None, args.t0, args.t1)
    except NotChecked as e:
        print("ci_windows: not checked: %s" % e, file=sys.stderr)
        return 2
    except Exception as e:  # noqa: BLE001  any other failure is "not checked" (2), never a hit (1) or a traceback
        print("ci_windows: not checked: %s: %s" % (type(e).__name__, e), file=sys.stderr)
        return 2
    for hit in hits:
        print(describe(hit))
    return 1 if hits else 0


if __name__ == "__main__":
    sys.exit(main())
