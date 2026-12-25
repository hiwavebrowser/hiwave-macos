"""TREND check (tools/stress/trend.py): single dips never fire; runs of declines and a falling rolling median do.
Run by the gate's stresspy stage and CI script-guards (scripts/tests/test_stress_tool.py)."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import trend  # noqa: E402


def series(tmp_path, values, suite="census2x", lower=False):
    p = tmp_path / "s.jsonl"
    for i, v in enumerate(values):
        trend.append(p, {"landing": "L%d" % i, "suite": suite, "value": v, "lower_is_better": lower})
    return p


def trends(lines):
    return [l for l in lines if l.startswith("TREND")]


def test_the_owners_example_single_dip_never_fires(tmp_path):
    p = series(tmp_path, [54305, 54290, 54320, 54305, 53500])
    out = trend.check(p, {}, None)
    assert trends(out) == []
    assert any("report-only" in l and "53500" in l for l in out)


def test_a_dip_that_recovers_never_fires(tmp_path):
    p = series(tmp_path, [100, 100.2, 99.9, 97.0, 100.1, 100.0, 99.8, 100.2, 100.1, 100.0])
    assert trends(trend.check(p, {}, None)) == []


def test_four_declines_past_twice_the_noise_fire_run_with_the_range(tmp_path):
    p = series(tmp_path, [100, 100.1, 99.0, 98.2, 97.5, 96.6])
    t = trends(trend.check(p, {}, None))
    assert len(t) == 1 and "4 landings in a row" in t[0]
    assert "L1 (last good)" in t[0] and "landings L2..L5" in t[0]


def test_four_small_declines_inside_the_noise_do_not_fire(tmp_path):
    p = series(tmp_path, [100, 99.9, 99.7, 99.5, 99.3])   # -0.7% over the run, noise 1.5%
    assert trends(trend.check(p, {}, None)) == []


def test_a_falling_rolling_median_fires_slope(tmp_path):
    vals = [100, 101, 99.5, 100.5, 100, 97, 97.5, 96.5, 97.2, 96.8]   # newer half ~3.2% lower, not monotonic
    t = trends(trend.check(series(tmp_path, vals), {}, None))
    assert len(t) == 1 and t[0].startswith("TREND census2x: rolling median") and "L0..L9" in t[0]


def test_lower_is_better_times_rise_is_worse(tmp_path):
    p = series(tmp_path, [100, 101, 103, 105, 107], suite="frame_ms", lower=True)
    assert len(trends(trend.check(p, {"frame_ms": 1.0}, None))) == 1
    p2 = series(tmp_path / "b", [107, 105, 103, 101, 100], suite="frame_ms", lower=True)
    assert trends(trend.check(p2, {"frame_ms": 1.0}, None)) == []


def test_state_reports_a_range_once_and_again_when_it_grows(tmp_path):
    p = series(tmp_path, [100, 100.1, 99.0, 98.2, 97.5, 96.6])
    st = tmp_path / "state.json"
    assert len(trends(trend.check(p, {}, st))) == 1
    assert trends(trend.check(p, {}, st)) == []
    trend.append(p, {"landing": "L6", "suite": "census2x", "value": 95.9, "lower_is_better": False})
    assert len(trends(trend.check(p, {}, st))) == 1


def test_add_record_reads_run_py_and_census2x_and_skips_failed_runs(tmp_path):
    s = tmp_path / "s.jsonl"
    r1 = tmp_path / "r1.json"
    r1.write_text(json.dumps({"suite": "speedometer", "status": "ok", "score": 12.5}))
    r2 = tmp_path / "r2.json"
    r2.write_text(json.dumps({"summary": {"score": 25.3, "status": "ok"}, "census2x": {}}))
    r3 = tmp_path / "r3.json"
    r3.write_text(json.dumps({"suite": "jetstream", "status": "exited", "score": None}))
    for r in (r1, r2, r3):
        assert trend.main(["add-record", str(s), str(r), "--landing", "abc"]) == 0
    rows = trend.load(s)
    assert [(r["suite"], r["value"]) for r in rows] == [("speedometer", 12.5), ("census2x", 25.3)]


def test_check_always_exits_zero(tmp_path, capsys):
    p = series(tmp_path, [100, 99, 98, 97, 96, 95])
    assert trend.main(["check", str(p)]) == 0
    assert "TREND" in capsys.readouterr().out


def test_runs_on_one_landing_are_one_point_their_median(tmp_path):
    p = tmp_path / "s.jsonl"
    for lid, vals in (("A", [10.0, 10.2, 9.9]), ("B", [10.1, 9.0, 10.0])):
        for v in vals:
            trend.append(p, {"landing": lid, "suite": "speedometer", "value": v, "lower_is_better": False})
    out = trend.check(p, {}, None)
    assert out == ["speedometer: B 10 (+0.00% vs A) (report-only)"]


def framed(landing, value, viewport):
    size = {"box": [900, 600], "viewport": viewport, "canvas": None}
    wrong = None if viewport == [900, 600] else "frame %dx%d, not 900x600: Suits" % tuple(viewport)
    return {"suite": "motionmark", "status": "ok", "score": value, "frame_sizes": {"Suits": size}, "not_comparable": wrong}


def test_a_motionmark_series_starts_again_where_its_frame_changes_size(tmp_path):
    old = [630, 628, 631, 629, 630]             # from before the runner read the size
    new = [512, 511, 513, 512, 512]
    p = series(tmp_path, old + new, suite="motionmark")
    assert trends(trend.check(p, {}, None)), "without the size this is a fall"
    p.unlink()
    p = series(tmp_path, old, suite="motionmark")
    for i, v in enumerate(new):
        rec = tmp_path / "r.json"
        rec.write_text(json.dumps(framed("N%d" % i, v, [900, 600])))
        assert trend.main(["add-record", str(p), str(rec), "--landing", "N%d" % i]) == 0
    out = trend.check(p, {}, None)
    assert trends(out) == []
    assert "motionmark: frame 900x600 since N0 (not read before): earlier rows are not compared" in out


def test_the_other_suites_trends_go_on_where_the_reading_of_sizes_begins(tmp_path):
    p, rec = tmp_path / "s.jsonl", tmp_path / "r.json"
    for i, v in enumerate([10, 10, 10, 10, 10, 10, 9.5, 9, 8.5, 8]):
        sizes = {"TodoMVC": {"box": [800, 600], "viewport": [800, 600], "canvas": None}} if i >= 7 else {}
        rec.write_text(json.dumps({"suite": "speedometer", "status": "ok", "score": v, "frame_sizes": sizes}))
        assert trend.main(["add-record", str(p), str(rec), "--landing", "L%d" % i]) == 0
    out = trend.check(p, {}, None)
    assert len(trends(out)) == 2 and not any("frame" in l for l in out), out


def test_a_score_from_another_frame_size_is_not_added(tmp_path, capsys):
    rec, p = tmp_path / "r.json", tmp_path / "s.jsonl"
    rec.write_text(json.dumps(framed("L1", 630, [300, 150])))
    assert trend.main(["add-record", str(p), str(rec), "--landing", "L1"]) == 0
    assert not p.exists() and "not comparable: frame 300x150, not 900x600" in capsys.readouterr().out
