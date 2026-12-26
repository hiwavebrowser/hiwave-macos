"""GATE-FD-LIMIT: the open-file limit the gate's test programs run under, and how many files each one held.

The serial queue's jobs inherit the limit of the Terminal tab their runner was started in: 2560 on Aftermath (a login shell
over SSH has 256). The engine's tests keep the sockets of their local servers open until the test program ends, most of
them on purpose (crates/rustkit-engine/src/tests/test_server.rs), so the headless suite needs more with every test added:
in batch 2388's check (2026-12-24) its last 101 tests failed with "Too many open files", and passed by themselves.
The gate now raises its own limit to what the lanes runner gives its jobs (aftermath_lanes.sh, LANE-FD-LIMIT).

A higher limit also hides a leak that a low one would have stopped. So every cargo command that runs test programs leaves a
line in times.txt with the most files one of them held at once: read it next to the line of an earlier run.
"""
from __future__ import annotations

import ctypes
import os
import resource
import struct
import subprocess
import sys
import threading

LIMIT = int(os.environ.get("AFTERMATH_LANES_NOFILE") or 10240)
EVERY_S = 2.0
SOCKET = 2   # proc_info.h, PROX_FDTYPE_SOCKET


def raise_limit(want: int = LIMIT) -> int:
    """Raise this process's soft limit to `want` (its children inherit it), never lower it. Returns the limit in force."""
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    if soft == resource.RLIM_INFINITY or soft >= want:
        return soft
    try:
        resource.setrlimit(resource.RLIMIT_NOFILE, (want if hard == resource.RLIM_INFINITY else min(want, hard), hard))
    except (ValueError, OSError):
        pass   # the line in times.txt names the limit that is in force
    return resource.getrlimit(resource.RLIMIT_NOFILE)[0]


def count(pid: int) -> tuple[int, int]:
    """(open files, sockets among them) of one process; (0, 0) when it is gone or not ours to read."""
    if sys.platform == "darwin":
        lib = ctypes.CDLL("/usr/lib/libproc.dylib")
        room = lib.proc_pidinfo(pid, 1, ctypes.c_uint64(0), None, 0)   # 1 = PROC_PIDLISTFDS, 8 bytes a descriptor
        if room <= 0:
            return 0, 0
        buf = ctypes.create_string_buffer(room + 64 * 8)
        got = lib.proc_pidinfo(pid, 1, ctypes.c_uint64(0), buf, len(buf))
        kinds = [k for _, k in struct.iter_unpack("iI", buf.raw[:max(got, 0) // 8 * 8])]
        return len(kinds), kinds.count(SOCKET)
    try:
        fds = os.listdir("/proc/%d/fd" % pid)
    except OSError:
        return 0, 0
    socks = 0
    for fd in fds:
        try:
            socks += os.readlink("/proc/%d/fd/%s" % (pid, fd)).startswith("socket:")
        except OSError:
            pass
    return len(fds), socks


def programs(targets: set[str]) -> list[tuple[int, str]]:
    """(pid, name) of the running programs that cargo built as tests in one of the target dirs."""
    out = subprocess.run(["ps", "-axo", "pid=,args="], capture_output=True, text=True).stdout
    found = []
    for line in out.splitlines():
        pid, _, args = line.strip().partition(" ")
        prog = args.strip().split(" ")[0]
        if "/deps/" in prog and any(prog.startswith(t + "/") for t in targets):
            found.append((int(pid), prog.rsplit("/", 1)[1]))
    return found


class Watch:
    """`with Watch(target) as w:` around a cargo command; `w.line()` afterwards ("" when no test program was seen)."""

    def __init__(self, target, every_s: float = EVERY_S):
        self.targets, self.every_s = {str(target), os.path.realpath(str(target))}, every_s
        self.most: dict[str, tuple[int, int]] = {}
        self._end = threading.Event()
        self._t = threading.Thread(target=self._run, daemon=True)

    def _run(self):
        while not self._end.wait(self.every_s):
            try:
                for pid, name in programs(self.targets):
                    self.most[name] = max(self.most.get(name, (0, 0)), count(pid))
            except (OSError, ValueError):
                pass   # a missed sample, never the suite's problem

    def __enter__(self):
        self._t.start()
        return self

    def __exit__(self, *exc):
        self._end.set()
        self._t.join(timeout=10)

    def line(self) -> str:
        if not self.most:
            return ""
        name, (n, socks) = max(self.most.items(), key=lambda kv: kv[1])
        return "most open files at once: %d, %d of them sockets (%s; limit %d)" % (
            n, socks, name, resource.getrlimit(resource.RLIMIT_NOFILE)[0])
