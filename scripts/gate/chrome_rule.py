#!/usr/bin/env python3
"""No job starts the Chrome binary itself without the two switches that keep it off the macOS keychain (scripts/chrome.sh).

  chrome_rule.py JOB.cmd   exit 3 and say why when the job, or a script it uses, does (lane_job.sh and aftermath_runner.sh
                           ask before they run one)
  chrome_rule.py queue     set such a job of the serial queue aside as <job>.cmd.held, and say so in done/<job>.log
                           (smoke_poll.py asks at every poll: earlier, and also while the serial runner is one from before this check)

A script that starts the binary itself with both switches is only named (a NOTE in the job's log): it should use chrome.sh too.
Asking the binary for its --version is fine.

It reads the job's text, the .py, .mjs, .js and .sh files the text names after the job's own variables are filled in, and what
those import from their own folder or one folder below it. A file inside a checkout is left out: scripts/tests/test_chrome_rule.py
reads all of those. When the check itself fails, the job runs.
"""
from __future__ import annotations

import os
import re
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import cleanup  # noqa: E402

SWITCHES = ("--use-mock-keychain", "--password-store=basic")
CHROME = re.compile(r"Google Chrome|chrome-headless-shell|chromium|\bchrome\b|CHROME", re.I)
# What a direct launch passes: as an argument in quotes, or on a shell line after a program held in a variable; not in a sentence.
OWN = re.compile(r"(?:[\"'`]|\$\{?\w+\}?\"?\s(?:.*\s)?)--(?:headless(?!=manual)|user-data-dir|dump-dom|remote-debugging-(?:port|pipe))\b")
ALL_OFF = re.compile(r"ignoreDefaultArgs\s*:\s*true")
HELPED = re.compile(r"chrome\.sh\b|gate-state/bin/chrome\b|\.launch(?:PersistentContext|Server)?\(")   # chrome.sh, or Playwright
BINARY = re.compile(r"^\s*(?:export\s+)?(\w+)=.*(?:Google Chrome for Testing|MacOS/Google Chrome|chrome-headless-shell)[\"']?\s*$", re.M)
IMPORT = re.compile(r"^\s*(?:from\s+([\w.]+)\s+import|import\s+([\w., ]+))|(?:from|import)\s*\(?\s*[\"'](\.[^\"']+)[\"']", re.M)
MOST_FILES = 200
MOST_LINE = 4000   # a longer line is data or a bundle, and the patterns take the square of its length
# A command that only looks for a Chrome or for its switches: this command is cut out of the line, the rest of it still counts.
LOOKS = re.compile(r"(?:^|(?<=[;&|(]))\s*(?:(?:if|while|until|then|do|else|!)\s+)*(?:pgrep|pkill|grep|egrep|ps|assert)\s[^;&|)]*")
SCRIPT = re.compile(r"/[^\s\"'`;|&()<>$*]+\.(?:py|mjs|js|sh)\b")


def fault(text: str) -> tuple[str, list[str]] | None:
    """The line that starts Chrome itself and the switches the file lacks, or None."""
    code = "\n".join(l for l in text.split("\n") if len(l) <= MOST_LINE and not l.lstrip().startswith(("#", "//")))
    if not CHROME.search(code):
        return None
    lacks = [s for s in SWITCHES if s not in code]
    called = "|".join(sorted(set(BINARY.findall(code))))
    direct = re.compile(r"(?:^|[;&|(!]|\b(?:then|do|else|exec|nohup|time)\s|\btimeout\s+(?:-\S+\s+)*\S+\s)\s*\"?\$\{?(?:%s)\}?\"?(?=\s|$)(?!\s+--version)" % called) if called else None
    helped = HELPED.search(code)
    for line in code.split("\n"):
        if ALL_OFF.search(line) or (direct and direct.search(line)) or (not helped and OWN.search(LOOKS.sub("", line))):
            return line.strip()[:160], lacks
    return None


def in_checkout(p: Path) -> bool:
    return any((d / ".git").exists() for d in p.parents)


def imported(p: Path, text: str) -> list[Path]:
    """What a script loads from its own folder, or one folder below it (sys.path.insert(0, HERE / "real_window"))."""
    out = []
    for frm, imp, rel in IMPORT.findall(text):
        if rel:
            out.append(p.parent / rel)
        for name in [frm] if frm else [n.split()[0] for n in imp.split(",") if n.strip()]:
            out += [p.parent / (name.replace(".", "/") + ".py"), *p.parent.glob("*/%s.py" % name)]
    return out


def used(job: Path) -> list[tuple[Path, str]]:
    """The job and the scripts it uses, with their texts."""
    text = job.read_text(errors="replace")
    out, seen = [(job, text)], set()
    todo = [Path(s) for s in sorted(set(SCRIPT.findall(cleanup.expand(text, job.name.split(".cmd")[0]))), reverse=True)]
    while todo and len(out) < MOST_FILES:
        p = Path(os.path.normpath(todo.pop()))
        if p in seen:
            continue
        seen.add(p)
        if p.is_file() and p.stat().st_size < 2_000_000 and not in_checkout(p):
            t = p.read_text(errors="replace")
            out.append((p, t))
            todo += imported(p, t)
    return out


def refused(job: Path) -> str | None:
    """Why this job must not run, or None."""
    for p, t in used(job):
        if (f := fault(t)) and f[1]:
            return ("%s starts Chrome itself without %s: use scripts/chrome.sh (macOS asks the owner for the keychain otherwise). "
                    "The line: %s" % (p.name, " and ".join(f[1]), f[0]))
    return None


def notes(job: Path) -> list[str]:
    """The scripts that start Chrome themselves with both switches."""
    return ["NOTE: %s starts Chrome itself; it has both switches, but should use scripts/chrome.sh. The line: %s" % (p.name, f[0])
            for p, t in used(job) if (f := fault(t)) and not f[1]]


def look(queue: Path | None = None) -> list[str]:
    """Set the refused jobs of the serial queue aside; their names."""
    q, out = queue or cleanup.queue(), []
    for job in sorted(q.glob("*.cmd")):
        try:
            why = refused(job)
            if not why or (q / "yield").exists() and (q / "yield").read_text().split()[:1] == [job.stem]:
                continue
            if job.stem == running(q):   # it runs already
                continue
            with (q / "done" / (job.stem + ".log")).open("a") as f:
                f.write("[%s] HELD, not run: %s\n" % (time.strftime("%F %T"), why))
            job.rename(job.with_name(job.name + ".held"))
            out.append(job.stem)
        except OSError:   # it started or left meanwhile
            continue
    return out


def running(q: Path) -> str:
    """The job the serial runner is on: the last one it started, or the routine job that resumed after others ran in its pause."""
    try:
        with (q / "runner.log").open("rb") as f:
            f.seek(max(0, f.seek(0, 2) - 20000))
            said = re.findall(r"^\[[^]]*\] (?:(run|done) (\S+)|routine (\S+) (resumes)|runner st\w+)", f.read().decode(errors="replace"), re.M)
    except OSError:
        return ""
    did, name, routine, _ = said[-1] if said else ("", "", "", "")
    return routine or (name if did == "run" else "")


def main(argv: list[str]) -> int:
    if argv == ["queue"]:
        for name in look():
            print("held %s: it starts Chrome without the keychain switches" % name)
        return 0
    if len(argv) != 1:
        print(__doc__)
        return 2
    if why := refused(Path(argv[0])):
        print("REFUSED, not run: " + why)
        return 3
    for n in notes(Path(argv[0])):
        print(n)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
