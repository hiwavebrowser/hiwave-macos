"""Paired comparison (perf-measurement track, Step 4): base and candidate interleaved in one session, judged on the
per-round paired difference against a base-vs-base control's ranges, not on two medians and a 3% floor."""
import json
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))

import paired  # noqa: E402
import report  # noqa: E402


HW = "a1b2c3d4e5f60718"


def rec(tmp, label, rnd, score, subs, suite="speedometer", status="ok", load=1.0, cpus=18, hw=HW, os_="27.2.0",
        binary="b" * 40, name=None):
    host = {"cpus": cpus, "machine": "arm64", "os": os_}
    if hw is not None:
        host["hw_id"] = hw
    r = {"schema": 1, "suite": suite, "engine": "hiwave-headless", "label": label, "status": status, "score": score,
         "partial": False, "binary_sha1": binary, "suite_sha": "0" * 40, "wall_s": 220.0, "round": rnd,
         "load_avg_before": [load, 1.0, 1.0], "sub_scores": subs, "live_turn_budget_ms": None,
         "started": "2026-12-02T22:%02d:00-05:00" % (rnd * 4 + (label == "cand")), "host": host}
    (tmp / (name or "%s_hiwave-headless_%s_r%02d.json" % (suite, label, rnd))).write_text(json.dumps(r))


def session(tmp, base, cand, a="base", b="cand"):
    """base / cand: lists of (score, {workload: ms}) per round, round 1 first."""
    for i, ((sb, wb), (sc, wc)) in enumerate(zip(base, cand), 1):
        rec(tmp, a, i, sb, wb)
        rec(tmp, b, i, sc, wc)


def run_report(*args):
    p = subprocess.run([sys.executable, str(HERE / "report.py"), *map(str, args)], capture_output=True, text=True)
    return p.returncode, p.stdout, p.stderr


def make_control(tmp, out):
    """A base-vs-base control: the same binary twice; score within +-0.5%, Vue within +-1.5%, Angular within +-6%."""
    d = tmp / "ctl"
    d.mkdir()
    base = [(1.50, {"Vue": 236.0, "Angular": 710.0})] * 4
    cand = [(1.5075, {"Vue": 239.5, "Angular": 752.0}), (1.4925, {"Vue": 232.5, "Angular": 668.0}),
            (1.50, {"Vue": 236.0, "Angular": 710.0}), (1.503, {"Vue": 237.0, "Angular": 700.0})]
    session(d, base, cand, "ctlA", "ctlB")
    rc, so, se = run_report("--make-control", "ctlA", "ctlB", "--control-out", out, "--host-name", "testhost", d)
    assert rc == 0, se
    return json.loads(pathlib.Path(out).read_text())


def test_the_arms_alternate_each_round_so_order_cannot_pose_as_a_change():
    assert paired.plan(3) == [(1, "base"), (1, "cand"), (2, "cand"), (2, "base"), (3, "base"), (3, "cand")]


def test_runs_pair_by_their_round_not_by_file_or_start_order(tmp_path):
    rec(tmp_path, "base", 2, 1.00, {})
    rec(tmp_path, "cand", 1, 1.10, {})
    rec(tmp_path, "base", 1, 1.00, {})
    rec(tmp_path, "cand", 2, 0.90, {})
    runs = report.load([str(tmp_path)], partial=False)
    pairs, dropped = report.pair_up([r for r in runs if r["label"] == "base"], [r for r in runs if r["label"] == "cand"])
    assert [(a["round"], b["round"]) for a, b in pairs] == [(1, 1), (2, 2)]
    assert sorted(round(x, 1) for x in report.paired_pct(pairs, None)) == [-10.0, 10.0]
    assert dropped == []


def test_a_round_missing_an_arm_is_left_out_and_named(tmp_path):
    session(tmp_path, [(1.0, {})] * 3, [(1.0, {})] * 3)
    (tmp_path / "speedometer_hiwave-headless_cand_r02.json").unlink()
    rc, so, _ = run_report("--paired", "base", "cand", tmp_path)
    assert "round 2" in so and "left out" in so


def test_the_control_holds_each_items_range_of_paired_differences(tmp_path):
    c = make_control(tmp_path, tmp_path / "control.json")
    assert c["pairs"] == 4 and c["suite"] == "speedometer" and c["host_name"] == "testhost"
    assert c["host"] == {"cpus": 18, "machine": "arm64", "os": "27.2.0", "hw_id": HW}
    assert round(c["items"]["score"]["min"], 2) == -0.50 and round(c["items"]["score"]["max"], 2) == 0.50
    assert round(c["items"]["Angular"]["max"], 1) == 5.9 and round(c["items"]["Vue"]["min"], 1) == -1.5


def verdict(tmp_path, cand_score, vue, angular, control=True, floor=None):
    ctl = tmp_path / "control.json"
    if control:
        make_control(tmp_path, ctl)
    d = tmp_path / "batch"
    d.mkdir()
    session(d, [(1.50, {"Vue": 236.0, "Angular": 710.0})] * 5, [(cand_score, {"Vue": vue, "Angular": angular})] * 5)
    args = ["--paired", "base", "cand", "--json", d] + (["--control", ctl] if control else []) + (["--floor", floor] if floor else [])
    rc, so, se = run_report(*args)
    rows = json.loads(so)
    return rc, rows[0]


def test_a_workload_inside_the_controls_range_is_not_a_mover(tmp_path):
    rc, row = verdict(tmp_path, 1.50, 239.0, 740.0)   # Vue +1.3% (control +-1.5%), Angular +4.2% (control +-5.9%)
    assert row["movers"] == [] and rc == 0


def test_a_workload_outside_the_controls_range_is_a_mover(tmp_path):
    rc, row = verdict(tmp_path, 1.50, 241.0, 740.0)   # Vue +2.1%: outside +-1.5%
    assert [m["item"] for m in row["movers"]] == ["Vue"]
    assert row["movers"][0]["control"] == [-1.48, 1.48] or abs(row["movers"][0]["control"][1] - 1.48) < 0.01


def test_the_score_floor_is_one_percent(tmp_path):
    rc, row = verdict(tmp_path, 1.482, 236.0, 710.0)   # -1.2%
    assert row["verdict"] == "REGRESSION" and rc == 1 and row["threshold_pct"] == 1.0


def test_a_score_drop_inside_the_floor_is_noise(tmp_path):
    rc, row = verdict(tmp_path, 1.488, 236.0, 710.0)   # -0.8%
    assert row["verdict"] == "within noise" and rc == 0


def test_the_floor_widens_to_the_controls_own_score_range(tmp_path):
    rc, row = verdict(tmp_path, 1.482, 236.0, 710.0, floor="0.3")   # control score range +-0.5% beats a 0.3% floor
    assert row["threshold_pct"] == 0.5 and row["verdict"] == "REGRESSION"


def test_without_a_control_no_workload_is_called_a_mover(tmp_path):
    rc, row = verdict(tmp_path, 1.50, 260.0, 710.0, control=False)
    assert row["movers"] == [] and row["mover_rule"].startswith("no control")


def test_a_control_from_another_machine_is_refused(tmp_path):
    ctl = tmp_path / "control.json"
    make_control(tmp_path, ctl)
    d = tmp_path / "batch"
    d.mkdir()
    for i in (1, 2, 3):
        rec(d, "base", i, 1.5, {"Vue": 236.0}, hw="ffffffffffffffff")   # the same model, another machine
        rec(d, "cand", i, 1.5, {"Vue": 236.0}, hw="ffffffffffffffff")
    rc, so, se = run_report("--paired", "base", "cand", "--control", ctl, d)
    assert rc == 1 and "another machine" in (so + se)


def batch_of(tmp_path, n=3, **kw):
    d = tmp_path / "batch"
    d.mkdir()
    for i in range(1, n + 1):
        rec(d, "base", i, 1.5, {"Vue": 236.0}, **kw)
        rec(d, "cand", i, 1.5, {"Vue": 236.0}, **kw)
    return d


def test_an_os_update_since_the_control_is_a_warning_not_a_refusal(tmp_path):
    ctl = tmp_path / "control.json"
    make_control(tmp_path, ctl)
    rc, so, _ = run_report("--paired", "base", "cand", "--control", ctl, "--json", batch_of(tmp_path, os_="27.3.0"))
    row = json.loads(so)[0]
    assert row["verdict"] == "within noise" and rc == 0
    assert any("27.2.0" in w and "27.3.0" in w for w in row["warnings"])


def test_records_without_a_hardware_id_match_on_the_model_only_and_say_so(tmp_path):
    ctl = tmp_path / "control.json"
    make_control(tmp_path, ctl)
    rc, so, _ = run_report("--paired", "base", "cand", "--control", ctl, "--json", batch_of(tmp_path, hw=None))
    row = json.loads(so)[0]
    assert row["verdict"] == "within noise" and any("hardware id" in w for w in row["warnings"])


def test_a_repeated_round_under_one_label_is_refused_not_overwritten(tmp_path):
    d = batch_of(tmp_path)
    rec(d, "base", 2, 1.4, {"Vue": 236.0}, name="speedometer_hiwave-headless_base_r02_again.json")
    rc, so, se = run_report("--paired", "base", "cand", d)
    assert rc == 1 and "round 2" in (so + se) and "twice" in (so + se)
    rc, so, se = run_report("--make-control", "base", "cand", d)
    assert rc != 0 and "twice" in (so + se)


def test_an_arm_run_with_two_binaries_is_refused(tmp_path):
    d = batch_of(tmp_path)
    rec(d, "cand", 3, 1.5, {"Vue": 236.0}, binary="c" * 40)
    rc, so, se = run_report("--paired", "base", "cand", d)
    assert rc == 1 and "binaries" in (so + se)


def test_each_session_gets_its_own_labels_by_default():
    a, b = paired.default_labels("20261203-001500")
    assert (a, b) == ("base-20261203-001500", "cand-20261203-001500")
    assert paired.default_labels(None)[0] != "base"


RAW = "12345678-ABCD-4EF0-9123-456789ABCDEF"


def test_the_host_id_is_a_keyed_hash_with_a_private_salt(monkeypatch, tmp_path):
    import run
    salt = tmp_path / "cfg" / "hwid-salt"
    monkeypatch.setattr(run, "HWID_SALT_FILE", salt)
    monkeypatch.setattr(run, "raw_hardware_id", lambda: RAW)
    h = run.host_info()
    assert len(h["hw_id"]) == 16 and set(h) >= {"cpus", "machine", "os", "hw_id"}
    # the salt is made once, readable only by its owner, and the same machine keeps its id
    assert salt.exists() and (salt.stat().st_mode & 0o777) == 0o600
    assert run.host_info()["hw_id"] == h["hw_id"]
    # an unkeyed hash of the platform id (what anyone holding the id could compute) is not the id
    import hashlib
    assert h["hw_id"] not in (hashlib.sha256(RAW.encode()).hexdigest()[:16],
                              hashlib.sha256(("hiwave-stress:" + RAW).encode()).hexdigest()[:16])
    # another salt (another machine's, or a stranger's guess) gives another id
    monkeypatch.setattr(run, "HWID_SALT_FILE", tmp_path / "other" / "hwid-salt")
    assert run.host_info()["hw_id"] != h["hw_id"]


def test_the_raw_platform_id_never_appears_in_a_record(monkeypatch, tmp_path):
    import run
    monkeypatch.setattr(run, "HWID_SALT_FILE", tmp_path / "hwid-salt")
    monkeypatch.setattr(run, "raw_hardware_id", lambda: RAW)
    text = json.dumps({"host": run.host_info()})
    for form in (RAW, RAW.lower(), RAW.replace("-", ""), RAW.replace("-", "").lower()):
        assert form not in text


def test_the_salt_made_on_first_use_is_complete_even_when_runs_race(monkeypatch, tmp_path):
    import threading
    import run
    salt = tmp_path / "race" / "hwid-salt"
    monkeypatch.setattr(run, "HWID_SALT_FILE", salt)
    got, threads = [], []
    for _ in range(12):
        t = threading.Thread(target=lambda: got.append(run.hwid_salt()))
        threads.append(t)
        t.start()
    for t in threads:
        t.join()
    assert len(set(got)) == 1 and len(got[0]) == 64 and int(got[0], 16) >= 0
    assert sorted(p.name for p in salt.parent.iterdir()) == ["hwid-salt"]   # no temp file left behind


def test_an_empty_or_partial_salt_is_never_used(monkeypatch, tmp_path):
    import os
    import run
    salt = tmp_path / "hwid-salt"
    monkeypatch.setattr(run, "HWID_SALT_FILE", salt)
    monkeypatch.setattr(run, "raw_hardware_id", lambda: RAW)
    for content in ("", "abc123\n"):
        salt.write_text(content)
        os.chmod(salt, 0o600)
        h = run.host_info()
        assert h["hw_id"] is None and "salt" in h["hw_id_problem"]


def test_a_salt_file_others_can_read_is_not_used(monkeypatch, tmp_path):
    import os
    import run
    salt = tmp_path / "hwid-salt"
    monkeypatch.setattr(run, "HWID_SALT_FILE", salt)
    monkeypatch.setattr(run, "raw_hardware_id", lambda: RAW)
    run.host_info()
    os.chmod(salt, 0o644)
    h = run.host_info()
    assert h["hw_id"] is None and "600" in h["hw_id_problem"]


def test_a_record_without_a_binary_sha1_is_named_not_a_crash(tmp_path):
    d = batch_of(tmp_path)
    rec(d, "cand", 3, 1.5, {"Vue": 236.0}, binary=None)
    rc, so, se = run_report("--paired", "base", "cand", d)
    assert rc == 1 and "binaries" in so and "Traceback" not in se


def test_no_record_or_control_carries_the_home_directory(monkeypatch, tmp_path):
    import os
    import run
    home = str(pathlib.Path.home())
    monkeypatch.setattr(run, "raw_hardware_id", lambda: RAW)
    # a salt problem: the record says what and where in fixed words, never an expanded path
    salt = pathlib.Path(home) / ".config" / "hiwave" / "hwid-salt-test-never-made"
    monkeypatch.setattr(run, "HWID_SALT_FILE", tmp_path / "hwid-salt")
    (tmp_path / "hwid-salt").write_text("x")
    os.chmod(tmp_path / "hwid-salt", 0o644)
    h = run.host_info()
    text = json.dumps(h)
    assert h["hw_id"] is None and h["hw_id_problem"].startswith("salt-mode:")
    assert "~/.config/hiwave/hwid-salt" in text and home not in text and str(tmp_path) not in text
    monkeypatch.setattr(run, "HWID_SALT_FILE", salt.parent / "no-such-dir" / "x" / "hwid-salt")
    monkeypatch.setattr(run.tempfile, "mkstemp", lambda **kw: (_ for _ in ()).throw(PermissionError(13, "denied", home)))
    h = run.host_info()
    assert h["hw_id"] is None and h["hw_id_problem"].startswith("salt-io:") and home not in json.dumps(h)


def test_a_control_is_not_made_from_runs_without_a_good_hw_id(tmp_path):
    d = tmp_path / "ctl"
    d.mkdir()
    for i in (1, 2, 3):
        rec(d, "ctlA", i, 1.5, {"Vue": 236.0}, hw=None)
        rec(d, "ctlB", i, 1.5, {"Vue": 236.0}, hw=None)
    rc, so, se = run_report("--make-control", "ctlA", "ctlB", "--control-out", tmp_path / "c.json", d)
    assert rc != 0 and not (tmp_path / "c.json").exists() and "hw_id" in se
    # a record with a salt problem is refused even when --hardware-id is given
    p = d / "speedometer_hiwave-headless_ctlA_r01.json"
    r = json.loads(p.read_text())
    r["host"]["hw_id_problem"] = "salt-mode: ~/.config/hiwave/hwid-salt is not mode 600"
    p.write_text(json.dumps(r))
    rc, so, se = run_report("--make-control", "ctlA", "ctlB", "--hardware-id", "0123456789abcdef", "--control-out",
                            tmp_path / "c.json", d)
    assert rc != 0 and not (tmp_path / "c.json").exists()


def test_the_committed_controls_carry_no_home_path():
    home = str(pathlib.Path.home())
    for f in (HERE / "controls").glob("*.json"):
        text = f.read_text()
        assert home not in text and "/Users/" not in text and "/home/" not in text, f.name
        doc = json.loads(text)
        for c in (doc if isinstance(doc, list) else [doc]):
            assert c["host"].get("hw_id") and not c["host"].get("hw_id_problem"), f.name


def test_a_session_from_before_the_clock_fix_still_pairs_and_is_not_mixed_with_one_after(tmp_path):
    # TOPLEVEL-CLOCK-REAL (census2x core): report.py labels a headless record without `timer_horizon_ms`
    # "<label> (pre-fix clock)". A paired session written before the fix (these fixtures' shape: no such field)
    # still pairs by the label it was recorded with; arms from both sides of the fix are not one session.
    # Runs in: python3 -m pytest tools/stress/tests -q (CI: scripts/tests/test_stress_tool.py).
    session(tmp_path, [(1.0, {})] * 3, [(1.02, {})] * 3)
    runs = report.load([str(tmp_path)], partial=False)
    assert {k[2] for k in report.groups(runs)} == {"base (pre-fix clock)", "cand (pre-fix clock)"}
    rc, so, se = run_report("--paired", "base", "cand", "--json", tmp_path)
    row = json.loads(so)[0]
    assert row["pairs"] == 3 and row["mixed"] == [] and row["items"]["score"]["median_pct"] == 2.0, (row, se)
    # One round of the candidate re-run after the fix: refused, not paired across clocks.
    f = tmp_path / "speedometer_hiwave-headless_cand_r02.json"
    r = json.loads(f.read_text())
    r["timer_horizon_ms"] = 0
    f.write_text(json.dumps(r))
    rc, so, _ = run_report("--paired", "base", "cand", "--json", tmp_path)
    row = json.loads(so)[0]
    assert row["verdict"] == "NOT ONE SESSION" and "TOPLEVEL-CLOCK-REAL" in row["mixed"][0], row


def test_a_control_from_the_other_side_of_the_clock_fix_is_named(tmp_path):
    # The committed controls predate `timer_horizon_ms` (no "clock" field: taken as pre-fix). Holding a session
    # taken after the fix to one is allowed, with a warning to remake it; a control made from post-fix runs
    # says "clock": "real". Runs in: python3 -m pytest tools/stress/tests -q.
    ctl = make_control(tmp_path, tmp_path / "control.json")
    assert ctl["clock"] == "pre-fix"
    d = tmp_path / "after"
    d.mkdir()
    session(d, [(1.0, {})] * 3, [(1.0, {})] * 3)
    for f in d.glob("*.json"):
        r = json.loads(f.read_text())
        r["timer_horizon_ms"] = 0
        f.write_text(json.dumps(r))
    rc, so, _ = run_report("--paired", "base", "cand", "--control", tmp_path / "control.json", "--json", d)
    row = json.loads(so)[0]
    assert row["pairs"] == 3 and any("TOPLEVEL-CLOCK-REAL" in w for w in row["warnings"]), row
    rc, so, se = run_report("--make-control", "base", "cand", "--host-name", "testhost", d)
    assert rc == 0 and json.loads(so)["clock"] == "real", se
