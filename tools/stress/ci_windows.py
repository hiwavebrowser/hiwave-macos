#!/usr/bin/env python3
"""CI jobs that ran inside a time window, read from the CI runners' own job records (CI-OVERLAP-DETECT).

    HIWAVE_CI_DIAG="<runner>/_diag:<runner>/_diag" python3 tools/stress/ci_windows.py --from <epoch> --to <epoch>

A timed run must not share the machine with a CI job. A watcher that samples for CI processes every few seconds
misses a short job (a 7 s compile inside a 20 s run went unseen twice on 2026-12-17). This reads what the
runners themselves wrote instead: a GitHub Actions runner writes one `_diag/Worker_<YYYYMMDD-HHMMSS>-utc.log`
per job, named for the job's start (UTC, to the second) and last written when the job ends. A job counts
when its [start, end] meets the window at all, edges included (both are whole seconds). A job still running
has a recent last write, so it counts too. On a runner with the pre-job hook (`job-started.sh`, which holds a job
while a timed run holds gate.busy), the job's work starts when the hook process finishes, as its Worker log
records: a job held until the run ended did not run beside it.

HIWAVE_CI_DIAG lists the runners' `_diag` folders (separated by ':'; each may be a glob). Unset, or naming
no folder that can be read, the check cannot tell and says so (NotChecked; exit 2): "no CI" is only ever
said of records that were read.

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
    """The `_diag` folders to read: `spec` (a list of paths or globs), else HIWAVE_CI_DIAG."""
    if spec is None:
        raw = os.environ.get(ENV, "")
        if not raw.strip():
            raise NotChecked("%s is not set: no runner records to read" % ENV)
        spec = [p for p in raw.split(":") if p.strip()]
    found = sorted({d for pattern in spec for d in glob.glob(pattern) if os.path.isdir(d) and os.access(d, os.R_OK)})
    if not found:
        raise NotChecked("no readable runner records folder in %s" % ":".join(spec))
    return found


def hook_end(path):
    """When the job's pre-job hook process finished (epoch seconds), from its Worker log; None without one."""
    try:
        with open(path, errors="replace") as f:
            text = f.read()
    except OSError:
        return None
    at = text.find("/%s'" % HOOK)
    if at < 0:
        return None
    started = re.compile(r"Process started with process id (\d+)").search(text, at)
    if not started:
        return None
    done = re.compile(STAMP + r"INFO ProcessInvokerWrapper\] Finished process %s " % started.group(1), re.M).search(text, started.end())
    if not done:
        return None  # the hook is still holding the job
    return calendar.timegm(time.strptime(done.group(1), "%Y-%m-%d %H:%M:%S"))


def _hook_running(path):
    """The job's pre-job hook was started and has not finished: the job is still being held."""
    try:
        with open(path, errors="replace") as f:
            return ("/%s'" % HOOK) in f.read()
    except OSError:
        return False


def jobs(diag):
    """[(start, end, file name)] for every job record in one runner's `_diag` folder, in epoch seconds."""
    out = []
    for name in os.listdir(diag):
        m = WORKER.match(name)
        if not m:
            continue
        try:
            start = calendar.timegm(time.strptime(m.group(1), "%Y%m%d-%H%M%S"))
            end = int(os.stat(os.path.join(diag, name)).st_mtime)
        except (ValueError, OSError):
            continue
        out.append((start, max(start, end), name))
    return out


def overlapping(spec, t0, t1):
    """Every CI job whose [start, end] meets [t0, t1] (epoch seconds), as dicts: runner, log, start, end."""
    t0, t1 = int(t0), int(t1 + 0.999)  # the window out to whole seconds, as the records are
    hits = []
    for diag in folders(spec):
        runner = os.path.basename(os.path.dirname(os.path.abspath(diag)))
        for start, end, name in jobs(diag):
            if not (start <= t1 and end >= t0):
                continue
            # A job the pre-job hook held: its work starts when the hook let it go (read only for jobs that
            # met the window, so a check reads a few logs, not every one).
            released = hook_end(os.path.join(diag, name))
            if released is not None:
                if released > t1:
                    continue
                start = max(start, released)
            elif _hook_running(os.path.join(diag, name)):
                continue  # still held: nothing of the job has run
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
        print("ci_windows: %s" % e, file=sys.stderr)
        return 2
    for hit in hits:
        print(describe(hit))
    return 1 if hits else 0


if __name__ == "__main__":
    sys.exit(main())
