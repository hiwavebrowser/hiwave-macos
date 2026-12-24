#!/usr/bin/env python3
"""The gate's script tests (scripts/tests), each file in a pytest of its own, JOBS of them side by side.

    script_tests.py [--jobs 3] [DIR]      from the checkout's root; ends in pytest's own kind of summary line, which the counts stage reads

One pytest for all of them took 1,665 s beside busy lanes on 2026-12-24, of the 1,800 s it has. No test can fall between the
files: pytest lists all the tests of DIR first, and those that ran or were skipped must be as many, file by file, or the run is red.
"""
import argparse
import re
import subprocess
import sys
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

PYTEST = [sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider"]
KINDS = ("failed", "passed", "skipped", "xfailed", "xpassed", "errors")


def summary(text: str) -> Counter:
    """The numbers in the last line of a pytest -q run."""
    last = next((l for l in reversed(text.splitlines()) if re.search(r" in [\d.]+s\b", l)), "")
    return Counter({k + "s" if k == "error" else k: int(n) for n, k in re.findall(r"(\d+) (failed|passed|skipped|xfailed|xpassed|errors?)\b", last)})


def run(argv: list) -> tuple[int, str, float]:
    t0 = time.time()
    r = subprocess.run(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    return r.returncode, r.stdout, time.time() - t0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--jobs", type=int, default=3)
    ap.add_argument("dir", nargs="?", default="scripts/tests")
    a = ap.parse_args(argv)
    t0 = time.time()
    rc, text, _ = run(PYTEST + ["--collect-only", a.dir])
    listed = Counter(l.split("::", 1)[0] for l in text.splitlines() if re.match(r"\S+\.py::", l))
    if rc or not listed:
        print("%s\nthe tests could not be listed (rc %d)" % (text, rc))
        return 1
    none = sorted(str(p) for p in Path(a.dir).rglob("test_*.py") if str(p) not in {str(Path(f)) for f in listed})
    if none:   # pytest runs nothing of them, here or in one run for all
        print("no test listed in: %s" % " ".join(none), flush=True)
    bad = []

    def one(f: str) -> Counter:
        print("%-60s starts" % f, flush=True)   # a run that hangs names its file
        rc, text, secs = run(PYTEST + ["-rsfE", f])
        n = summary(text)
        ran = sum(n.values())
        short = "" if ran == listed[f] else ": %d tests ran or were skipped, the list has %d" % (ran, listed[f])
        if rc or short:
            bad.append((f, text, short or ": rc %d" % rc))
        print("%-60s %4d tests in %5.1f s%s" % (f, ran, secs, "  RED" if rc or short else ""), flush=True)
        for l in re.findall(r"^SKIPPED .*", text, re.M):
            print("  " + l, flush=True)
        return n
    with ThreadPoolExecutor(a.jobs) as pool:
        total = sum(pool.map(one, sorted(listed)), Counter())
    for f, text, why in sorted(bad):
        print("\n==== %s%s\n%s" % (f, why, text))
    for f, text, why in sorted(bad):
        print("RED %s%s" % (f, why))
        for l in re.findall(r"^(?:FAILED|ERROR) .*", text, re.M):   # which test, and the first line of why
            print("  " + l[:400])
    if bad and not total["failed"]:
        total["errors"] = max(total["errors"], len(bad))   # the summary line must not read like a green one
    print("%s in %.2fs" % (", ".join("%d %s" % (total[k], k) for k in KINDS if total[k]), time.time() - t0))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
