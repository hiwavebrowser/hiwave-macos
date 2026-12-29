"""Known-flake reruns: a cargo suite that fails only on tests from scripts/gate/known-flaky.txt reruns
each of them ONCE by exact name. All pass: the suite is green and a NOTE names the flake and its row.
Any fails again, or any failure is not on the list: RED, as before.

Every entry names a row (`^[A-Z][A-Z0-9.-]+$`, e.g. FLK-FST); an entry without one is refused, so a bare
test name cannot buy a rerun. Each recovery is appended to the gate store (flaky-recoveries.jsonl: batch,
test, row). A listed test recovered in RECUR_K of the last RECUR_N batches is RED ("flaky has become
failing: fix the row"), whatever its rerun says: a test that fails every time in the suite but passes
alone must not hide behind isolated reruns.

A recovered suite leaves <log>.flaky.json beside its log ({"recovered": [...]}) so the counts stage adds
the rerun passes to the FAILED line's passes (count_passed); the original log is kept as it was. The
sidecar is cleared before the suite runs, so a resumed run never counts an earlier attempt's recovery.

On develop's tip (tip.py; owner 2026-12-24) every failed test, listed or not, runs AGAIN_RUNS times more on the same tree, all failed
tests of the suite together and nothing else of it. Each passes every time: the suite is green, a `RERUN` line says so, and
each test gets a line in <store>/repair-list.jsonl (test, panic text, load, commit). Anything else stays RED. A failure that the
failed tests do not explain (no build, a crash, a program without its result, no test at all) is never rerun.
"""
from __future__ import annotations

import json
import re
import time
from pathlib import Path

import parse

LIST = Path(__file__).resolve().parent / "known-flaky.txt"
SUITE_FAILED = re.compile(r"^(?:test result: FAILED|error: (?:test failed|could not compile))", re.M)
ANY_RESULT = re.compile(r"^test result: (?:ok|FAILED)\. (\d+) passed;")
ROW = re.compile(r"^[A-Z][A-Z0-9.-]+$")
RECUR_K, RECUR_N = 3, 5
AGAIN_RUNS = 5       # on the tip: how often the failed tests run again
AGAIN_S = 600        # one of those runs; a test that hangs must not cost the suite's whole limit five times
AGAIN_MAX = 100      # more failed tests than this are not a few that a loaded machine cut off
AGAIN_ROW = 3        # needed in so many tip runs in a row: a person has to look
# cargo flags that take a value: the word after one is not a test-name filter
VALUE_FLAGS = {"-p", "--package", "--features", "-F", "--bin", "--test", "--example", "--bench", "-j", "--jobs", "--exclude",
               "--target", "--target-dir", "--profile", "--manifest-path", "--color", "--message-format"}


class FlakyListError(ValueError):
    pass


def load(path: Path = LIST) -> dict:
    """{test path: row} from the list (blank lines and # comments skipped). An entry without a row id is
    refused (FlakyListError), so the list cannot grow by a bare test name."""
    out = {}
    try:
        lines = Path(path).read_text().splitlines()
    except OSError:
        return out
    for i, line in enumerate(lines, 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        name, *rest = line.split()
        if len(rest) != 1 or not ROW.match(rest[0]):
            raise FlakyListError("%s:%d: `%s` needs exactly one row id (like FLK-FST) after the test" % (path, i, line))
        out[name] = rest[0]
    return out


def flags_only(args: str) -> str:
    """The cargo args before `--`, without positional test-name filters (r1's `computed_read_tests::r1_cases`)."""
    words, keep, take = args.split(" -- ")[0].split(), [], False
    for w in words:
        if take or w.startswith("-") or w == "test" or not keep:
            keep.append(w)
            take = w in VALUE_FLAGS
        else:
            take = False  # a positional filter: dropped
    return " ".join(w for w in keep if w != "--")


def _sidecar(ctx, name: str) -> Path | None:
    d = getattr(ctx, "dir", None)
    return Path(d) / "logs" / (name + ".flaky.json") if d is not None else None


def clear(ctx, name: str):
    """Before the suite runs: drop an earlier attempt's recovery record (a resumed run reuses its run dir)."""
    side = _sidecar(ctx, name)
    if side is not None:
        side.unlink(missing_ok=True)
        (side.parent / (name + ".again.json")).unlink(missing_ok=True)


def _recoveries_path(ctx) -> Path | None:
    store = getattr(ctx, "store", None)
    root = getattr(store, "root", None)
    return Path(root) / "flaky-recoveries.jsonl" if root is not None else None


def record_and_check(ctx, test: str, row: str) -> tuple[int, list]:
    """Append this batch's recovery of `test`; return (how many of the last RECUR_N batches recovered it, those batches)."""
    p = _recoveries_path(ctx)
    batch = getattr(getattr(ctx, "batch", None), "number", None)
    if p is None or batch is None:
        return 1, [batch]
    p.parent.mkdir(parents=True, exist_ok=True)
    with open(p, "a") as f:
        f.write(json.dumps({"batch": batch, "test": test, "row": row, "ts": time.strftime("%Y-%m-%dT%H:%M:%S")}) + "\n")
    seen = set()
    for line in p.read_text().splitlines():
        try:
            r = json.loads(line)
        except ValueError:
            continue
        if r.get("test") == test and isinstance(r.get("batch"), int) and batch - RECUR_N < r["batch"] <= batch:
            seen.add(r["batch"])
    return len(seen), sorted(seen)


def on_tip(ctx) -> bool:
    return any(getattr(m, "tip", False) for m in getattr(ctx.batch, "members", ()))


def panic_of(text: str, test: str) -> str:
    """What `test` said when it failed: its panic's place and first lines, on one line."""
    m = re.search(r"^---- %s stdout ----\n(.*?)(?=^---- \S+ stdout ----$|^failures:$|\Z)" % re.escape(test), text, re.M | re.S)
    lines = m.group(1).splitlines() if m else []
    at = next((i for i, l in enumerate(lines) if "panicked at" in l), None)
    if at is None:
        return "no panic text"
    said = [lines[at].split("panicked at ", 1)[1], *[l.strip() for l in lines[at + 1:at + 4] if l.strip() and not l.startswith("note: ")]]
    return " ".join(said)[:400]


def repair_list(ctx) -> Path:
    return Path(ctx.store.root) / "repair-list.jsonl"


def in_a_row(ctx, test: str) -> int:
    """In how many tip runs in a row, this one included, `test` passed only by rerun. A run without a rerun leaves a line too (`ran`)."""
    runs, with_it = [], set()
    for line in repair_list(ctx).read_text().splitlines():
        try:
            d = json.loads(line)
        except ValueError:
            continue
        if d["run"] not in runs:
            runs.append(d["run"])
        if d.get("test") == test:
            with_it.add(d["run"])
    n = 0
    for r in reversed(runs):
        if r not in with_it:
            break
        n += 1
    return n


def note_run(root: Path, number: int) -> None:
    """One line for a tip run that starts its suites, so that `in_a_row` knows the runs that needed no rerun."""
    with open(Path(root) / "repair-list.jsonl", "a") as f:
        f.write(json.dumps({"run": number, "ran": True}) + "\n")


def rerun_on_tip(ctx, name: str, args: str, load: str, timeout_s: int) -> bool:
    from smoke import failed_tests   # the reader of the pull requests' own check: [] unless the tests explain the whole failure
    text = ctx.logtext(name)
    tests = failed_tests(text, cargo=True)
    if not tests or len(tests) > AGAIN_MAX:
        ctx.note("%s: not run again: %s" % (name, "%d tests failed, more than %d" % (len(tests), AGAIN_MAX) if tests else
                                            "the failed tests do not explain the whole failure (no build, a crash, a program without its result)"))
        return False
    base, passes = flags_only(args), dict.fromkeys(tests, 0)
    base += "" if "--no-fail-fast" in base.split() else " --no-fail-fast"
    for i in range(1, AGAIN_RUNS + 1):
        log = "%s-again%d" % (name, i)
        rc = ctx.cargo(log, "%s -- --exact %s" % (base, " ".join(tests)), timeout_s=min(timeout_s, AGAIN_S))
        said = ctx.logtext(log)
        if rc and not failed_tests(said, cargo=True):   # a crash or no build: this run says nothing good about any of them
            continue
        for t in tests:
            passes[t] += parse.named_ok(said, t)
    (_sidecar(ctx, name).parent / (name + ".again.json")).write_text(json.dumps({"runs": AGAIN_RUNS, "passed": passes}) + "\n")
    left = {t: n for t, n in passes.items() if n < AGAIN_RUNS}
    if left:
        ctx.log("RED %s: run again by themselves %d times, still failing: %s" % (
            name, AGAIN_RUNS, ", ".join("%s (passed %d of %d)" % (t, n, AGAIN_RUNS) for t, n in left.items())))
        return False
    commit = next(m.head for m in ctx.batch.members if m.tip)
    with open(repair_list(ctx), "a") as f:
        for t in tests:
            f.write(json.dumps({"run": ctx.batch.number, "ts": time.strftime("%Y-%m-%dT%H:%M:%S"), "suite": name, "test": t, "panic": panic_of(text, t),
                                "load": load, "commit": commit, "again": "%d of %d passed" % (AGAIN_RUNS, AGAIN_RUNS)}) + "\n")
    ctx.log("RERUN %s: %d failed, then passed %d of %d runs by themselves (load %s): %s" % (name, len(tests), AGAIN_RUNS, AGAIN_RUNS, load, ", ".join(tests)))
    for t in tests:
        if (n := in_a_row(ctx, t)) >= AGAIN_ROW:
            ctx.log("NOTE-JUDGE %s: %s failed in the whole suite and passed by itself in %d tip runs in a row" % (name, t, n))
    _sidecar(ctx, name).write_text(json.dumps({"recovered": tests}) + "\n")
    return True


def rerun(ctx, name: str, args: str, known: dict | None = None, timeout_s: int = 1800, at_load: str = "not taken") -> bool:
    """After `ctx.cargo(name, args)` failed: rerun its failures once if every one is a known flake; on develop's tip rerun_on_tip."""
    if on_tip(ctx):
        clear(ctx, name)
        return rerun_on_tip(ctx, name, args, at_load, timeout_s)
    known = load() if known is None else known
    clear(ctx, name)
    failed = parse.failed_tests(ctx.logtext(name))
    if not failed:
        return False  # a build error or a crash: nothing to rerun
    if cut := parse.cut_short(ctx.logtext(name)):  # the listed failures are not all that is missing
        ctx.note("%s: %s" % (name, "; ".join(cut)))
        return False
    unknown = [t for t in failed if t not in known]
    if unknown:
        ctx.note("%s: failures not on the known-flaky list: %s" % (name, unknown[:10]))
        return False
    base = flags_only(args)
    for i, t in enumerate(failed):
        log = "%s-rerun%d" % (name, i)
        rc = ctx.cargo(log, "%s -- --exact %s" % (base, t), timeout_s=timeout_s)
        if rc or not parse.named_ok(ctx.logtext(log), t):
            ctx.log("RED %s: known flake %s (%s) failed again on its one rerun" % (name, t, known[t]))
            return False
        n, batches = record_and_check(ctx, t, known[t])
        if n >= RECUR_K:
            ctx.log("RED %s: known flake %s (%s) needed its rerun in %d of the last %d batches %s: flaky has become failing, fix the row"
                    % (name, t, known[t], n, RECUR_N, batches))
            return False
        ctx.log("NOTE %s: known flake %s (%s) failed once and passed on its one rerun (%d of the last %d batches)"
                % (name, t, known[t], n, RECUR_N))
    _sidecar(ctx, name).write_text(json.dumps({"recovered": failed}) + "\n")
    return True


def suite_failed(ctx, name: str) -> bool:
    """The suite's log ends in a failure its reruns did not clear: its passes are no count to hold to a floor."""
    side = _sidecar(ctx, name)
    return not (side is not None and side.exists()) and bool(SUITE_FAILED.search(ctx.logtext(name)))


def count_passed(ctx, name: str) -> int:
    """`test result: ok.` passes, or for a suite recovered by rerun: every result line's passes + the reruns."""
    text = ctx.logtext(name)
    side = _sidecar(ctx, name)
    if side is None or not side.exists():
        return parse.passed(text)
    recovered = json.loads(side.read_text()).get("recovered", [])
    return sum(int(m.group(1)) for m in map(ANY_RESULT.match, text.splitlines()) if m) + len(recovered)
