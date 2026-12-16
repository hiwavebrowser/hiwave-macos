"""periodic_check.py: the nightly's missing-number alarm (run by the gate's stresspy stage and CI's
test_stress_tool.py). The JetStream head arm went days with no score and nothing said so."""

import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import periodic_check as pc  # noqa: E402


def slot_with(tmp_path, runs, summary="PERIODIC 2026-12-15-02 develop abc: ..."):
    """runs: [(label, status, score)]; each gets an .out file and a stress record (score None: no record when
    status is None)."""
    s = tmp_path / "2026-12-15-02"
    (s / "stress").mkdir(parents=True)
    for i, (label, status, score) in enumerate(runs):
        (s / ("%s-%06d.out" % (label, 20000 + i))).write_text("")
        if status is not None:
            rec = {"label": label, "status": status, "score": score, "suite": "x"}
            (s / "stress" / ("x_hiwave-headless_%s_%d.json" % (label, i))).write_text(json.dumps(rec))
    (s / "summary.txt").write_text(summary + "\n")
    return s


GOOD_COMPARE = [("per-mm-base", "ok", 290.0), ("per-mm-head", "ok", 291.0), ("per-js-head", "ok", 150.0)]
GOOD_NIGHTLY = GOOD_COMPARE + [("nightly-sp", "ok", 1.88), ("nightly-sp-ctl", "ok", 1.88), ("nightly-mm-headed", "ok", 289.0)]


def test_all_scored_is_quiet(tmp_path):
    s = slot_with(tmp_path, GOOD_NIGHTLY)
    assert pc.check(s, "nightly", "compare") == []
    assert pc.main([str(s), "nightly", "compare"]) == 0
    assert not (s / "alarm.txt").exists()
    assert not (s / "summary.txt").read_text().startswith(pc.PREFIX)


def test_jetstream_exited_with_no_score_alarms(tmp_path):
    runs = [r for r in GOOD_NIGHTLY if r[0] != "per-js-head"] + [("per-js-head", "exited", None)]
    s = slot_with(tmp_path, runs)
    missing = pc.check(s, "nightly", "compare")
    assert len(missing) == 1 and missing[0].startswith("per-js-head (exited, score None")
    assert pc.main([str(s), "nightly", "compare"]) == 1
    text = (s / "summary.txt").read_text()
    assert text.startswith(pc.PREFIX + "per-js-head") and "PERIODIC 2026-12-15-02" in text
    # Run again: the prefix is not stacked.
    pc.main([str(s), "nightly", "compare"])
    assert (s / "summary.txt").read_text().count(pc.PREFIX) == 1


def test_a_required_arm_that_never_started_alarms(tmp_path):
    s = slot_with(tmp_path, [r for r in GOOD_COMPARE if r[0] != "per-js-head"])
    assert pc.check(s, "periodic", "compare") == ["per-js-head (never started)"]


def test_started_arm_without_record_names_contaminated(tmp_path):
    s = slot_with(tmp_path, GOOD_COMPARE + [("per-js-ctl", None, None)])
    (s / "contaminated").mkdir()
    (s / "contaminated" / "jetstream_hiwave-headless_per-js-ctl_1.json").write_text("{}")
    assert pc.check(s, "periodic", "compare") == ["per-js-ctl (started, no record; 1 set aside as contaminated)"]


def test_zero_or_missing_score_is_not_a_score(tmp_path):
    s = slot_with(tmp_path, [("per-mm-head", "ok", 0), ("per-js-head", "ok", None)])
    assert [m.split(" ")[0] for m in pc.check(s, "periodic", "baseline")] == ["per-js-head", "per-mm-head"]


def test_one_scored_retry_is_enough(tmp_path):
    s = slot_with(tmp_path, GOOD_COMPARE + [("per-js-head", "exited", None)])
    assert pc.check(s, "periodic", "compare") == []


def test_nightly_requires_its_own_arms_and_unmoved_requires_none(tmp_path):
    s = slot_with(tmp_path, [])
    assert pc.check(s, "periodic", "unmoved") == []
    assert [m.split(" ")[0] for m in pc.check(s, "nightly", "unmoved")] == ["nightly-mm-headed", "nightly-sp"]


def test_missing_summary_gets_one(tmp_path):
    s = slot_with(tmp_path, [])
    (s / "summary.txt").unlink()
    assert pc.main([str(s), "nightly", "unmoved"]) == 1
    assert (s / "summary.txt").read_text().startswith(pc.PREFIX)


def test_a_missing_slot_directory_alarms_instead_of_crashing(tmp_path):
    slot = tmp_path / "never-made"
    assert pc.main([str(slot), "periodic", "unmoved"]) == 1
    alarm = (slot / "alarm.txt").read_text()
    assert alarm.startswith(pc.PREFIX + "slot directory missing"), alarm
    assert (slot / "summary.txt").read_text().startswith(pc.PREFIX)
