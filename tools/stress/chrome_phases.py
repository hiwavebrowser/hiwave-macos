#!/usr/bin/env python3
"""Chrome's own account of a page's phases: from a Chrome trace, the renderer main thread's time by
subsystem inside each of the page's `performance.measure` spans, and the compositor, raster and GPU
threads' busy time in the same spans.

    python3 tools/stress/chrome_phases.py <trace.json> [--prefix c2x:]

The trace is run.py's `--chrome-trace` (cdp.py: whole browser, the categories in cdp.TRACE_CATEGORIES).
A page phase is a measure (`performance.measure(name, ...)`, blink.user_timing); with --prefix only
measures whose names start with it, and the phase is the name less the prefix (census2x's `c2x:style`
is the phase `style`).

Main-thread time is attributed by the innermost named event running at each instant (self time),
clipped to the span, so a forced layout inside a script call counts as layout and a script task that
runs across two phases is split between them. Chrome's event names map to our subsystem names
(SUBSYSTEMS); `idle` is the span's wall time the main thread spent in no task at all (waiting for a
frame, a timer or a message). Off-main threads count each task's whole duration, clipped to the span.

Shapes only: phase names, subsystem names, milliseconds. Prints JSON.
"""
import argparse
import bisect
import json
import statistics
import sys

SCHEMA = 1

# Our subsystem names, each with Chrome's main-thread event names for it (first match wins). The
# design (docs/design/CENSUS2X_BENCH.md) names ParseHTML, UpdateLayoutTree, Layout, Paint and Commit;
# the rest are what else runs on the renderer main thread, so the columns add up to its busy time.
SUBSYSTEMS = [
    ("parse", {"ParseHTML", "ParseAuthorStyleSheet"}),
    ("style", {"UpdateLayoutTree", "RecalculateStyles"}),
    ("layout", {"Layout"}),
    ("paint", {"PrePaint", "Paint", "PaintSetup", "PaintImage", "Layerize", "UpdateLayer", "UpdateLayerTree"}),
    ("commit", {"Commit"}),
    ("script", {"EvaluateScript", "FunctionCall", "TimerFire", "FireAnimationFrame", "EventDispatch",
                "RunMicrotasks", "XHRReadyStateChange", "XHRLoad", "v8.compile", "v8.compileModule",
                "v8.evaluateModule", "v8.run", "v8.callFunction", "V8.Execute"}),
    ("gc", {"MinorGC", "MajorGC"}),
]
GC_PREFIXES = ("V8.GC", "BlinkGC", "CppGC", "ThreadState::")
MAIN_COLUMNS = [name for name, _ in SUBSYSTEMS] + ["other", "idle"]
OFF_MAIN = ["compositor", "raster", "gpu", "display"]
COLUMNS = MAIN_COLUMNS + OFF_MAIN

# What each column is in HiWave's terms, for the report viewer's side-by-side bars.
OURS = {
    "parse": "parse: HTML parser and stylesheet parsing",
    "style": "style: cascade and computed style (HiWave's SVG paint prepass runs here too)",
    "layout": "layout: box build, block, inline, flex, grid, text",
    "paint": "paint: display list (Chrome: pre-paint, paint, layerize)",
    "commit": "commit: the frame handed to the compositor (HiWave: the frame snapshot)",
    "script": "script: JS and calls into the DOM",
    "gc": "gc: garbage collection on the main thread",
    "other": "other: main-thread tasks in no named event",
    "idle": "idle: the main thread in no task (waiting for a frame, timer or message)",
    "compositor": "off the main thread: the renderer's compositor thread",
    "raster": "off the main thread: raster workers",
    "gpu": "off the main thread: the GPU process's main thread",
    "display": "off the main thread: the display compositor (viz)",
}


def classify(name):
    for column, names in SUBSYSTEMS:
        if name in names:
            return column
    if name.startswith(GC_PREFIXES):
        return "gc"
    return "other"


def thread_class(name):
    if name == "Compositor":
        return "compositor"
    if name.startswith("CompositorTileWorker"):
        return "raster"
    if name == "CrGpuMain":
        return "gpu"
    if name in ("VizCompositorThread", "CompositorGpuThread"):
        return "display"
    return None


def events_of(trace):
    return trace["traceEvents"] if isinstance(trace, dict) else trace


def complete_events(events):
    """{(pid, tid): [(ts, dur, name)]}: X events, and B/E pairs joined (an E closes the most recent open
    B of its name on its thread, or the most recent one when it names none)."""
    out, open_ = {}, {}
    for e in events:
        ph = e.get("ph")
        key = (e.get("pid"), e.get("tid"))
        if ph == "X" and "dur" in e and "ts" in e:
            out.setdefault(key, []).append((float(e["ts"]), float(e["dur"]), e.get("name", "")))
        elif ph == "B" and "ts" in e:
            open_.setdefault(key, []).append((float(e["ts"]), e.get("name", "")))
        elif ph == "E" and "ts" in e:
            stack = open_.get(key)
            if not stack:
                continue
            name = e.get("name")
            i = len(stack) - 1
            if name:
                while i >= 0 and stack[i][1] != name:
                    i -= 1
                if i < 0:
                    i = len(stack) - 1
            ts, bname = stack.pop(i)
            out.setdefault(key, []).append((ts, max(0.0, float(e["ts"]) - ts), bname))
    return out


def thread_names(events):
    return {(e.get("pid"), e.get("tid")): e.get("args", {}).get("name", "")
            for e in events if e.get("ph") == "M" and e.get("name") == "thread_name"}


def measures(events, prefix=""):
    """The page's performance.measure spans, in start order: [{name, start, end, pid, tid}] (trace us).
    Chrome writes a measure as a nestable async pair (ph b/e, blink.user_timing) at the measure's own
    start and end times."""
    begins, spans = {}, []
    for e in events:
        if "blink.user_timing" not in str(e.get("cat", "")):
            continue
        name = e.get("name", "")
        if not name.startswith(prefix):
            continue
        ph = e.get("ph")
        ident = json.dumps(e.get("id2", e.get("id")), sort_keys=True)
        key = (e.get("pid"), name, ident)
        if ph == "b":
            begins.setdefault(key, []).append(e)
        elif ph == "e" and begins.get(key):
            b = begins[key].pop(0)
            spans.append({"name": name, "start": float(b["ts"]), "end": float(e["ts"]),
                          "pid": b.get("pid"), "tid": b.get("tid")})
        elif ph == "X" and "dur" in e:
            spans.append({"name": name, "start": float(e["ts"]), "end": float(e["ts"]) + float(e["dur"]),
                          "pid": e.get("pid"), "tid": e.get("tid")})
    spans.sort(key=lambda s: (s["start"], s["end"]))
    return spans


def innermost_segments(evs):
    """The thread's time as [(start, end, column)], each instant given to the innermost event running
    then (self time); instants in no event are left out. Sorted by start, never overlapping."""
    evs = sorted(evs, key=lambda e: (e[0], -e[1]))
    segs, stack, cursor = [], [], None

    def emit(a, b, column):
        if b > a:
            segs.append((a, b, column))

    for ts, dur, name in evs:
        while stack and stack[-1][0] <= ts:
            end, column = stack.pop()
            emit(cursor, end, column)
            cursor = end
        if stack:
            emit(cursor, ts, stack[-1][1])
        end = ts + dur
        if stack:
            end = min(end, stack[-1][0])  # a child never outlasts its parent
        cursor = ts
        stack.append((end, classify(name)))
    while stack:
        end, column = stack.pop()
        emit(cursor, end, column)
        cursor = end
    return segs


def outermost_tasks(evs):
    """[(start, end)] of a thread's outermost events: its busy time, each task counted once."""
    out, last_end = [], float("-inf")
    for ts, dur, _ in sorted(evs, key=lambda e: (e[0], -e[1])):
        if ts >= last_end:
            out.append((ts, ts + dur))
            last_end = ts + dur
    return out


def clipped(intervals, starts, a, b):
    """Overlap of sorted, non-overlapping [(start, end, ...)] with [a, b]: yields (overlap_us, item)."""
    i = max(0, bisect.bisect_right(starts, a) - 1)
    while i < len(intervals) and intervals[i][0] < b:
        lo, hi = max(a, intervals[i][0]), min(b, intervals[i][1])
        if hi > lo:
            yield hi - lo, intervals[i]
        i += 1


def ms(us):
    return round(us / 1000.0, 3)


def table(trace, prefix=""):
    """The per-phase subsystem table: every measure span with its columns (ms), and per phase the
    first span (cold) and the median over all of them."""
    events = events_of(trace)
    spans = measures(events, prefix)
    names = thread_names(events)
    out = {"schema": SCHEMA, "prefix": prefix, "columns": COLUMNS, "ours": OURS,
           "chrome_events": {c: sorted(n) for c, n in SUBSYSTEMS},
           "spans": [], "phases": {}}
    if not spans:
        out["error"] = "no performance.measure%s in the trace" % (" named %s*" % prefix if prefix else "")
        return out
    threads = complete_events(events)
    pid = spans[0]["pid"]
    mains = [k for k in threads if k[0] == pid and names.get(k) == "CrRendererMain"]
    main = (pid, spans[0]["tid"]) if (pid, spans[0]["tid"]) in mains else (mains[0] if mains else None)
    if main is None:
        out["error"] = "no renderer main thread for the measures' process"
        return out
    out["renderer"] = {"pid": pid, "main_tid": main[1]}
    segs = innermost_segments(threads[main])
    seg_starts = [s[0] for s in segs]
    tasks = outermost_tasks(threads[main])
    task_starts = [t[0] for t in tasks]
    off = []
    for key, evs in threads.items():
        cls = thread_class(names.get(key, ""))
        if cls is None or (cls in ("compositor", "raster") and key[0] != pid):
            continue
        t = outermost_tasks(evs)
        off.append((cls, t, [x[0] for x in t]))
    origin = spans[0]["start"]
    for s in spans:
        a, b = s["start"], s["end"]
        cols = dict.fromkeys(COLUMNS, 0.0)
        for us, seg in clipped(segs, seg_starts, a, b):
            cols[seg[2]] += us
        busy = sum(us for us, _ in clipped(tasks, task_starts, a, b))
        named = sum(cols[c] for c in MAIN_COLUMNS[:-2])
        # Task time in no named event (or in one this table does not name) is "other"; the rest idle.
        cols["other"] = max(cols["other"], busy - named)
        cols["idle"] = max(0.0, (b - a) - busy)
        for cls, t, starts in off:
            cols[cls] += sum(us for us, _ in clipped(t, starts, a, b))
        phase = s["name"][len(prefix):]
        out["spans"].append({"phase": phase, "start_ms": ms(a - origin), "wall_ms": ms(b - a),
                             "ms": {c: ms(v) for c, v in cols.items()}})
    for phase in dict.fromkeys(sp["phase"] for sp in out["spans"]):
        rows = [sp for sp in out["spans"] if sp["phase"] == phase]
        out["phases"][phase] = {
            "n": len(rows),
            "wall_ms": round(statistics.median(r["wall_ms"] for r in rows), 3),
            "cold": rows[0]["ms"],
            "median": {c: round(statistics.median(r["ms"][c] for r in rows), 3) for c in COLUMNS},
        }
    return out


def attach_runs(tab, progress):
    """census2x: give each span the run it belongs to, from the runner's progress posts. A phase's
    measure is made when its timed part ends, before its checks, so each span matches, in order, the
    next `c2x-phase` end post of the same phase that ran its timed part (status ok or BREAK); load-mode
    phases and SKIP or ERROR ends have no measure and are passed over. Returns how many spans matched;
    the rest keep run None (the table says so in `unmatched`)."""
    ends = [p for p in progress if isinstance(p, dict) and p.get("event") == "c2x-phase"
            and p.get("state") == "end" and p.get("status") in ("ok", "BREAK")]
    i, matched = 0, 0
    for sp in tab.get("spans", []):
        sp["run"] = None
        j = i
        while j < len(ends) and ends[j].get("phase") != sp["phase"]:
            j += 1
        if j == len(ends):
            break
        sp["run"] = ends[j].get("run")
        matched += 1
        i = j + 1
    tab["unmatched"] = len(tab.get("spans", [])) - matched
    return matched


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("trace")
    ap.add_argument("--prefix", default="")
    args = ap.parse_args()
    with open(args.trace) as f:
        trace = json.load(f)
    json.dump(table(trace, args.prefix), sys.stdout, indent=1)
    print()


if __name__ == "__main__":
    main()
