"""Known-flake reruns: a cargo suite that fails only on tests from scripts/gate/known-flaky.txt reruns
each of them ONCE by exact name. All pass: the suite is green and a NOTE names the flake and its row.
Any fails again, or any failure is not on the list: RED, as before.

A recovered suite leaves <log>.flaky.json beside its log ({"recovered": [...]}) so the counts stage adds
the rerun passes to the FAILED line's passes (count_passed); the original log is kept as it was.
"""
from __future__ import annotations

import json
import re
from pathlib import Path

import parse

LIST = Path(__file__).resolve().parent / "known-flaky.txt"
ANY_RESULT = re.compile(r"^test result: (?:ok|FAILED)\. (\d+) passed;")


def load(path: Path = LIST) -> dict:
    """{test path: row} from the list (blank lines and # comments skipped)."""
    out = {}
    try:
        lines = Path(path).read_text().splitlines()
    except OSError:
        return out
    for line in lines:
        line = line.strip()
        if line and not line.startswith("#"):
            name, *row = line.split()
            out[name] = row[0] if row else "?"
    return out


def rerun(ctx, name: str, args: str, known: dict | None = None, timeout_s: int = 1800) -> bool:
    """After `ctx.cargo(name, args)` failed: rerun its failures once if every one is a known flake.
    `args` is the suite's cargo args; a `--` and filters in it are replaced by `-- --exact <test>`."""
    known = load() if known is None else known
    failed = parse.failed_tests(ctx.logtext(name))
    if not failed:
        return False  # a build error or a crash: nothing to rerun
    unknown = [t for t in failed if t not in known]
    if unknown:
        ctx.note("%s: failures not on the known-flaky list: %s" % (name, unknown[:10]))
        return False
    base = args.split(" -- ")[0]
    base = " ".join(w for w in base.split() if w != "--")
    for i, t in enumerate(failed):
        log = "%s-rerun%d" % (name, i)
        rc = ctx.cargo(log, "%s -- --exact %s" % (base, t), timeout_s=timeout_s)
        if rc or not parse.named_ok(ctx.logtext(log), t):
            ctx.log("RED %s: known flake %s (%s) failed again on its one rerun" % (name, t, known[t]))
            return False
        ctx.log("NOTE %s: known flake %s (%s) failed once and passed on its one rerun" % (name, t, known[t]))
    (Path(ctx.dir) / "logs" / (name + ".flaky.json")).write_text(json.dumps({"recovered": failed}) + "\n")
    return True


def count_passed(ctx, name: str) -> int:
    """`test result: ok.` passes, or for a suite recovered by rerun: every result line's passes + the reruns."""
    text = ctx.logtext(name)
    d = getattr(ctx, "dir", None)
    side = Path(d) / "logs" / (name + ".flaky.json") if d is not None else None
    if side is None or not side.exists():
        return parse.passed(text)
    recovered = json.loads(side.read_text()).get("recovered", [])
    return sum(int(m.group(1)) for m in map(ANY_RESULT.match, text.splitlines()) if m) + len(recovered)
