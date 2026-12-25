#!/usr/bin/env python3
"""A crate's lib tests in two halves side by side: built once, then the test program twice, each with its own half (the split of
smoke.py's shards). For a lane job that runs the whole engine suite, which takes over half an hour in one row.

    two_halves.py test -p rustkit-engine --lib --features headless      # cargo's arguments; shared_build.sh: halves test -p ...

Ends 0 only when both halves pass and ran every test they were given; 97 when one ran fewer (it crashed or was cut off)."""
import os
import shlex
import subprocess
import sys
import threading
from pathlib import Path

import smoke

OUT = threading.Lock()


def half(cmd: list, cwd: Path, env: dict, names: list, got: list) -> None:
    """Its lines as they come, whole ones; the failures at its end in one piece, not mixed with the other half's."""
    p = subprocess.Popen([*cmd, "--exact", *names], cwd=str(cwd), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    end = []
    for line in p.stdout:
        if end or line == "failures:\n":
            end.append(line)
        else:
            with OUT:
                print(line, end="", flush=True)
            if m := smoke.RESULT.match(line):
                got.extend(map(int, m.groups()))
    for line in end:
        if m := smoke.RESULT.match(line):
            got.extend(map(int, m.groups()))
    with OUT:
        print("".join(end), end="", flush=True)
    got.insert(0, p.wait())


def main(args: list) -> int:
    if "--lib" not in args or "--" in args:
        print("two_halves: cargo's arguments for one crate's --lib tests, without names")
        return 2
    r = subprocess.run(["cargo", *args, "--no-run", "--message-format=json-render-diagnostics"], stdout=subprocess.PIPE, text=True)
    libs = [(exe, pkg) for _, kind, exe, pkg in smoke.built_tests(r.stdout) if kind == "lib"]
    if r.returncode or len(libs) != 1:
        print("two_halves: the build ended %d with %d lib test programs, one is needed" % (r.returncode, len(libs)))
        return r.returncode or 2
    exe, pkg = libs[0]
    env = {**os.environ, "CARGO_MANIFEST_DIR": str(pkg)}
    for line in smoke.cargo_env(Path.cwd()).splitlines():
        k, _, v = line.removeprefix("export ").partition("=")
        env[k] = shlex.split(v)[0]
    names = [l[:-len(": test")] for l in subprocess.run([exe, "--list", "--format", "terse"], cwd=str(pkg), env=env, capture_output=True,
             text=True, check=True).stdout.splitlines() if l.endswith(": test")]
    parts = [p for p in smoke.partition(names, 2, 0.5) if p]   # without names --exact runs everything
    print("two_halves: %d tests, %s side by side" % (len(names), " and ".join(str(len(p)) for p in parts)), flush=True)
    got = [[] for _ in parts]
    ts = [threading.Thread(target=half, args=([exe], pkg, env, p, g)) for p, g in zip(parts, got)]
    for t in ts:
        t.start()
    for t in ts:
        t.join()
    total = [sum(g[i] for g in got if len(g) == 4) for i in (1, 2, 3)]
    print("two_halves: %d passed, %d failed, %d ignored of %d" % (*total, len(names)))
    short = [i for i, (g, p) in enumerate(zip(got, parts), 1) if sum(g[1:]) != len(p)]
    if short:
        print("two_halves: half %s did not run all its tests (ended %s)" % (" and ".join(map(str, short)), ", ".join(str(g[0]) for g in got)))
        return 97
    return max(abs(g[0]) for g in got) if got else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
