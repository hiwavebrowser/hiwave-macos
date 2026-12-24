"""EVERYDAY-TASKS runner: the task list's contract and the table. No browser, no network.

Run by the script guards through scripts/tests/test_everyday_tasks.py (CI's python3 loop and pytest,
the gate's scripts stage), and by `python3 tools/everyday_tasks/test_run.py`.
"""
import json
import sys
import tempfile
import unittest.mock as mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import run  # noqa: E402


def test_the_task_list_covers_all_20_board_sites_and_validates():
    tasks = run.load_tasks()
    assert run.validate(tasks, run.board_urls()) == []
    board20 = [s["id"] for s in json.loads(run.SITES.read_text())["sites"]][:20]
    assert {t["site"] for t in tasks} == set(board20)
    assert len(tasks) == 30
    # Video play is a counted expected fail (D3), never dropped.
    assert [t["id"] for t in tasks if t.get("expected_fail")] == ["youtube-play"]


def test_a_task_that_starts_off_its_board_url_or_has_no_check_is_refused():
    urls = {"s": "https://s.test/"}
    ok = {"id": "a", "site": "s", "steps": [], "check": "true"}
    assert run.validate([ok], urls) == []
    assert "board URL" in run.validate([dict(ok, url="https://s.test/elsewhere")], urls)[0]
    assert "board list" in run.validate([dict(ok, site="t")], urls)[0]
    assert "no pass check" in run.validate([dict(ok, check="")], urls)[0]
    assert "duplicate" in run.validate([ok, ok], urls)[0]


def test_in_site_tasks_are_not_run_until_d1_and_w_only_tasks_are_not_replayed():
    tasks = [{"id": "home", "legs": "RW"}, {"id": "deep", "legs": "RW", "in_site": True}, {"id": "tab", "legs": "W"}]
    got = {t["id"]: why for t, why in run.selected(tasks, None, False)}
    assert got == {"home": None, "deep": run.NOT_RUN_D1}
    assert {t["id"]: why for t, why in run.selected(tasks, None, True)} == {"home": None, "deep": None}
    assert [t["id"] for t, _ in run.selected(tasks, "deep", True)] == ["deep"]


def test_both_browsers_get_the_same_check_text_with_the_prelude():
    tasks = run.load_tasks()
    t = next(t for t in tasks if t["id"] == "facebook-login")
    assert t["check"] in t["expr"] and "function __vis" in t["expr"]
    acts = run.hiwave_actions(t)
    assert acts[0] == {"type": "live", "ms": run.SETTLE_MS}
    assert acts[-1]["label"] == "check" and t["expr"] in acts[-1]["text"]
    assert acts[1:-1] == t["steps"]


def test_the_check_value_is_read_from_the_check_step_only():
    res = {"action_results": [{"label": None, "value": 'String("true")'}, {"label": "check", "value": 'String("false")'}]}
    assert run.check_value(res) is False
    assert run.check_value({"action_results": [{"label": "check", "value": 'String("true")'}]}) is True
    assert run.check_value({"action_results": [{"label": "check", "value": 'String("error")'}]}) is None
    assert run.check_value({"status": "crash"}) is None


def test_a_failing_replay_with_misses_is_not_comparable_and_expected_fails_are_labelled():
    note = run.classify({"expected_fail": "media"}, {"pass": False, "misses": 3}, {"pass": True, "misses": 0})
    assert "expected-fail (media)" in note and "HiWave not comparable (3 replay misses)" in note
    assert run.classify({}, {"pass": True, "misses": 9}, {"pass": True}) == ""


def test_a_replay_fail_that_also_failed_live_is_a_fail_not_not_comparable():
    """Misses explain a replay fail only when the same browser passed the task live when it was recorded
    (shopify-menu on the first run failed both ways: a task fail, not a replay artefact)."""
    note = run.classify({}, {"pass": False, "misses": 10, "live": False}, {"pass": True, "misses": 30, "live": True})
    assert "not comparable" not in note
    note = run.classify({}, {"pass": False, "misses": 9, "live": True}, {"pass": True})
    assert "HiWave not comparable (9 replay misses)" in note


def test_the_table_has_a_row_for_every_task_including_not_run():
    results = {"chrome_version": "148.0.7778.216", "tasks": [
        {"id": "a", "hiwave": {"pass": True}, "chrome": {"pass": True}, "note": ""},
        {"id": "b", "hiwave": {"pass": False}, "chrome": {"pass": None, "why": "no recording"}, "note": ""},
        {"id": "c", "not_run": run.NOT_RUN_D1, "hiwave": {}, "chrome": {}},
    ]}
    md = run.table(results)
    assert "Chrome 148.0.7778.216" in md
    assert "HiWave 1/2 pass, Chrome 1/2 pass; 1 not run." in md
    assert "| a | pass | pass | n/a (W leg) | n/a (W leg) |" in md and "| b | FAIL | no result |" in md
    results["tasks"][0]["hiwave"]["scroll"] = {"dropped": 3, "frames": 120}
    results["tasks"][0]["chrome"]["scroll"] = {"dropped": 0, "frames": 118}
    results["frame_log_cost"] = "none seen (wheel input-to-present p95 31.0 vs 30.5 ms)"
    md = run.table(results)
    assert "| a | pass | pass | n/a (W leg) | 3 of 120 / 0 of 118 |" in md
    assert "Frame log cost (same scroll, log off vs on): none seen" in md
    assert "| c | — | — | — | — | not run (D1) |" in md


def test_recordings_are_zipped_without_cookies_or_authorization():
    """#1950 R2: Playwright's recordHar keeps cookies and auth headers; the archive must not."""
    import gzip
    import tempfile
    entry = {"request": {"method": "POST", "url": "https://s.test/", "headers": [
                 {"name": "Cookie", "value": "sid=1"}, {"name": "Authorization", "value": "Bearer x"},
                 {"name": "Accept", "value": "*/*"}], "cookies": [{"name": "sid"}],
                 "postData": {"mimeType": "text/plain", "text": "secret"}},
             "response": {"status": 200, "headers": [{"name": "Set-Cookie", "value": "sid=2"},
                 {"name": "Content-Type", "value": "text/html"}], "cookies": [{"name": "sid"}],
                 "content": {"mimeType": "text/html", "text": "<p>x</p>"}}}
    with tempfile.TemporaryDirectory() as d:
        raw, out = Path(d) / "c.har", Path(d) / "c.har.gz"
        raw.write_text(json.dumps({"log": {"entries": [entry]}}))
        assert run.gz(raw, out) and not raw.exists()
        with gzip.open(out, "rt") as f:
            text = f.read()
        e = json.loads(text)["log"]["entries"][0]
    for secret in ("sid=1", "sid=2", "Bearer", "secret"):
        assert secret not in text, secret
    assert [h["name"] for h in e["response"]["headers"]] == ["Content-Type"]
    assert e["response"]["content"]["text"] == "<p>x</p>"  # bodies stay: replay serves them


def test_the_pacer_keeps_a_gap_between_loads_of_one_host():
    now = [100.0]
    slept = []
    p = run.Pacer(2.0, clock=lambda: now[0], sleep=slept.append)
    p.wait("https://a.test/x")
    p.mark("https://a.test/x")
    now[0] += 0.5
    p.wait("https://a.test/y")
    p.wait("https://b.test/")
    assert slept == [1.5]


def _touched(*a, **k):
    raise AssertionError("the steps ran against a live site")


def test_record_does_nothing_on_live_sites_without_the_owners_approval():
    with mock.patch.multiple(run, run_chrome=_touched, run_hiwave=_touched):
        assert run.main(["record", "--bin", "x", "--har-root", "/nonexistent"]) == 2


def test_a_replay_with_no_replay_server_never_runs_the_steps():
    import sweep
    server = mock.Mock(proxy=None, **{"miss_count.return_value": 0})
    with tempfile.TemporaryDirectory() as d, mock.patch.object(sweep, "Replay", lambda *a: server), \
            mock.patch.object(run, "run_hiwave", _touched), mock.patch.object(run, "wait_for_load", lambda limit: None):
        h = Path(d) / "hars" / "google-suggest"
        h.mkdir(parents=True)
        (h / "rustkit.har.gz").write_bytes(b"")
        assert run.main(["replay", "--bin", "x", "--har-root", d + "/hars", "--out", d + "/o", "--only", "google-suggest"]) == 0
        row = json.loads((Path(d) / "o/results.json").read_text())["tasks"][0]
    assert row["hiwave"]["pass"] is None and row["hiwave"]["why"] == "no replay server"


if __name__ == "__main__":
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
    print("ok")


def test_a_chrome_replay_that_reached_for_the_network_says_so_in_its_row():
    leak = "stay_offline: the replay reached for the network: UDP to 192.0.2.1:3478"
    assert run.chrome_why({"pass": None, "error": leak}) == leak
    assert run.chrome_why({"pass": None, "error": "TimeoutError: page.goto"}) == "error"
    assert run.chrome_why({"pass": None}) == "check did not run"
    assert run.chrome_why({"pass": False}) is None
