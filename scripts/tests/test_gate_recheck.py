"""REPLAY-FIRST (#1934): a live-site mover is settled on offline replay before it is judged. Fakes stand in
for the live HAR capture and the replays (recheck.record_har, recheck.replay_capture), so no binary or
network is touched. Run by CI's script-guards job (python3 and pytest) and the gate's pscripts stage.
"""

import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "gate"))
import recheck  # noqa: E402
import rs_pair  # noqa: E402
import stages  # noqa: E402

MOVER = "%-12s within A 0.00%%  within B 0.00%%  across 3.10%% 3.20%% 3.10%% 3.00%%  failed: 0\n"
STILL = "%-12s within A 0.00%%  within B 0.00%%  across 0.00%% 0.00%% 0.00%% 0.00%%  failed: 0\n"


def fakes(frames=None, har=True, cut=None):
    """record/replay fakes: `frames` maps a binary's name to its replay frame hash; `cut` to a settle cut."""
    calls = {"record": 0, "replay": 0}

    def record(base, url, hdir, wt):
        calls["record"] += 1
        return (Path(hdir) / "rustkit.har.gz", "HAR recorded") if har else (None, "no HAR (blocked)")

    def replay(binary, h, out, wt, server):
        calls["replay"] += 1
        # keyed by the binary's name, or its folder's (the A/B's arms are both called parity-capture)
        key = next((k for k in (Path(binary).name, Path(binary).parent.name) if k in (frames or {}) or k in (cut or {})), "")
        return (frames or {}).get(key, "f00d"), (cut or {}).get(key)
    return record, replay, calls


def go(**kw):
    record, replay, calls = fakes(**kw)
    kind, line = recheck.run("walmart", "https://example.test/", [("base", Path("base")), ("head", Path("head"))],
                             Path("/nonexistent/har"), Path("/nonexistent/out"), Path("/nonexistent/wt"), Path("server.py"),
                             record=record, replay=replay)
    return kind, line, calls


def test_four_identical_replays_are_a_live_variant():
    kind, line, calls = go()
    assert kind == recheck.LIVE_VARIANT and "byte-identical" in line
    assert calls == {"record": 1, "replay": 4}


def test_replays_that_differ_are_judged():
    kind, line, _ = go(frames={"base": "aaaa", "head": "bbbb"})
    assert kind == recheck.DIFFER and "frames differ" in line


def test_no_har_is_no_verdict_and_nothing_is_replayed():
    kind, line, calls = go(har=False)
    assert kind == recheck.NO_VERDICT and "no HAR" in line and calls["replay"] == 0


def test_a_cut_replay_is_no_verdict_even_with_equal_frames():
    kind, line, _ = go(cut={"base": "settle cut short at 100 virtual ms"})
    assert kind == recheck.NO_VERDICT and "NOT COMPARABLE" in line


def test_a_recheck_that_breaks_is_no_verdict():
    def record(*a):
        raise OSError("disk full")
    kind, line = recheck.run("walmart", "https://example.test/", [("base", Path("b")), ("head", Path("h"))], Path("/x"),
                             Path("/x"), Path("/x"), Path("s"), record=record)
    assert kind == recheck.NO_VERDICT and "OSError" in line


def test_budget_caps_at_six():
    b = recheck.Budget()
    assert [b.take() for _ in range(8)] == [True] * 6 + [False] * 2


class Ctx:
    def __init__(self, root, table):
        self.dir, self.wt, self.lines = root, root, []
        self.batch = SimpleNamespace(number=231, previous=230, ab_skip=[], ab_flakes=[], ab_clock="real",
                                     movers_allowed=lambda: False)
        self.store = SimpleNamespace(root=root, har=lambda s: root / "har" / s, replay_server=root / "server.py",
                                     bank=lambda n: root / ("bank%d" % n))
        (root / "websuite").mkdir()
        sites = ",".join('{"id": "%s", "url": "https://%s.test/"}' % (s, s) for s in ("bing", "github", "zillow"))
        (root / "websuite/realsite-top20.json").write_text('{"sites": [%s]}' % sites)
        self.table = table

    def wait_lock(self, *_):
        pass

    wait_load = wait_lock

    def log(self, m):
        self.lines.append(m)

    note = log


def run_stage(table, monkeypatch, **kw):
    record, replay, calls = fakes(**kw)
    monkeypatch.setattr(recheck, "record_har", record)
    monkeypatch.setattr(recheck, "replay_capture", replay)
    with tempfile.TemporaryDirectory() as d:
        ctx = Ctx(Path(d), table)
        p = Path(d) / "ab.txt"
        p.write_text(table)
        monkeypatch.setattr(stages, "ab_pass", lambda *a: p)
        monkeypatch.setattr(stages, "ab_flakes", lambda c: set())
        ok = stages.stage_ab(ctx)
        return ok, ctx.lines, calls


def test_ab_mover_identical_on_replay_is_a_note_not_red(monkeypatch):
    ok, lines, calls = run_stage(MOVER % "bing" + STILL % "github", monkeypatch)
    assert ok, lines
    assert any(l.startswith("NOTE A/B mover bing: live-variant for this run") for l in lines)
    assert not any(l.startswith("RED") for l in lines) and calls["replay"] == 4


def test_ab_mover_that_differs_on_replay_is_still_red(monkeypatch):
    ok, lines, _ = run_stage(MOVER % "bing", monkeypatch, frames={"bank230": "aaaa"})
    assert not ok
    assert any("replay recheck frames differ" in l for l in lines)
    assert any(l.startswith("RED A/B mover bing") for l in lines)


def test_ab_mover_with_no_har_is_still_red_with_a_note(monkeypatch):
    ok, lines, _ = run_stage(MOVER % "bing", monkeypatch, har=False)
    assert not ok and any("gave no verdict" in l for l in lines)


def test_ab_movers_past_the_cap_are_judged_live(monkeypatch):
    monkeypatch.setattr(recheck, "MAX_RECHECKS", 1)
    monkeypatch.setattr(recheck.Budget.__init__, "__defaults__", (1,))
    ok, lines, calls = run_stage(MOVER % "bing" + MOVER % "github", monkeypatch)
    assert not ok and calls["replay"] == 4
    assert any("past the stage's 1 replay rechecks" in l for l in lines)
    assert any(l.startswith("RED A/B mover github") for l in lines)


def rs_res():
    base = {"bing": {"url": "https://bing.test/"}, "zillow": {"url": "https://zillow.test/"}, "x": {}}
    res = {"green": False, "lost": ["bing:readable", "bing:app-budget:loads", "zillow:cut", "x:loads"], "notes": [], "rows": []}
    return base, res


def test_rs_pair_recheck_drops_a_live_variant_sites_losses():
    base, res = rs_res()
    kinds = {"bing": recheck.LIVE_VARIANT, "zillow": recheck.DIFFER}
    seen = []
    res = rs_pair.apply_recheck(res, base, lambda sid, url: (seen.append(sid), (kinds[sid], "line"))[1])
    assert seen == ["bing", "zillow"]
    assert res["lost"] == ["zillow:cut", "x:loads"] and not res["green"]
    assert any("live-variant (replay identical), not lost" in n for n in res["notes"])
    assert any("x: no URL" in n for n in res["notes"])


def test_rs_pair_recheck_turns_green_and_respects_the_cap():
    base, res = rs_res()
    res["lost"] = ["bing:readable", "zillow:cut"]
    res = rs_pair.apply_recheck(res, base, lambda sid, url: (recheck.LIVE_VARIANT, "line"), cap=1)
    assert res["lost"] == ["zillow:cut"]
    assert any("zillow: past the 1 replay rechecks" in n for n in res["notes"])
    res["lost"] = []
    assert rs_pair.apply_recheck(res, base, lambda s, u: (recheck.LIVE_VARIANT, ""))["green"]


if __name__ == "__main__":
    import pytest
    sys.exit(pytest.main([__file__, "-q"]))
