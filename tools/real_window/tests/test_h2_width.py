"""h2 asks where the page's width ends up, not whether it heard a resize.

The sidebar opens about when the page's script first runs, and either can be
first. On a slow start the sidebar was: the page started at 1060 px, right
beside it, had no resize to hear, and the check failed.

No app, no window: a clock of its own, and beacons that arrive at set times.
"""

import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import driver as rw  # noqa: E402
from test_budget_stop_checks import driver_at, status  # noqa: E402

BESIDE = "the page has the width beside the sidebar"


class Beacons:
    """The fixture's requests: `(seconds since the page was opened, "width-1280")`, oldest first."""

    base = "http://127.0.0.1:1"

    def __init__(self, arrive):
        self.now, self.opened, self.arrive = 0.0, None, list(arrive)

    def rows(self):
        return ["/beacon?h2-" + b for t, b in self.arrive if t <= self.now - self.opened]

    def seen(self, needle, since=0):
        return [row for row in self.rows()[since:] if needle in row]

    def mark(self):
        if self.opened is None:
            self.opened = self.now
            return 0
        return len(self.rows())

    def wait(self, needle, timeout, since=0, count=1):
        return True


def h2(tmp_path, monkeypatch, arrive, after_resize=None, window_w=1280):
    """The check's results, with `after_resize[w]` arriving 0.1 s after the window took the width w."""
    d = driver_at(tmp_path, monkeypatch, "Root box built")
    d.fixture = beacons = Beacons(arrive)
    monkeypatch.setattr(rw.time, "time", lambda: beacons.now)
    monkeypatch.setattr(rw.time, "sleep", lambda s: setattr(beacons, "now", beacons.now + s))

    def hw(verb, *args):
        if verb == "resize":
            beacons.arrive += [(beacons.now - beacons.opened + 0.1, b) for b in after_resize.get(args[1], [])]
        return 0, {"w": window_w, "h": 832, "id": 1}

    d.hw = hw
    d.can_resize = after_resize is not None
    d.h2()
    return d


@pytest.mark.parametrize("arrive", [
    [(0, "width-1280"), (0.2, "resize-1060")],          # the page first
    [(0, "width-1060")],                                # the sidebar first
    [(0, "resize-1060"), (0.1, "width-1280")],          # the page first, its two requests the other way round
    [(0, "width-1280"), (1, "resize-1170"), (3, "resize-1060")],   # in steps
])
def test_a_page_that_ends_beside_the_sidebar_passes(tmp_path, monkeypatch, arrive):
    assert status(h2(tmp_path, monkeypatch, arrive), "h2", BESIDE)[0] == "PASS"


@pytest.mark.parametrize("arrive, says", [
    ([(0, "width-1280")], "at the start [1280], at each resize []; expected 1060"),       # never told
    ([(0, "width-1050")], "at the start [1050], at each resize []; expected 1060"),       # a wrong start
    ([(0, "width-1280"), (0.2, "resize-1100")], "[1280], at each resize [1100]; expected 1060"),
    ([], "at the start [], at each resize []; expected 1060"),
])
def test_a_page_that_does_not_fails_and_says_what_it_heard(tmp_path, monkeypatch, arrive, says):
    got, detail = status(h2(tmp_path, monkeypatch, arrive), "h2", BESIDE)
    assert got == "FAIL" and says in detail, detail


def test_the_width_comes_from_the_window(tmp_path, monkeypatch):
    d = h2(tmp_path, monkeypatch, [(0, "width-1060")], window_w=1400)
    assert status(d, "h2", BESIDE)[0] == "FAIL"


def test_a_real_resize_is_heard_at_its_own_width(tmp_path, monkeypatch):
    names = ["the page heard resize at 900x600", "the page heard resize at 1500x900"]
    d = h2(tmp_path, monkeypatch, [(0, "width-1060")], {900: ["resize-680"], 1500: ["resize-1280"]})
    assert [status(d, "h2", n)[0] for n in names] == ["PASS", "PASS"]


def test_another_resize_is_not_the_answer_to_a_real_one(tmp_path, monkeypatch):
    # The sidebar's own resize, late: it used to answer for the 900 px step.
    d = h2(tmp_path, monkeypatch, [(0, "width-1280")], {900: ["resize-1060"], 1500: ["resize-1280"]})
    assert status(d, "h2", "the page heard resize at 900x600")[0] == "FAIL"
    assert status(d, "h2", "the page heard resize at 1500x900")[0] == "PASS"


def test_the_width_a_page_started_with_is_no_answer_to_a_resize(tmp_path, monkeypatch):
    # 1500 less the sidebar is 1280, what a page that is never told anything still says.
    d = h2(tmp_path, monkeypatch, [(0, "width-1280")], {})
    for name in (BESIDE, "the page heard resize at 900x600", "the page heard resize at 1500x900"):
        assert status(d, "h2", name)[0] == "FAIL", name


def test_it_says_how_long_the_width_took(tmp_path, monkeypatch):
    # The check looks for the width 0.5 s after the page was fetched.
    detail = status(h2(tmp_path, monkeypatch, [(0, "width-1280"), (2.5, "resize-1060")]), "h2", BESIDE)[1]
    assert detail.endswith("after 2.0 s"), detail
