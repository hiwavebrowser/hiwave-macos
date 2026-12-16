"""SCROLL-FRAMES: the dropped-frame count, the same definition on HiWave's frame log and Chrome's trace.

Run by the script guards through scripts/tests/test_everyday_tasks.py (CI's python3 loop and pytest,
the gate's scripts stage), and by `python3 tools/everyday_tasks/test_frames.py`.
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import frames  # noqa: E402

V = frames.VSYNC_60HZ_MS


def test_an_interval_of_one_and_a_half_vsyncs_or_more_drops_frames():
    assert frames.dropped([V, V, 1.4 * V]) == 0
    assert frames.dropped([1.5 * V]) == 1  # round(1.5) = 2 in Python's banker's rounding: one dropped
    assert frames.dropped([2 * V]) == 1
    assert frames.dropped([3 * V, 2.9 * V]) == 4
    assert frames.dropped([100.0], vsync_ms=1000 / 120) == 11


def _row(t, interval, inp=None, new=True, role="page", view=1):
    return {"t_ms": t, "interval_ms": interval, "new": new, "role": role, "view": view, "input": inp,
            "frame_ms": 1.0, "phases_ms": {}}


def test_hiwave_counts_a_scrolls_intervals_but_not_the_gap_before_it():
    began = {"kind": "trackpad", "dx": 0, "dy": -10, "phase": "began", "events": 1}
    step = dict(began, phase="changed")
    rows = [
        _row(0, 0),                          # a frame before any scroll: not in a scroll
        _row(2000, 2000, began),             # the gesture's first frame: its interval is the idle gap
        _row(2000 + V, V, step),
        _row(2000 + 4 * V, 3 * V, step),     # two frames dropped
        _row(2000 + 4 * V, 0, step, role="chrome"),  # the app's own view: not the page
        _row(2000 + 5 * V, V, step, new=False),      # a redraw without a new commit: left out
        _row(2000 + 6 * V, 2 * V),           # the scroll's tail (within 300 ms): one dropped
        _row(5000, 5000 - 2000 - 6 * V),     # long after: not in a scroll
    ]
    got = frames.hiwave_scroll_intervals(rows)
    assert [round(x, 3) for x in got] == [round(V, 3), round(3 * V, 3), round(2 * V, 3)]
    assert frames.dropped(got) == 3
    assert frames.summary(got)["frames"] == 4


def _rep(i, ts_us, end_us, state="STATE_PRESENTED_ALL", scroll="SCROLL_COMPOSITOR_THREAD", tree=2):
    args = {"frame_reporter": {"state": state, "scroll_state": scroll, "layer_tree_host_id": tree}}
    return [{"name": "PipelineReporter", "ph": "b", "cat": "cc,benchmark", "pid": 1, "id2": {"local": hex(i)}, "ts": ts_us, "args": args},
            {"name": "PipelineReporter", "ph": "e", "cat": "cc,benchmark", "pid": 1, "id2": {"local": hex(i)}, "ts": end_us}]


def test_chrome_counts_the_same_way_from_its_pipeline_reporter_events():
    us = V * 1000
    ev = []
    ev += _rep(1, 0, 10, scroll="SCROLL_NONE")                 # before the scroll
    ev += _rep(2, 1000_000, 1000_010)                          # first scroll frame: gap before it not counted
    ev += _rep(3, 1000_000 + us, 1000_010 + us)
    ev += _rep(4, 1000_000 + 2 * us, 0, state="STATE_DROPPED")  # Chrome's own dropped frame: not presented
    ev += _rep(5, 1000_000 + 3 * us, 1000_010 + 3 * us)        # two vsyncs after the last presented: one dropped
    ev += _rep(6, 1000_000, 1000_010 + 3 * us, tree=9, scroll="SCROLL_NONE")  # another layer tree: ignored
    got = frames.chrome_scroll_intervals(ev)
    assert [round(x, 3) for x in got] == [round(V, 3), round(2 * V, 3)]
    assert frames.dropped(got) == 1
    assert frames.chrome_scroll_intervals(_rep(1, 0, 10, scroll="SCROLL_NONE")) == []


def test_chrome_uses_the_drivers_scroll_marks_when_the_trace_has_them():
    """Chrome 148 reports SCROLL_NONE on a wheel scroll's frames: the driver's marks bound the gesture."""
    us = V * 1000
    mark = lambda ts, m: {"name": "TimeStamp", "ph": "I", "ts": ts, "args": {"data": {"message": m}}}  # noqa: E731
    ev = [mark(500_000, "everyday-scroll-begin"), mark(1000_000 + 4 * us, "everyday-scroll-end")]
    ev += _rep(1, 0, 10, scroll="SCROLL_NONE")                                  # before the window
    for i, k in enumerate([0, 1, 2, 4]):                                       # one frame missing at 3
        ev += _rep(10 + i, 1000_000 + k * us - 10, 1000_000 + k * us, scroll="SCROLL_NONE")
    ev += _rep(20, 1000_000 + 9 * us, 1000_000 + 9 * us, scroll="SCROLL_NONE")  # after the window
    got = frames.chrome_scroll_intervals(ev)
    assert [round(x, 3) for x in got] == [round(V, 3), round(V, 3), round(2 * V, 3)]
    assert frames.dropped(got) == 1


if __name__ == "__main__":
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
    print("ok")
