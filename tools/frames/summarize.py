#!/usr/bin/env python3
"""Summarize a HiWave frame log (SCROLL-LAG phase 1).

    python3 tools/frames/summarize.py ~/Library/Logs/hiwave/frames-<stamp>-<pid>.jsonl [--all] [--worst N]

The log is what `HIWAVE_FRAME_LOG=1` writes (crates/rustkit-engine/src/frame_log.rs): one JSON
line per presented frame. This prints:

- frame time (the frame's work, phases summed) p50/p95/p99 and the long-frame counts (over 16.7 ms
  and over 50 ms), for all new frames and for the frames of a scroll;
- the interval between presented frames during a scroll (a gesture's first frame left out: its
  interval is the idle gap before it), input-to-present, the input's wait for its frame, and the
  presenter's wait for its drawable (`acquire_wait_ms`: vsync pacing or GPU backpressure; not in
  frame time). A wait over one vsync interval is GPU backpressure (earlier frames' GPU work held
  every drawable): those frames are counted on their own line and flagged GPU-BACKPRESSURE;
- the frames grouped by cause: the phase that took most of each frame;
- the worst N frames (default 20) with their phase breakdown, threads and counters;
- every full box-tree rebuild during a scroll.

Only page frames that drew a new commit count unless `--all` (the app's own views and redraws of a
frame already shown are left out by default). A frame is "during a scroll" when it answered a
scroll input or came within 300 ms after one on the same view.

Logs written before `acquire_wait_ms` existed counted the acquire as a `composite` phase, inside
`frame_ms` and the long marks; they are read the new way (the wait taken out).
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from collections import defaultdict

PHASES = ["dispatch", "script", "style", "layout", "paint", "raster", "present"]
SCROLL_TAIL_MS = 300.0
LONG_FRAME_MS = 16.7
VERY_LONG_FRAME_MS = 50.0
# One vsync interval at 60 Hz: an acquire wait longer than this is not pacing.
VSYNC_MS = 16.7


def backpressure(frame: dict) -> bool:
    """The acquire waited longer than one vsync: the GPU, not the display, held the drawable."""
    return (frame.get("acquire_wait_ms") or 0.0) > VSYNC_MS


def upgrade(row: dict) -> dict:
    """An older line's `composite` phase (the surface acquire) becomes `acquire_wait_ms`, out of
    `frame_ms` and the long marks, as the engine writes it now."""
    phases = row.get("phases_ms") or {}
    if "acquire_wait_ms" not in row and "composite" in phases:
        wait = phases.pop("composite") or 0.0
        row["acquire_wait_ms"] = wait
        row["frame_ms"] = round(max(0.0, row["frame_ms"] - wait), 3)
        row["over_16ms"] = row["frame_ms"] > LONG_FRAME_MS
        row["over_50ms"] = row["frame_ms"] > VERY_LONG_FRAME_MS
    return row


def load(path: str) -> list[dict]:
    frames = []
    with open(path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
            except json.JSONDecodeError:
                print(f"line {n}: not JSON, skipped", file=sys.stderr)
                continue
            if "frame_ms" not in row:  # the header, or the `truncated` line
                continue
            frames.append(upgrade(row))
    return frames


def pct(values: list[float], p: float) -> float:
    """Nearest-rank percentile; 0 for no values."""
    if not values:
        return 0.0
    s = sorted(values)
    k = max(0, min(len(s) - 1, math.ceil(p / 100.0 * len(s)) - 1))
    return s[k]


def dominant(frame: dict) -> str:
    phases = frame.get("phases_ms", {})
    name, ms = max(((p, phases.get(p, 0.0)) for p in PHASES), key=lambda x: x[1])
    return name if ms > 0 else "none"


def mark_scroll(frames: list[dict]) -> None:
    """Set `_scroll` on frames that answered a scroll input or followed one within 300 ms, and
    `_after_scroll` on those whose previous frame on the view was also in a scroll (the frames whose
    interval measures the scroll, not the idle gap before it)."""
    last_input: dict[int, float] = {}
    prev_scroll: dict[int, bool] = {}
    for f in frames:
        view = f.get("view")
        f["_after_scroll"] = prev_scroll.get(view, False)
        if f.get("input"):
            last_input[view] = f["t_ms"]
            f["_scroll"] = True
        else:
            at = last_input.get(view)
            f["_scroll"] = at is not None and f["t_ms"] - at <= SCROLL_TAIL_MS
        prev_scroll[view] = f["_scroll"]


def stats_line(label: str, values: list[float]) -> str:
    return (
        f"{label}: n={len(values)} p50={pct(values, 50):.1f} p95={pct(values, 95):.1f} "
        f"p99={pct(values, 99):.1f} max={max(values) if values else 0:.1f} ms"
    )


def describe(f: dict) -> str:
    ph = f.get("phases_ms", {})
    c = f.get("counters", {})
    th = f.get("threads", {})
    r = f.get("raster", {})
    inp = f.get("input")
    what = "none"
    if inp:
        what = f"{inp['kind']} dy={inp['dy']:g} dx={inp['dx']:g} {inp['phase']} x{inp['events']}"
    phases = " ".join(f"{p}={ph.get(p, 0):.1f}" for p in PHASES if ph.get(p, 0) >= 0.05)
    return (
        f"  t={f['t_ms'] / 1000:.3f}s frame={f['frame_ms']:.1f}ms interval={f.get('interval_ms', 0):.1f}ms "
        f"input_wait={f.get('input_wait_ms') or 0:.1f}ms acquire_wait={f.get('acquire_wait_ms') or 0:.1f}ms "
        f"cause={dominant(f)} input={what}{' SCROLL' if f.get('_scroll') else ''}"
        f"{' GPU-BACKPRESSURE' if backpressure(f) else ''}\n"
        f"    phases: {phases or '-'}\n"
        f"    threads: page={th.get('page')} present={th.get('present')}\n"
        f"    counters: restyled={c.get('elements_restyled', 0)} laid_out={c.get('boxes_laid_out', 0)} "
        f"display_items={c.get('display_items', 0)} layout_passes={c.get('layout_passes', 0)} "
        f"style_builds={c.get('style_builds', 0)} full_rebuild={c.get('full_rebuild', False)}\n"
        f"    raster: commands={r.get('commands', 0)} indexed_skipped={r.get('indexed_skipped', '-')} "
        f"index_rebuilt={r.get('index_rebuilt', '-')} glyph_retries={r.get('rebuilds', '-')} "
        f"per_pass={r.get('per_pass', '-')}\n"
        f"    url: {f.get('url')}"
    )


def summarize(frames: list[dict], include_all: bool = False, worst: int = 20) -> str:
    mark_scroll(frames)
    if not include_all:
        frames = [f for f in frames if f.get("new") and f.get("role") == "page"]
    out = []
    if not frames:
        return "no frames (page frames with a new commit; try --all)"
    times = [f["frame_ms"] for f in frames]
    scroll = [f for f in frames if f.get("_scroll")]
    out.append(f"frames: {len(frames)} ({len(scroll)} during a scroll)")
    out.append(stats_line("frame time, all", times))
    out.append(
        f"long frames: {sum(1 for f in frames if f.get('over_16ms'))} over 16.7 ms, "
        f"{sum(1 for f in frames if f.get('over_50ms'))} over 50 ms"
    )
    acquire = [f["acquire_wait_ms"] for f in frames if f.get("acquire_wait_ms") is not None]
    if acquire:
        out.append(stats_line("acquire wait for the drawable (vsync; not in frame time), all", acquire))
        pressed = [f for f in frames if backpressure(f)]
        out.append(
            f"GPU backpressure (acquire wait over {VSYNC_MS} ms): {len(pressed)} frames "
            f"({sum(1 for f in pressed if f.get('_scroll'))} during a scroll), "
            f"p95={pct([f['acquire_wait_ms'] for f in pressed], 95):.1f} ms"
        )
    if scroll:
        out.append(stats_line("frame time, scroll", [f["frame_ms"] for f in scroll]))
        out.append(
            f"long scroll frames: {sum(1 for f in scroll if f.get('over_16ms'))} over 16.7 ms, "
            f"{sum(1 for f in scroll if f.get('over_50ms'))} over 50 ms"
        )
        raster = [f["raster"] for f in scroll if "indexed_skipped" in f.get("raster", {})]
        if raster:
            commands = sum(r["commands"] for r in raster)
            skipped = sum(r["indexed_skipped"] for r in raster)
            out.append(
                f"scroll index skipped {skipped}/{commands} commands across {len(raster)} frames, "
                f"rebuilt {sum(r['index_rebuilt'] for r in raster)} times"
            )
            out.append(
                f"glyph atlas retries={sum(r['rebuilds'] for r in raster)} "
                f"per-pass frames={sum(r['per_pass'] for r in raster)}"
            )
        # A gesture's first frame (`began`), or one after a frame that was not in a scroll, measures
        # the gap before the gesture: left out.
        steady = [
            f for f in scroll
            if f.get("_after_scroll") and (f.get("input") or {}).get("phase") != "began"
        ]
        out.append(stats_line("interval between scroll frames", [f.get("interval_ms", 0) for f in steady]))
        waits = [f["input_to_present_ms"] for f in scroll if f.get("input_to_present_ms") is not None]
        if waits:
            out.append(stats_line("input to present, scroll", waits))
        queued = [f["input_wait_ms"] for f in scroll if f.get("input_wait_ms") is not None]
        if queued:
            out.append(stats_line("input wait before its frame (not in frame time), scroll", queued))
        acquire = [f["acquire_wait_ms"] for f in scroll if f.get("acquire_wait_ms") is not None]
        if acquire:
            out.append(stats_line("acquire wait for the drawable (vsync; not in frame time), scroll", acquire))

    out.append("")
    out.append("by cause (the phase that took most of the frame):")
    groups: dict[str, list[dict]] = defaultdict(list)
    for f in frames:
        groups[dominant(f)].append(f)
    for name, group in sorted(groups.items(), key=lambda kv: -sum(f["frame_ms"] for f in kv[1])):
        total = sum(f["frame_ms"] for f in group)
        longs = sum(1 for f in group if f.get("over_16ms"))
        in_scroll = sum(1 for f in group if f.get("_scroll"))
        out.append(
            f"  {name:<9} frames={len(group):<5} long={longs:<5} scroll={in_scroll:<5} total={total:.1f}ms "
            f"p95={pct([f['frame_ms'] for f in group], 95):.1f}ms"
        )

    rebuilds = [f for f in scroll if f.get("counters", {}).get("full_rebuild")]
    out.append("")
    if rebuilds:
        out.append(f"FULL-PAGE REBUILDS DURING A SCROLL: {len(rebuilds)}")
        for f in rebuilds[:worst]:
            out.append(describe(f))
    else:
        out.append("full-page rebuilds during a scroll: none")

    out.append("")
    out.append(f"worst {min(worst, len(frames))} frames:")
    for f in sorted(frames, key=lambda f: -f["frame_ms"])[:worst]:
        out.append(describe(f))
    return "\n".join(out)


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("file")
    ap.add_argument("--all", action="store_true", help="include the app's own views and redraws")
    ap.add_argument("--worst", type=int, default=20)
    args = ap.parse_args(argv)
    print(summarize(load(args.file), include_all=args.all, worst=args.worst))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
