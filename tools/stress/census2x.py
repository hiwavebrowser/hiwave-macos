"""census2x.py: run.py's Census2x suite (docs/design/CENSUS2X_BENCH.md).

The pages are generated, not pinned: tests/stress/census2x/generate.js writes them (node) under
$STRESS_SUITES/census2x/<page-set sha 16>/, and the page-set sha stands in for a suite pin. The pages
time themselves (bench.js) and send each run's record to run.py's loopback server as a progress
event ("c2x-run"). This module turns those records into the result's flat `summary` block and its
`census2x` detail.

The summary's keys are a contract (the Aftermath c2x job reads them); add keys, never rename:
  score        100 x geomean over the 2x pages of (Chrome warm ms / this engine's warm ms); higher is
               better. Pages broken in either browser are left out (and listed in `broken`). None on a
               chrome run or without --chrome-ref.
  score_void   why the score is None although a Chrome reference was given (CLOCK SUSPECT pages), or None
  clock_suspect  True when any page's clock check failed (its timed spans disagree with this server's
               wall clock by more than 5% or 2 ms): the run's times are not wall time
  score_basis  where the Chrome times came from, or None
  totals       {page: warm ms | None}: the median of iterations 2..N (the first alone with one), None
               when the page broke
  cold         {page: ms | None}: the first iteration
  status       {page: "ok" | "BREAK" | "ERROR" | "SKIP" | "HANG" | "CRASH" | "CLOCK SUSPECT"}
  broken       sorted names of the pages whose status is not "ok"
  flags        {page: [...]}: NOISY, OVER BUDGET ..., SUPERLINEAR ...; information, not breaks
  engine, label, build, page_set, mode, machine, started
"""
import json
import math
import os
import pathlib
import shutil
import statistics
import subprocess
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
PAGES_SRC = HERE.parent.parent / "tests" / "stress" / "census2x"
ITERATIONS = {"quick": 3, "full": 10, "counters": 1}
STATUSES = ("ok", "BREAK", "ERROR", "SKIP", "HANG", "CRASH", "CLOCK SUSPECT", "NOT RUN")
NOISY_SPREAD = 0.10        # warm spread (max - min) / median above this: NOISY
SUPERLINEAR = 2.2          # 2x warm / 1x warm above this: SUPERLINEAR
# The clock check, per timed span: the page's own duration (performance.now()) against this
# server's wall-clock gap between the posts the page makes right before the span starts and right
# after it ends (bench.js edge()). A span off by more than 5% or 2 ms, whichever is larger, is CLOCK
# SUSPECT, and a run with one has no score.
CLOCK_TOLERANCE = 0.05
CLOCK_FLOOR_MS = 2.0


def node_binary():
    node = shutil.which("node") or ("/opt/homebrew/bin/node" if os.path.exists("/opt/homebrew/bin/node") else None)
    if not node:
        raise SystemExit("census2x: node is needed to generate the pages (tests/stress/census2x/generate.js)")
    return node


def generate(out, targets=None):
    """Write the page set to `out`; returns its manifest."""
    argv = [node_binary(), str(PAGES_SRC / "generate.js"), "--out", str(out)]
    if targets:
        argv += ["--targets", str(targets)]
    r = subprocess.run(argv, capture_output=True, text=True, timeout=300)
    if r.returncode != 0:
        raise SystemExit("census2x: generate.js failed (%d): %s" % (r.returncode, (r.stderr or r.stdout)[-600:]))
    return json.loads((pathlib.Path(out) / "manifest.json").read_text())


def pages_root(suites_dir):
    """The generated page set for this checkout's generator, made once per page-set sha:
    (root, pin) where pin is what run.py records as the suite's version and sha."""
    base = pathlib.Path(suites_dir) / "census2x"
    base.mkdir(parents=True, exist_ok=True)
    tmp = pathlib.Path(tempfile.mkdtemp(prefix=".gen-", dir=str(base)))
    try:
        manifest = generate(tmp)
        root = base / manifest["page_set"][:16]
        if not (root / "manifest.json").is_file():
            try:
                tmp.rename(root)
                tmp = None
            except OSError:
                pass  # another run made it first
        have = json.loads((root / "manifest.json").read_text())
        if have["page_set"] != manifest["page_set"]:
            raise SystemExit("census2x: %s holds page set %s, not %s; remove it"
                             % (root, have["page_set"][:16], manifest["page_set"][:16]))
    finally:
        if tmp is not None:
            shutil.rmtree(tmp, ignore_errors=True)
    return root, {"version": "census2x generated (targets seed %s)" % manifest["seed"], "sha": manifest["page_set"],
                  "manifest": manifest}


def plan(manifest, mode, only=None):
    """(files, iterations) for a mode. quick: the quick scales (1x, 2x); full: every scale;
    counters: 1x, one iteration. `only`: page names (svg-inline) or file stems (svg-inline-load-2x)."""
    scales = manifest["quick_scales"] if mode in ("quick", "counters") else manifest["scales"]
    if mode == "counters":
        scales = [1]
    files = []
    for p in manifest["pages"]:
        if p["scale"] not in scales:
            continue
        stem = p["file"][:-len(".html")]
        if only and p["page"] not in only and stem not in only:
            continue
        files.append(stem)
    return files, ITERATIONS[mode]


# HiWave allows a page 500 script-initiated requests in its lifetime (rustkit-net FetchLimits
# max_total_requests), and frames share their page's. A run posts about 110 times (the clock check's
# calibration and edges around every timed span, the record), so one engine launch takes at most
# RUNS_PER_LAUNCH runs: a page file's iterations, split when there are more. Launch-first runs are
# marked, and warm times leave them out.
RUNS_PER_LAUNCH = 3
MAX_LOST_LAUNCHES = 24  # launches lost to a HANG or CRASH before the run gives up
LOST_PER_FILE = 2       # launches one page file may lose before its other runs are left out (NOT RUN)


class Launches:
    """The engine launches of one census2x run, in order: each opens the runner (index.html) on a
    range of runs [a, b) within one page file, or (counter pass) one page top-level. after() is told
    how each ended and queues what comes next: the rest of a range after a HANG or CRASH, and for a
    script-mode page whose first iteration broke, retries at half the size, one launch each."""

    def __init__(self, files, iterations, mode):
        self.files, self.iterations, self.mode = files, iterations, mode
        self.queue = []
        per = 1 if mode == "counters" else RUNS_PER_LAUNCH
        for i in range(len(files)):
            first = i * iterations
            for a in range(first, first + iterations, per):
                self.queue.append({"a": a, "b": min(a + per, first + iterations)})
        self.current = self.queue.pop(0)
        self.launches, self.lost_launches, self.lost, self.first_in_launch = 0, 0, {}, {self.current["a"]}
        self.lost_by_file, self.abandoned = {}, {}
        self.complete = False
        self.retry_seq = {}

    def path(self):
        c = self.current
        if "retry_of" in c:
            stem = self.files[c["retry_of"] // self.iterations]
            return "/index.html?plan=%s&it=1&from=0&to=1&run=%d&n=%d&retry_of=%d" % (stem, c["run"], c["n"], c["retry_of"])
        if self.mode == "counters":
            return "/%s.html?run=%d&it=0&solo=1" % (self.files[c["a"] // self.iterations], c["a"])
        return "/index.html?plan=%s&it=%d&from=%d&to=%d" % (",".join(self.files), self.iterations, c["a"], c["b"])

    def runs_of_current(self):
        c = self.current
        return [c["run"]] if "retry_of" in c else list(range(c["a"], c["b"]))

    def after(self, status, progress):
        """The launch ended with run.py's `status` ("ok": the runner's result arrived; "hung"; "exited").
        True: start the next launch (self.current is it). False: the run is over (self.complete
        when every launch ran)."""
        runs = runs_from_progress(progress)
        mine = self.runs_of_current()
        if status in ("hung", "exited"):
            done = [r for r in mine if r in runs and runs[r]["record"] is not None]
            stuck = next((r for r in mine if r not in done), None)
            if stuck is not None:
                kind = "HANG" if status == "hung" else "CRASH"
                phase = stopped_in(runs[stuck]["events"]) if stuck in runs else None
                self.lost[stuck] = {
                    "kind": kind, "phase": phase, "launch": self.launches,
                    "detail": ("%s in %s (the last post)" % (kind, phase)) if phase else
                              ("%s before the page's first post (while it loaded, or the frame never started it)" % kind)}
                self.lost_launches += 1
                if "retry_of" not in self.current and stuck + 1 < self.current["b"]:
                    self.queue.insert(0, {"a": stuck + 1, "b": self.current["b"]})
                f = self.file_of(self.current)
                self.lost_by_file[f] = self.lost_by_file.get(f, 0) + 1
                if self.lost_by_file[f] >= LOST_PER_FILE:
                    # One page that keeps hanging must not cost the others their runs.
                    left = [q for q in self.queue if self.file_of(q) == f]
                    self.queue = [q for q in self.queue if self.file_of(q) != f]
                    self.abandoned[self.files[f]] = "%d launches lost; %d launch(es) left out" % (self.lost_by_file[f], len(left))
        self.queue_retry(runs)
        self.launches += 1
        if not self.queue:
            self.complete = True
            return False
        if self.lost_launches >= MAX_LOST_LAUNCHES:
            return False
        self.current = self.queue.pop(0)
        if "a" in self.current:
            self.first_in_launch.add(self.current["a"])
        return True

    def file_of(self, c):
        return (c["retry_of"] if "retry_of" in c else c["a"]) // self.iterations

    def queue_retry(self, runs):
        """A script-mode page whose first iteration did not pass: run it again at half the size (the
        size it broke at, halved) until one passes or the size reaches 1."""
        if self.mode == "counters":
            return
        c = self.current
        if "retry_of" in c:
            rec = runs.get(c["run"], {}).get("record")
            if rec is not None and rec.get("status") != "ok" and c["n"] > 1:
                self.queue.insert(0, self.retry(c["retry_of"], c["n"] // 2))
            return
        first = (c["a"] // self.iterations) * self.iterations
        if not (c["a"] <= first < c["b"]) or "-script-" not in self.files[first // self.iterations]:
            return
        rec = runs.get(first, {}).get("record")
        if rec is not None and rec.get("status") != "ok" and (rec.get("n") or 0) > 1:
            self.queue.insert(0, self.retry(first, rec["n"] // 2))

    def retry(self, of, n):
        seq = self.retry_seq[of] = self.retry_seq.get(of, 0) + 1
        return {"retry_of": of, "n": n, "run": 100000 + of * 100 + seq}


# ── turning the pages' posts into runs ─────────────────────────────────────

def runs_from_progress(progress):
    """{run: {"record": rec | None, "events": [...]}} from the page's progress posts."""
    runs = {}
    for ev in progress:
        if not isinstance(ev, dict) or not str(ev.get("event", "")).startswith("c2x-"):
            continue
        r = ev.get("run")
        if not isinstance(r, int):
            continue
        slot = runs.setdefault(r, {"record": None, "events": []})
        slot["events"].append(ev)
        if ev["event"] == "c2x-run" and isinstance(ev.get("record"), dict):
            slot["record"] = ev["record"]
    return runs


def clock_check(events):
    """Every timed span's clock check from a run's posts: {"spans": n, "suspect": [...], "worst": {...}}.
    Right before and right after each span the page times an empty span between two posts
    ("cal.<span>", "cal2.<span>"; one pair for all ten scroll steps): its server gap less its page
    time is what a pair of posts costs at that moment (it grows with the document, which the span may
    change). Per phase (scroll steps summed), the server's gap less those costs gives the range of
    wall time the phase can have taken; the page's ms is checked against it. Entry: span, the page's ms, the server's wall ms,
    their difference, the cost taken off."""
    # A post can arrive twice: the page's POST reached the server but the page saw it fail, and the
    # GET fallback sent it again (same copy and seq). A span starts after its start post returned, so
    # a start keeps its last copy; it ended before its end post went, so an end keeps its first. A
    # second document under the same run number (another copy id; a page without one repeating a
    # span) means the page was loaded again: only the last document's posts count, as its record is
    # the run's.
    edges = [e for e in events if e.get("event") == "c2x-edge" and isinstance(e.get("t_ms"), (int, float))]
    copies = []
    for e in edges:
        if e.get("copy") is not None and e["copy"] not in copies:
            copies.append(e["copy"])
    repeated, fallbacks = [], []
    if len(copies) > 1:
        repeated = ["%d earlier document(s)" % (len(copies) - 1)]
        edges = [e for e in edges if e.get("copy") == copies[-1]]
    by_seq, kept = {}, []
    for e in edges:
        if e.get("fallback") is not None:
            fallbacks.append("%s:%s %s" % (e.get("span"), e.get("edge"), e.get("fallback")))
        if isinstance(e.get("seq"), int) and e["seq"] in by_seq:
            if e.get("edge") == "start":
                kept[by_seq[e["seq"]]] = e
            continue
        if isinstance(e.get("seq"), int):
            by_seq[e["seq"]] = len(kept)
        kept.append(e)
    seen, last = set(), []
    for e in reversed(kept):
        key = (e.get("span"), e.get("edge"))
        if key in seen:
            repeated.append("%s:%s" % key)
            continue
        seen.add(key)
        last.append(e)
    kept = list(reversed(last))
    starts, spans = {}, []
    for e in kept:
        if e.get("edge") == "start":
            starts[e.get("span")] = e["t_ms"]
        elif e.get("edge") == "end" and e.get("span") in starts and isinstance(e.get("ms"), (int, float)):
            spans.append((str(e["span"]), e["ms"], e["t_ms"] - starts.pop(e["span"]), e.get("dms")))
    before = {label[4:]: gap - ms for label, ms, gap, _ in spans if label.startswith("cal.")}
    after = {label[5:]: gap - ms for label, ms, gap, _ in spans if label.startswith("cal2.")}
    every = list(before.values()) + list(after.values())
    fallback = median(every) if every else 0.0
    # One check per phase, as the page reports phases: the ten scroll steps are summed (the phase's ms
    # is their sum), each step's posts costed alike.
    phases, order = {}, []
    for label, ms, gap, dms in spans:
        if label.startswith("cal.") or label.startswith("cal2."):
            continue
        phase = label.split(".")[0]
        if phase not in phases:
            phases[phase] = {"ms": 0.0, "dms": 0, "lo": 0.0, "hi": 0.0, "cost_lo": 0.0, "cost_hi": 0.0}
            order.append(phase)
        p = phases[phase]
        # What the span's own two posts cost lies between the cost measured right before it (the start
        # post's document) and right after it (the end post's): the server allows the page any time in
        # that range, and the check is how far outside it the page's time falls. One calibration
        # caught by a pause widens the range for that phase only; a clock running fast or slow by more
        # than the tolerance falls outside it either way. A scroll step has its own calibration before
        # it (inside its frame callback); the one after the last step stands for every step's after.
        known = [x for x in (before.get(label, before.get(phase)), after.get(label, after.get(phase)))
                 if x is not None] or [fallback]
        p["ms"] += ms
        p["lo"] += gap - max(known)
        p["hi"] += gap - min(known)
        p["cost_lo"] += min(known)
        p["cost_hi"] += max(known)
        p["dms"] = None if dms is None or p["dms"] is None else p["dms"] + dms
    checked, suspect, worst = 0, [], None
    for phase in order:
        p = phases[phase]
        wall_lo, wall_hi = p["lo"], p["hi"]
        mid = (wall_hi + wall_lo) / 2.0
        diff = p["ms"] - wall_hi if p["ms"] > wall_hi else p["ms"] - wall_lo if p["ms"] < wall_lo else 0.0
        entry = {"span": phase, "page_ms": round(p["ms"], 3), "harness_ms": round(mid, 3),
                 "harness_range_ms": [round(wall_lo, 3), round(wall_hi, 3)], "diff_ms": round(diff, 3),
                 "post_cost_ms": [round(p["cost_lo"], 3), round(p["cost_hi"], 3)], "date_ms": p["dms"]}
        checked += 1
        if worst is None or abs(diff) > abs(worst["diff_ms"]):
            worst = entry
        if abs(diff) > max(CLOCK_TOLERANCE * max(mid, 0.0), CLOCK_FLOOR_MS):
            suspect.append(entry)
    return {"spans": checked, "suspect": suspect, "worst": worst, "repeated_posts": repeated[:12],
            "fallbacks": fallbacks[:12]}


def stopped_in(events):
    """The phase a run was in when it stopped posting: the span of its last post (clock-check
    calibration and scroll steps named by their phase), "(checks)" when that span had ended."""
    last = None
    for e in events:
        if e.get("event") == "c2x-edge":
            last = e
    if last is None:
        return None
    span = str(last.get("span", ""))
    if span.startswith("cal2."):
        return span[5:].split(".")[0] + " (after it ended)"
    if span.startswith("cal."):
        return span[4:].split(".")[0] + " (before it started)"
    phase = span.split(".")[0]
    return phase if last.get("edge") == "start" else phase + " (checks after it)"


def median(xs):
    return statistics.median(xs) if xs else None


def page_runs(files, iterations, runs, lost, first_in_launch=()):
    """Per page file: its iterations' records in order, the lost runs (hang/crash) marked."""
    out = {}
    for i, stem in enumerate(files):
        its = []
        for k in range(iterations):
            run = i * iterations + k
            slot = runs.get(run)
            rec = slot["record"] if slot else None
            if rec is None and run in lost:
                rec = {"status": lost[run]["kind"], "total_ms": None, "phases": [],
                       "breaks": [{"kind": lost[run]["kind"], "phase": lost[run].get("phase"),
                                   "detail": lost[run].get("detail", "")}], "flags": []}
            if rec is not None:
                clock = clock_check(slot["events"]) if slot else {"spans": 0, "suspect": [], "worst": None}
                rec = dict(rec, run=run, clock=clock, launch_first=run in first_in_launch)
            its.append(rec)
        retries = sorted((r for r, s in runs.items() if s["record"] and s["record"].get("retry_of") is not None
                          and i * iterations <= s["record"]["retry_of"] < (i + 1) * iterations),
                         key=lambda r: r)
        out[stem] = {"iterations": its, "retries": [dict(runs[r]["record"], run=r) for r in retries]}
    return out


def phase_medians(records):
    by = {}
    for rec in records:
        for p in rec.get("phases") or []:
            if isinstance(p.get("ms"), (int, float)):
                by.setdefault(p["name"], []).append(p["ms"])
    return {k: round(median(v), 3) for k, v in by.items()}


def summarise_page(entry):
    its = entry["iterations"]
    done = [r for r in its if r is not None]
    status = "ok"
    first_break = None
    for r in its:
        if r is None:
            # A run with no record and no loss recorded never started: its launch was left out (a page
            # file that lost LOST_PER_FILE launches, or the run gave up).
            status, first_break = "NOT RUN", {"kind": "NOT RUN", "phase": None, "detail": "no record (not run)"}
            break
        if r.get("status") != "ok":
            status = r.get("status") if r.get("status") in STATUSES else "ERROR"
            first_break = (r.get("breaks") or [{"kind": status}])[0]
            break
        if r["clock"]["suspect"]:
            status = "CLOCK SUSPECT"
            w = r["clock"]["suspect"][0]
            first_break = {"kind": status, "phase": w["span"].split(".")[0],
                           "detail": "%s: page clock %s ms, harness %s ms (%d span(s) off)"
                                     % (w["span"], w["page_ms"], w["harness_ms"], len(r["clock"]["suspect"]))}
            break
    ok = [r for r in done if r.get("status") == "ok" and isinstance(r.get("total_ms"), (int, float))]
    totals = [r["total_ms"] for r in ok]
    # A run whose page loaded twice (repeated posts: Chrome reloads the first frame document of a new
    # profile now and then, and the two copies overlap) keeps no cold time.
    reloaded = [r for r in done if (r.get("clock") or {}).get("repeated_posts")]
    cold = totals[0] if its and its[0] is not None and its[0].get("status") == "ok" and its[0] not in reloaded else None
    # Warm: iterations 2..N, less any that opened an engine launch (a fresh process is cold again).
    warm_list = [r["total_ms"] for r in ok[1:] if not r.get("launch_first") and r not in reloaded] \
        or [r["total_ms"] for r in ok[1:] if r not in reloaded] or totals
    warm = median(warm_list) if status == "ok" else None
    flags = []
    for r in done:
        for f in r.get("flags") or []:
            name = f.split(":")[0]
            if name not in flags:
                flags.append(name)
    if reloaded:
        flags.append("RELOADED (%d run(s) loaded twice; no cold or warm time from them)" % len(reloaded))
    if status == "ok" and len(warm_list) >= 2 and warm:
        spread = (max(warm_list) - min(warm_list)) / warm
        if spread > NOISY_SPREAD:
            flags.append("NOISY")
    passed = [r for r in entry["retries"] if r.get("status") == "ok"]
    failed = [r for r in entry["retries"] if r.get("status") != "ok"]
    return {
        "status": status, "warm_ms": round(warm, 3) if warm is not None else None,
        "cold_ms": round(cold, 3) if cold is not None else None,
        "iterations_ms": [r["total_ms"] if r else None for r in its],
        "phases_ms": phase_medians([r for r in done[1:] or done if r.get("status") == "ok"]),
        "break": first_break, "flags": flags,
        "counters": next((r.get("counters") for r in done if r.get("counters")), None),
        "missing": sorted({m for r in done for m in (r.get("missing") or [])}),
        "pending": next((r.get("pending") for r in done if r.get("pending")), []),
        "n": next((r.get("n") for r in done if r.get("n")), None),
        "last_passed_n": max((r["n"] for r in passed), default=None),
        "first_broke_n": min((r["n"] for r in failed), default=None) if entry["retries"] else None,
        "retries": [{"run": r["run"], "n": r.get("n"), "status": r.get("status"), "total_ms": r.get("total_ms")}
                    for r in entry["retries"]],
        "timer_us": next((r.get("timer_us") for r in done if r.get("timer_us") is not None), None),
        # The clock check per iteration: the page's clock and this server's over the same span.
        "clock": [r.get("clock") for r in done],
    }


def superlinear(pages):
    """Flag a 2x page whose warm time is over SUPERLINEAR x its 1x twin's."""
    for stem, p in pages.items():
        if not stem.endswith("-2x") or p["warm_ms"] is None:
            continue
        one = pages.get(stem[:-3] + "-1x")
        if one and one["warm_ms"]:
            growth = p["warm_ms"] / one["warm_ms"]
            p["growth_1x_2x"] = round(growth, 3)
            if growth > SUPERLINEAR:
                p["flags"].append("SUPERLINEAR %.2f" % growth)


def score(totals, chrome_totals):
    """100 x geomean over the 2x pages ok in both of (Chrome ms / ours). (score, pages used)."""
    ratios, used = [], []
    for stem in sorted(totals):
        if not stem.endswith("-2x"):
            continue
        ours, theirs = totals.get(stem), (chrome_totals or {}).get(stem)
        if isinstance(ours, (int, float)) and isinstance(theirs, (int, float)) and ours > 0 and theirs > 0:
            ratios.append(theirs / ours)
            used.append(stem)
    if not ratios:
        return None, used
    return round(100.0 * math.exp(sum(math.log(r) for r in ratios) / len(ratios)), 2), used


def load_chrome_ref(path, page_set):
    """The summary of a chrome census2x result, if its page set is this one's; else SystemExit(2)."""
    ref = json.loads(pathlib.Path(path).read_text())
    s = ref.get("summary") or {}
    if s.get("engine") != "chrome":
        raise RefusedRef("--chrome-ref %s is a %s run, not chrome" % (path, s.get("engine")))
    if s.get("page_set") != page_set:
        raise RefusedRef("--chrome-ref %s ran page set %s, this run is %s" % (path, str(s.get("page_set"))[:12], page_set[:12]))
    return s


class RefusedRef(Exception):
    pass


def build_result(files, iterations, progress, lost, meta, chrome_ref=None, chrome_ref_path=None, first_in_launch=()):
    """(summary, detail) for the result JSON."""
    runs = runs_from_progress(progress)
    pages = {stem: summarise_page(e) for stem, e in page_runs(files, iterations, runs, lost, first_in_launch).items()}
    superlinear(pages)
    totals = {k: p["warm_ms"] for k, p in pages.items()}
    status = {k: p["status"] for k, p in pages.items()}
    sc, used = (None, [])
    basis = None
    if chrome_ref is not None and meta["engine"] != "chrome" and meta["mode"] != "counters":
        sc, used = score(totals, chrome_ref.get("totals"))
        basis = "chrome-ref %s page_set %s" % (pathlib.Path(chrome_ref_path).name, meta["page_set"][:12])
        for stem, p in pages.items():
            theirs = (chrome_ref.get("totals") or {}).get(stem)
            if p["warm_ms"] and isinstance(theirs, (int, float)) and theirs > 0:
                p["ratio_to_chrome"] = round(p["warm_ms"] / theirs, 3)
        chrome_broken = sorted(k for k, v in (chrome_ref.get("status") or {}).items() if v != "ok")
    else:
        chrome_broken = []
    clock_bad = sorted(k for k, v in status.items() if v == "CLOCK SUSPECT")
    void = None
    if clock_bad:
        # A clock that does not keep wall time makes every time in the run doubtful, not only that page's.
        void = "CLOCK SUSPECT on %s" % ", ".join(clock_bad)
        sc = None
    summary = {
        "score": sc,
        "score_void": void,
        "clock_suspect": bool(clock_bad),
        "score_basis": basis,
        "score_pages": used,
        "totals": totals,
        "cold": {k: p["cold_ms"] for k, p in pages.items()},
        "status": status,
        "broken": sorted(k for k, v in status.items() if v != "ok"),
        "chrome_broken": chrome_broken,
        "flags": {k: p["flags"] for k, p in pages.items() if p["flags"]},
        "engine": meta["engine"],
        "label": meta["label"],
        "build": meta["build"],
        "page_set": meta["page_set"],
        "mode": meta["mode"],
        "hooks": meta["mode"] == "counters",
        "machine": meta["machine"],
        "started": meta["started"],
    }
    detail = {"iterations": iterations, "files": files, "pages": pages,
              "runs": {str(k): v["record"] for k, v in sorted(runs.items())}, "lost": {str(k): v for k, v in lost.items()}}
    return summary, detail


def verdict_line(summary):
    sc = summary["score"]
    head = "census2x %s %s: score %s" % (summary["engine"], summary["label"], "%.1f" % sc if sc is not None else "n/a")
    ok = sum(1 for v in summary["status"].values() if v == "ok")
    return "%s · %d/%d pages ok%s" % (head, ok, len(summary["status"]),
                                       " · broken: " + ", ".join("%s (%s)" % (b, summary["status"][b]) for b in summary["broken"])
                                       if summary["broken"] else "")


# ── --ab ───────────────────────────────────────────────────────────────────

def ab_result(base_results, head_results, chrome_ref=None):
    """--ab: {"summary": ..., "phase_delta": ...} from each arm's census2x results (the rounds' JSONs).
    An arm's page time is the median of its rounds' warm totals (None if any round broke)."""
    def merged(results, pick):
        out = {}
        for r in results:
            for k, v in pick(r).items():
                out.setdefault(k, []).append(v)
        return {k: (median(v) if all(x is not None for x in v) else None) for k, v in out.items()}

    def phases(results):
        out = {}
        for r in results:
            for stem, p in r["census2x"]["pages"].items():
                for ph, ms in (p.get("phases_ms") or {}).items():
                    out.setdefault(stem, {}).setdefault(ph, []).append(ms)
        return {stem: {ph: median(v) for ph, v in d.items()} for stem, d in out.items()}

    base = merged(base_results, lambda r: r["summary"]["totals"])
    head = merged(head_results, lambda r: r["summary"]["totals"])
    delta = {k: (round(head[k] - base[k], 3) if base.get(k) is not None and head.get(k) is not None else None)
             for k in sorted(set(base) | set(head))}
    pb, ph = phases(base_results), phases(head_results)
    phase_delta = {stem: {p: round(ph[stem][p] - pb[stem][p], 3) for p in sorted(set(pb[stem]) & set(ph[stem]))}
                   for stem in sorted(set(pb) & set(ph))}
    broken = sorted(set(b for r in base_results + head_results for b in r["summary"]["broken"]))
    sb = sh = None
    if chrome_ref is not None:
        sb, _ = score(base, chrome_ref.get("totals"))
        sh, _ = score(head, chrome_ref.get("totals"))
    return {"summary": {"base_totals": base, "head_totals": head, "delta": delta, "broken": broken,
                        "score_base": sb, "score_head": sh,
                        "score_delta": round(sh - sb, 2) if sb is not None and sh is not None else None},
            "phase_delta": phase_delta}
