"""SCROLL-FRAMES: dropped frames during a scroll, one definition for both browsers.

A scroll's presented frames are taken in order. Each interval between two presented frames of the
same scroll is held against the display's vsync interval: an interval of 1.5 vsync intervals or
more dropped round(interval / vsync) - 1 frames. The interval before a scroll's first frame (the
idle gap before the gesture) is never counted.

- HiWave: the frame log (`HIWAVE_FRAME_LOG=1`, crates/rustkit-engine/src/frame_log.rs). The page's
  new frames, in a scroll as `tools/frames/summarize.py` marks it (a frame that answered a scroll
  input, or within 300 ms after one), a gesture's `began` frame left out; `interval_ms` is the time
  since the view's last presented frame.
- Chrome: its trace's `PipelineReporter` events (categories `cc,benchmark`). A frame is presented
  when its state is `STATE_PRESENTED_ALL` or `STATE_PRESENTED_PARTIAL`, at the event's end (the
  reporters' ids are reused slots, never two in flight at once, so a begin pairs with the next end of
  its id). The scroll is the gesture's window, between the driver's `console.timeStamp` marks
  `everyday-scroll-begin` / `-end` (category `devtools.timeline`): Chrome 148 reports
  `scroll_state: SCROLL_NONE` on every frame of a wheel scroll (checked on wikipedia's recording), so
  the state is used only when a trace has no marks. Only the layer tree with the most frames in the
  scroll counts (the page's).

The count means something only for a gesture that delivers input at least once a vsync (the
real-window leg's scroll does): HiWave presents a frame only when something changed, so a gap
between slower inputs would read as drops. Run by tools/everyday_tasks/run.py; tested by
tools/everyday_tasks/test_frames.py.
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "frames"))
import summarize  # noqa: E402  tools/frames: the frame log's reader

VSYNC_60HZ_MS = 1000.0 / 60.0
PRESENTED = ("STATE_PRESENTED_ALL", "STATE_PRESENTED_PARTIAL")


def dropped(intervals: list[float], vsync_ms: float = VSYNC_60HZ_MS) -> int:
    """Frames dropped over a scroll's intervals (ms): each interval of >= 1.5 vsync dropped
    round(interval / vsync) - 1."""
    return sum(max(0, round(d / vsync_ms) - 1) for d in intervals if d >= 1.5 * vsync_ms)


def hiwave_scroll_intervals(rows: list[dict]) -> list[float]:
    """The intervals between a scroll's presented frames, from frame-log rows."""
    frames = [summarize.upgrade(dict(r)) for r in rows if "t_ms" in r]
    frames = [f for f in frames if f.get("new") and f.get("role") == "page"]
    summarize.mark_scroll(frames)
    return [float(f.get("interval_ms") or 0.0) for f in frames
            if f.get("_scroll") and f.get("_after_scroll") and (f.get("input") or {}).get("phase") != "began"]


def _async_key(e: dict) -> tuple:
    id2 = e.get("id2") or {}
    return (e.get("pid"), e.get("cat"), e.get("id") or id2.get("local") or id2.get("global"))


def chrome_scroll_intervals(events: list[dict]) -> list[float]:
    """The intervals between a scroll's presented frames, from a Chrome trace's events."""
    marks = sorted((e.get("ts", 0), ((e.get("args") or {}).get("data") or {}).get("message"))
                   for e in events if e.get("name") == "TimeStamp")
    windows, start = [], None
    for ts, msg in marks:
        if msg == "everyday-scroll-begin":
            start = ts
        elif msg == "everyday-scroll-end" and start is not None:
            windows.append((start, ts))
            start = None
    begins = {}
    frames = []  # (end_us, scrolling, layer tree)
    for e in sorted((e for e in events if e.get("name") == "PipelineReporter"), key=lambda e: e.get("ts", 0)):
        k = _async_key(e)
        if e.get("ph") == "b":
            begins[k] = e
        elif e.get("ph") == "e" and k in begins:
            rep = ((begins.pop(k).get("args") or {}).get("frame_reporter") or {})
            if rep.get("state") in PRESENTED:
                scrolling = (any(a <= e["ts"] <= b for a, b in windows) if windows
                             else rep.get("scroll_state", "SCROLL_NONE") != "SCROLL_NONE")
                frames.append((e["ts"], scrolling, rep.get("layer_tree_host_id")))
    trees: dict = {}
    for _, scrolling, tree in frames:
        trees[tree] = trees.get(tree, 0) + (1 if scrolling else 0)
    if not trees or not max(trees.values()):
        return []
    page = max(trees, key=lambda t: trees[t])
    out, prev = [], None
    for ts, scrolling, tree in sorted(f for f in frames if f[2] == page):
        if scrolling and prev is not None and prev[1]:
            out.append((ts - prev[0]) / 1000.0)
        prev = (ts, scrolling)
    return out


def summary(intervals: list[float], vsync_ms: float = VSYNC_60HZ_MS) -> dict:
    return {"frames": len(intervals) + (1 if intervals else 0), "dropped": dropped(intervals, vsync_ms),
            "vsync_ms": round(vsync_ms, 3)}
