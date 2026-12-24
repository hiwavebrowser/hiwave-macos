#!/usr/bin/env python3
"""Which test programs in a `cargo test` log ended before their result.

Cargo goes by a test program's exit code alone. A test, or a thread it started, that calls `std::process::exit(0)` ends the
program in the middle of its suite and cargo reports success with the rest of the tests missing. libtest says `running N
tests` first and `test result: ... passed; ... failed; ... ignored` last: a program that said the first without a last
line that adds up to N did not run its suite. A program with a main of its own (`harness = false`) says neither, and only
its exit code speaks for it.

Used by scripts/gate/runner.py and smoke.py, by scripts/ci/remote_suites.py, and as a command by parity.yml:
  python3 scripts/ci/test_programs.py <log>     prints what is wrong; exit code 1 if anything is, 2 if there is no log"""
import re
import sys

COLOUR = re.compile(r"\x1b\[[0-9;]*m")
PROGRAM = re.compile(r"(?m)^ +(?:Running (?:unittests )?(\S+)(?: \(.*\))?|(Doc-tests \S+))[ \r]*$")
STARTED = re.compile(r"(?m)^running (\d+) tests?\r?$")
RESULT = re.compile(r"(?m)^test result: \w+\. (\d+) passed; (\d+) failed(?:; (\d+) ignored)?(?:; (\d+) measured)?")


def cut_short(text):
    """["<program>: ..."] for each program of the log that has no result line for the tests it started. A test may run
    its own program again, and that child's lines are in the log too: the first `running` is the program's own, and a
    result for another number of tests is not its result."""
    parts, out = PROGRAM.split(COLOUR.sub("", text)), []
    blocks = [("the test program", parts[0])] + [(a or b, body) for a, b, body in zip(parts[1::3], parts[2::3], parts[3::3])]
    for name, body in blocks:
        started = STARTED.search(body)
        if not started:
            continue
        results = [sum(int(n or 0) for n in m) for m in RESULT.findall(body, started.end())]
        if int(started[1]) not in results:
            out.append("%s started %s tests and ended without their result" % (name, started[1]))
    return out


if __name__ == "__main__":
    try:
        with open(sys.argv[1], errors="replace") as f:
            faults = cut_short(f.read())
    except (IndexError, OSError) as e:
        print("no log to read: %s" % e)
        sys.exit(2)
    print("; ".join(faults), end="\n" if faults else "")
    sys.exit(bool(faults))
