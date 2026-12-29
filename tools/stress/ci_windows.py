#!/usr/bin/env python3
"""CI jobs that ran inside a time window, read from the CI runners' own job records (CI-OVERLAP-DETECT).

    HIWAVE_CI_DIAG="<runner>/_diag:<runner>/_diag" python3 tools/stress/ci_windows.py --from <epoch> --to <epoch>

A timed run must not share the machine with a CI job. A watcher that samples for CI processes every few seconds
misses a short job (a 7 s compile inside a 20 s run went unseen twice on 2026-12-17). This reads what the
runners themselves wrote instead: a GitHub Actions runner writes one `_diag/Worker_<YYYYMMDD-HHMMSS>-utc.log`
per job, named for the job's start (UTC, to the second) and last written when the job ends. A job counts
when its [start, end] meets the window at all, edges included (both are whole seconds). A job still running
counts until now (its runner's newest record, recently written, without its closing line).

A job sets a run aside only when it did work inside the run for MIN_OVERLAP_S or more (NIGHTLY-CONTAM-MIN,
2026-12-18: the 02:00 periodic run threw out five runs, two ~38 min JetStream runs among them, for 2 s jobs that
cannot move such a score). A shorter one is still found and named, as a note: run.py keeps it in the record's
`ci_short`, and the command line prints it on stderr without changing its exit.

On a runner with the pre-job hook (`job-started.sh`, which holds a job while a timed run holds gate.busy), a job
works in two spans: from its arrival to the hook's start (the runner downloads and unpacks the job's actions before
the hook: actions/runner JobExtension InitializeJob, PrepareActionsAsync), and from the hook's release to its end.
The first always counts. While the hook holds the job (its process alive, and its command the hook's, not a
reused process id) nothing else does. A hook that cannot be shown to be holding the job (no stamp or process
line, its process gone with no finish line) does not excuse it: the job counts from its arrival to its end.

HIWAVE_CI_DIAG lists the runners' `_diag` folders (separated by ':'; each may be a glob). Unset, naming a
folder that is missing, has no listener log (Runner_*-utc.log: a live runner always keeps one there, so an
empty folder or a runner's root fails too), or cannot be listed and searched, a glob that finds none, a record
that cannot be inspected or has no real date in its name, or any other error: the check cannot tell and says so
(NotChecked; exit 2). "No CI" is only ever said of records that were all read.

Fail closed means a bad setting starves the measurements: a runner removed or re-registered while still named, a
glob that stops matching, one stray bad Worker_ record, or records the measuring account cannot search make every
run "not checked" (set aside by the gate, unscored by report.py) until the setting is fixed. The gate prints how
many timed runs were not checked in its summary (gate_busy.sh `gate_ci_unchecked_summary`), so such a day is seen
the same day.

Exit code: 0 no CI job in the window for MIN_OVERLAP_S or more (shorter ones are "note:" lines on stderr), 1 one
or more (one line each on stdout), 2 the records could not be read.
"""
import argparse
import calendar
import glob
import os
import re
import subprocess
import sys
import time

ENV = "HIWAVE_CI_DIAG"
WORKER = re.compile(r"^Worker_(\d{8}-\d{6})-utc\.log$")
LISTENER = re.compile(r"^Runner_\d{8}-\d{6}-utc\.log$")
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


def _text(path):
    """A record's text; NotChecked when it cannot be read."""
    try:
        with open(path, "rb") as f:
            return f.read().decode("utf-8", "replace")
    except OSError as e:
        raise NotChecked("runner record %s cannot be read (%s)" % (path, e))


def _is_hook(pid):
    """The process `pid` is alive and its command names the hook (R1 on #2002: a process id the system has since
    given to another process does not hold the job). Anything that cannot be shown is False: the job counts."""
    try:
        # -ww: unlimited width. Without a terminal, procps (Linux) cuts the command at 80 columns, so a hook under a long
        # path lost its name and the job counted (script-guards red on Linux since #2002); BSD ps takes -ww the same.
        out = subprocess.run(["ps", "-ww", "-p", str(int(pid)), "-o", "command="], capture_output=True, text=True,
                             timeout=10)
    except (OSError, ValueError, subprocess.SubprocessError):
        return False
    return out.returncode == 0 and HOOK in out.stdout


def _stamp(text, at):
    """Epoch seconds of the `[YYYY-MM-DD HH:MM:SSZ` stamp opening the line that holds offset `at`; None without one."""
    line = text[text.rfind("\n", 0, at) + 1:]
    m = re.match(STAMP, line)
    return calendar.timegm(time.strptime(m.group(1), "%Y-%m-%d %H:%M:%S")) if m else None


def hook_state(path):
    """The job's pre-job hook, from its Worker log, as (state, hook start, release) in epoch seconds:
    ("none", None, None) without a hook; ("released", start, t) when the hook process finished at t; ("held", start,
    None) while a live process whose command is the hook runs. A hook that cannot be shown to be holding the job (no
    stamp or process line, or its process gone or not the hook, with no finish line) is ("unknown", start, None): the
    job counts from its arrival to its end (fail closed, R2 and R1 on #2002)."""
    text = _text(path)
    at = text.find("/%s'" % HOOK)
    if at < 0:
        return "none", None, None
    start = _stamp(text, at)
    started = re.compile(r"Process started with process id (\d+)").search(text, at)
    if start is None or not started:
        return "unknown", start, None
    done = re.compile(STAMP + r"INFO ProcessInvokerWrapper\] Finished process %s " % started.group(1), re.M).search(
        text, started.end())
    if done:
        return "released", start, calendar.timegm(time.strptime(done.group(1), "%Y-%m-%d %H:%M:%S"))
    return ("held", start, None) if _is_hook(int(started.group(1))) else ("unknown", start, None)


# A running job's Worker log is written about every 10 s (R2 on #2002: the longest gap in 1,387 logs was 11 s), so
# its last write can be that old. A runner's newest record without its closing line, written within this many
# seconds, is a job still running: it counts until now. Older than that, it was cut off (a runner that died), and
# its last write is its end.
RUNNING_FRESH_S = 120
# A CI job beside a timed run counts (sets the run aside) only when it did work inside the run for this many
# seconds or more; a shorter one is a note (NIGHTLY-CONTAM-MIN).
MIN_OVERLAP_S = 30
COMPLETED = "Job completed."


def jobs(diag, now=None):
    """[(start, end, file name)] for every job record in one runner's `_diag` folder, in epoch seconds."""
    now = time.time() if now is None else now
    try:
        names = os.listdir(diag)
    except OSError as e:
        raise NotChecked("runner records folder %s cannot be listed (%s)" % (diag, e))
    if not any(LISTENER.match(n) for n in names):
        # A live runner always keeps its listener log (Runner_*-utc.log) here: a folder without one, empty or not, is
        # not a runner's records folder (a runner's root named instead of its `_diag`, or records renamed).
        raise NotChecked("runner records folder %s has no listener log (Runner_*-utc.log)" % diag)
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
        if now - newest[1] <= RUNNING_FRESH_S and COMPLETED not in _text(os.path.join(diag, newest[2])):
            newest[1] = max(newest[1], int(now + 0.999))
    return [tuple(j) for j in out]


def spans(diag, start, end, name):
    """The spans [from, to] in which the job did work on its runner. Without the pre-job hook: arrival to end. With
    it: arrival to hook start always (the runner downloads and unpacks the job's actions before it starts the hook:
    actions/runner JobExtension InitializeJob, PrepareActionsAsync; R1 on #2002), then the release to the end; a hook
    whose hold cannot be shown leaves the job counted to its end."""
    state, hook_start, released = hook_state(os.path.join(diag, name))
    if state == "none" or hook_start is None:
        return [[start, end]]
    pre = [start, max(start, min(hook_start, end))]
    if state == "held":
        return [pre]
    if state == "released":
        return [pre, [max(start, released), end]] if released <= end else [pre]
    return [[start, end]]


def overlapping(spec, t0, t1):
    """Every CI job that did work in [t0, t1] (epoch seconds), as dicts: runner, log, start, end (the first and last
    second of its spans that meet the window), spans (those spans), overlap_s (the seconds of those spans inside the
    window). NotChecked when any of the runners' records cannot be read."""
    t0, t1 = int(t0), int(t1 + 0.999)  # the window out to whole seconds, as the records are
    hits = []
    for diag in folders(spec):
        runner = os.path.basename(os.path.dirname(os.path.abspath(diag)))
        for start, end, name in jobs(diag):
            if not (start <= t1 and end >= t0):
                continue
            # The hook is read only for jobs whose record meets the window, so a check reads a few logs, not all.
            met = [sp for sp in spans(diag, start, end, name) if sp[0] <= t1 and sp[1] >= t0]
            if met:
                inside = sum(min(sp[1], t1) - max(sp[0], t0) for sp in met)
                hits.append({"runner": runner, "log": name, "start": met[0][0], "end": met[-1][1], "spans": met,
                             "overlap_s": inside})
    return sorted(hits, key=lambda h: (h["start"], h["runner"]))


def split(hits):
    """(counted, short): the jobs that did work inside the run for MIN_OVERLAP_S or more, and the rest."""
    counted = [h for h in hits if h["overlap_s"] >= MIN_OVERLAP_S]
    return counted, [h for h in hits if h["overlap_s"] < MIN_OVERLAP_S]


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
    counted, short = split(hits)
    for hit in short:
        print("note: %s, under %d s beside the run: not counted" % (describe(hit), MIN_OVERLAP_S), file=sys.stderr)
    for hit in counted:
        print(describe(hit))
    return 1 if counted else 0


if __name__ == "__main__":
    sys.exit(main())
