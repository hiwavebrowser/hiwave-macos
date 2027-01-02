#!/usr/bin/env python3
"""job_guard.py RUNNING_DIR LOG_DIR: one look at the running lane jobs, by the lanes runner (aftermath_lanes.sh) at each of its looks.
A job whose processes together hold more than LANES_JOB_MAX_GB is ended, and its log says so (2026-12-25: one grew to 47 GB
in 23 minutes on a 64 GB machine). A job whose log has had no new line for LANES_QUIET_MIN minutes is named once for each silence; it goes on.
Prints one line for each, which the runner logs. The memory is the footprint macOS itself counts by (compressed pages included).
Not seen: a process that left the job's tree (its parent ended first)."""
import ctypes
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

GRACE_S = 5   # between SIGTERM and SIGKILL


def table() -> dict:
    """{pid: (ppid, command)}"""
    out = subprocess.run(["ps", "-axww", "-o", "pid=,ppid=,command="], capture_output=True, text=True, errors="replace", timeout=20).stdout
    return {int(r[0]): (int(r[1]), r[2]) for r in (l.split(None, 2) for l in out.splitlines()) if len(r) == 3}


def tree(root: int, procs: dict) -> list:
    kids = {}
    for p, (parent, _) in procs.items():
        kids.setdefault(parent, []).append(p)
    out = [root]
    for p in out:
        out += kids.get(p, [])
    return out


def usage(pid: int) -> tuple:
    """(footprint in bytes, start time); (0, 0) for a process that is gone. rusage_info_v0: 16 bytes of uuid, then
    64-bit fields, of which ri_phys_footprint is the eighth and ri_proc_start_abstime the ninth."""
    buf = (ctypes.c_uint64 * 32)()
    return (buf[9], buf[10]) if ctypes.CDLL("/usr/lib/libproc.dylib").proc_pid_rusage(pid, 0, buf) == 0 else (0, 0)


def end(pids: list) -> None:
    """SIGTERM, parents first (a script must not go on to its next command), then SIGKILL for what is still the same process."""
    began = {p: usage(p)[1] for p in pids}

    def left():
        return [p for p in pids if began[p] and usage(p)[1] == began[p]]
    for sig, wait in ((signal.SIGTERM, GRACE_S), (signal.SIGKILL, 1)):
        for p in left():
            try:
                os.kill(p, sig)
            except OSError:
                pass
        until = time.time() + wait
        while left() and time.time() < until:
            time.sleep(0.1)


def look(running: Path, logs: Path, max_gb: int, quiet_min: int) -> None:
    procs = table()
    for f in sorted(running.glob("*.pid")):
        name, log = f.stem, logs / (f.stem + ".log")
        try:
            root = int(f.read_text().split()[1])
            wrote = log.stat().st_mtime
        except (OSError, ValueError, IndexError):
            continue   # it ended just now
        if "/%s.cmd" % name not in procs.get(root, (0, ""))[1]:
            continue   # its pid is another process by now
        pids = tree(root, procs)
        held = {p: usage(p)[0] / 1e9 for p in pids}
        total, most = sum(held.values()), max(held, key=held.get)
        if total > max_gb:
            why = "its processes held %.1f GB of memory, more than LANES_JOB_MAX_GB (%d); most: %s %.1f GB" % (
                total, max_gb, procs[most][1].split()[0].rsplit("/", 1)[-1], held[most])
            with log.open("a") as out:
                out.write("GUARD ended this job: %s\n" % why)
            end(pids[1:])   # not lane_job.sh itself: it leaves the exit code, and a signal to it would read as a shutdown
            print("guard: ended %s: %s" % (name, why))
            continue
        said = running / (name + ".quiet")
        if time.time() - wrote >= quiet_min * 60 and not (said.exists() and said.read_text() == str(wrote)):
            said.write_text(str(wrote))
            print("guard: quiet: %s has written nothing to its log for %d min" % (name, quiet_min))


if __name__ == "__main__":
    look(Path(sys.argv[1]), Path(sys.argv[2]), int(os.environ["LANES_JOB_MAX_GB"]), int(os.environ["LANES_QUIET_MIN"]))
