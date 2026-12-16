"""SCROLL-FRAMES: the dropped-frame count, the same rule on HiWave's frame log and Chrome's trace.

Run by the script guards through scripts/tests/test_everyday_tasks.py (CI's python3 loop and pytest,
the gate's scripts stage), and by `python3 tools/everyday_tasks/test_frames.py`.
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import frames  # noqa: E402

V = 1000.0 / 60.0


def test_an_interval_of_one_and_a_half_vsyncs_or_more_drops_frames():
    assert frames.dropped([V, V, 1.4 * V], V) == 0
    assert frames.dropped([1.5 * V], V) == 1
    assert frames.dropped([2 * V], V) == 1
    assert frames.dropped([3 * V, 2.9 * V], V) == 4
    assert frames.dropped([100.0], 1000 / 120) == 11


# One sequence for both browsers: a gesture from t=1000 to t=1000+6V (inputs), frames presented at
# these times. Two frames missing at 3V and 4V (one interval of 3V: two dropped); one frame in the
# tail (within TAIL_MS of the gesture's end, one dropped: 2V after the last); one frame after the
# tail (a page animation, not counted); one before the gesture (the idle gap, not counted).
START = 1000.0
PRESENTS = [500.0] + [START + k * V for k in (0, 1, 2, 5, 6, 8)] + [START + 6 * V + frames.TAIL_MS + 50]
ANSWERED = {START + k * V for k in (0, 1, 2, 5, 6)}  # the frames that answered an input
WINDOW = (START, START + 6 * V)


def _hiwave_rows():
    rows = [{"frame_log": 1}]
    for t in PRESENTS:
        rows.append({"t_ms": t, "new": True, "role": "page", "view": 1,
                     "input": {"kind": "trackpad", "phase": "changed"} if t in ANSWERED else None})
    rows.append({"t_ms": START + 2 * V, "new": True, "role": "chrome", "view": 2, "input": None})  # app's own view
    rows.append({"t_ms": START + 3 * V, "new": False, "role": "page", "view": 1, "input": None})  # a redraw
    return rows


def _rep(i, end_ms, state="STATE_PRESENTED_ALL", tree=2):
    args = {"frame_reporter": {"state": state, "scroll_state": "SCROLL_NONE", "layer_tree_host_id": tree}}
    slot = {"local": hex(i % 4)}  # Chrome reuses reporter ids (slots)
    return [{"name": "PipelineReporter", "ph": "b", "cat": "cc,benchmark", "pid": 1, "id2": slot, "ts": end_ms * 1000 - 5, "args": args},
            {"name": "PipelineReporter", "ph": "e", "cat": "cc,benchmark", "pid": 1, "id2": slot, "ts": end_ms * 1000}]


def _chrome_events():
    mark = lambda t, m: {"name": "TimeStamp", "ph": "I", "ts": t * 1000, "args": {"data": {"message": m}}}  # noqa: E731
    ev = [mark(WINDOW[0], frames.MARK_BEGIN), mark(WINDOW[1], frames.MARK_END)]
    for i, t in enumerate(PRESENTS):
        ev += _rep(i, t)
    ev += _rep(90, START + 3 * V, state="STATE_DROPPED")      # Chrome's own dropped frame: not presented
    ev += _rep(91, START + 3.5 * V, tree=9)                   # another layer tree: not the page
    return ev


def test_the_same_frame_sequence_gives_the_same_count_from_both_readers():
    """#1950 R2: one window and one tail rule for both sides."""
    h = frames.hiwave_count(_hiwave_rows(), V)
    c = frames.chrome_count(_chrome_events(), V)
    assert h == c, (h, c)
    assert h["frames"] == 6 and h["dropped"] == 3, h
    assert h["intervals_ms"] == [round(V, 3), round(V, 3), round(3 * V, 3), round(V, 3), round(2 * V, 3)]


def test_no_gesture_means_no_count():
    assert frames.hiwave_count([{"t_ms": 1.0, "new": True, "role": "page", "input": None}], V) is None
    assert frames.chrome_count(_rep(1, 10.0), V) is None


def test_the_vsync_is_read_from_the_main_display():
    text = """Graphics/Displays:

    Apple M2 Max:

      Displays:
        DELL U2720Q:
          Resolution: 3840 x 2160 (2160p/4K UHD 1 - Ultra High Definition)
          UI Looks like: 1920 x 1080 @ 60.00Hz
        Studio Display:
          Resolution: 5120 x 2880 (5K)
          UI Looks like: 2560 x 1440 @ 120.00Hz
          Main Display: Yes
"""
    assert frames.parse_display_hz(text) == 120.0
    assert frames.parse_display_hz(text.replace("          Main Display: Yes\n", "")) == 60.0
    assert frames.parse_display_hz("no displays") is None


if __name__ == "__main__":
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
    print("ok")
