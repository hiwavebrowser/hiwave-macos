"""SCROLL-FRAMES: dropped frames during a scroll, one definition for both browsers.

One rule, applied by `count` to both browsers' presented frames:

- **The window.** A gesture runs from its start to its end as the browser saw it, plus TAIL_MS (the
  frame that answers the last input, if it is on time). Only presented frames inside the window count.
- **The count.** Each interval between two consecutive presented frames in the window is held against
  the display's vsync interval: an interval of 1.5 vsync intervals or more dropped
  round(interval / vsync) - 1 frames. The window's first frame has no interval (the idle gap before
  the gesture is never counted).
- **The vsync** is read from the display the run used (`display_vsync_ms`: the main display's refresh
  rate, from `system_profiler SPDisplaysDataType`), never assumed.

Where each browser's frames and window come from:

- HiWave: the frame log (`HIWAVE_FRAME_LOG=1`, crates/rustkit-engine/src/frame_log.rs): the page's new
  frames at their `t_ms`. The gesture is the span of the frames that answered a wheel or trackpad input
  (rows with `input`), first to last.
- Chrome: its trace's `PipelineReporter` events (categories `cc,benchmark`): a frame is presented when
  its state is `STATE_PRESENTED_ALL` or `STATE_PRESENTED_PARTIAL`, at the event's end (the reporters'
  ids are reused slots, never two in flight at once, so a begin pairs with the next end of its id). The
  gesture is the driver's `console.timeStamp` marks `everyday-scroll-begin` / `-end` (category
  `devtools.timeline`): Chrome 148 reports `scroll_state: SCROLL_NONE` on every frame of a wheel scroll
  (checked on wikipedia's recording), so its frames cannot say where the scroll is. Only the layer tree
  with the most frames in the window counts (the page's).

The count means something only for a gesture that delivers input at least once a vsync (the
real-window leg's `hwdrive wheel` does): HiWave presents a frame only when something changed, so a gap
between slower inputs would read as drops. Run by tools/everyday_tasks/run.py; tested through
scripts/tests/test_everyday_tasks.py.
"""
from __future__ import annotations

import re
import subprocess

TAIL_MS = 100.0
PRESENTED = ("STATE_PRESENTED_ALL", "STATE_PRESENTED_PARTIAL")
MARK_BEGIN, MARK_END = "everyday-scroll-begin", "everyday-scroll-end"


def dropped(intervals: list[float], vsync_ms: float) -> int:
    """Frames dropped over a scroll's intervals (ms): each interval of >= 1.5 vsync dropped
    round(interval / vsync) - 1."""
    return sum(max(0, round(d / vsync_ms) - 1) for d in intervals if d >= 1.5 * vsync_ms)


def count(presents_ms: list[float], window: tuple[float, float] | None, vsync_ms: float) -> dict | None:
    """The rule: presented frames in [start, end + TAIL_MS], their intervals, the drops."""
    if window is None:
        return None
    start, end = window
    inside = sorted(t for t in presents_ms if start <= t <= end + TAIL_MS)
    intervals = [b - a for a, b in zip(inside, inside[1:])]
    return {"frames": len(inside), "dropped": dropped(intervals, vsync_ms), "vsync_ms": round(vsync_ms, 3),
            "intervals_ms": [round(d, 3) for d in intervals]}


def hiwave_frames(rows: list[dict]) -> tuple[list[float], tuple[float, float] | None]:
    """(present times, the gesture's window) from frame-log rows."""
    frames = [r for r in rows if "t_ms" in r and r.get("new") and r.get("role") == "page"]
    answered = [r["t_ms"] for r in frames if r.get("input")]
    return [r["t_ms"] for r in frames], ((min(answered), max(answered)) if answered else None)


def _async_key(e: dict) -> tuple:
    id2 = e.get("id2") or {}
    return (e.get("pid"), e.get("cat"), e.get("id") or id2.get("local") or id2.get("global"))


def chrome_frames(events: list[dict]) -> tuple[list[float], tuple[float, float] | None]:
    """(present times in ms, the gesture's window) from a Chrome trace's events."""
    marks = sorted((e.get("ts", 0) / 1000.0, ((e.get("args") or {}).get("data") or {}).get("message"))
                   for e in events if e.get("name") == "TimeStamp")
    begin = next((t for t, m in marks if m == MARK_BEGIN), None)
    end = next((t for t, m in reversed(marks) if m == MARK_END), None)
    window = (begin, end) if begin is not None and end is not None and end >= begin else None
    begins, frames = {}, []
    for e in sorted((e for e in events if e.get("name") == "PipelineReporter"), key=lambda e: e.get("ts", 0)):
        k = _async_key(e)
        if e.get("ph") == "b":
            begins[k] = e
        elif e.get("ph") == "e" and k in begins:
            rep = ((begins.pop(k).get("args") or {}).get("frame_reporter") or {})
            if rep.get("state") in PRESENTED:
                frames.append((e["ts"] / 1000.0, rep.get("layer_tree_host_id")))
    if window is None or not frames:
        return [], window
    in_window = {}
    for t, tree in frames:
        if window[0] <= t <= window[1] + TAIL_MS:
            in_window[tree] = in_window.get(tree, 0) + 1
    page = max(in_window, key=lambda k: in_window[k]) if in_window else None
    return [t for t, tree in frames if tree == page], window


def hiwave_count(rows: list[dict], vsync_ms: float) -> dict | None:
    return count(*hiwave_frames(rows), vsync_ms)


def chrome_count(events: list[dict], vsync_ms: float) -> dict | None:
    return count(*chrome_frames(events), vsync_ms)


def parse_display_hz(text: str) -> float | None:
    """The main display's refresh rate from `system_profiler SPDisplaysDataType` output (the first
    display when none is marked main)."""
    blocks, cur = [], []
    for line in text.splitlines():
        if re.match(r"^\s{8}\S.*:\s*$", line) and cur:
            blocks.append(cur)
            cur = []
        cur.append(line)
    if cur:
        blocks.append(cur)
    rates = []
    for b in blocks:
        joined = "\n".join(b)
        m = re.search(r"@\s*([\d.]+)\s*Hz", joined) or re.search(r"Refresh Rate:\s*([\d.]+)", joined)
        if m:
            rates.append((("Main Display: Yes" in joined), float(m.group(1))))
    if not rates:
        return None
    return next((hz for main, hz in rates if main), rates[0][1])


def display_vsync_ms() -> float | None:
    """The main display's vsync interval in ms, or None when it cannot be read (the count is then not
    made: a guessed vsync would make up drops)."""
    try:
        out = subprocess.run(["system_profiler", "SPDisplaysDataType"], capture_output=True, text=True, timeout=30).stdout
    except (OSError, subprocess.TimeoutExpired):
        return None
    hz = parse_display_hz(out)
    return 1000.0 / hz if hz else None
