"""CI-OVERLAP-DETECT: a timed run is checked against the CI runners' own job records, not a sample.

The runners write one `_diag/Worker_<YYYYMMDD-HHMMSS>-utc.log` per job: its name is the job's start (UTC, to
the second) and the file's last write its end. A short CI job between two samples of a watcher was missed
twice on 2026-12-17 (a 7 s compile inside a 20 s run). Run by `python3 -m pytest -q tools/stress/tests`
(script guards: scripts/tests/test_stress_tool.py; the Mac gate's stresspy stage).

    python3 -m pytest -q tools/stress/tests/test_ci_windows.py
"""

import datetime
import os
import pathlib
import subprocess
import sys

import pytest

HERE = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))

try:
    import ci_windows  # noqa: E402
except ImportError:  # the red, before the checker exists: each test fails on its own
    ci_windows = None


def job(diag, start, end):
    """A runner's record of one CI job from `start` to `end` (epoch seconds), in a `_diag` folder that has its
    listener log, as a live runner's always does."""
    diag.mkdir(parents=True, exist_ok=True)
    (diag / "Runner_20251217-000000-utc.log").write_text("listener\n")
    name = "Worker_%s-utc.log" % datetime.datetime.fromtimestamp(start, datetime.timezone.utc).strftime("%Y%m%d-%H%M%S")
    path = diag / name
    path.write_text("[job]\n")
    os.utime(path, (end, end))
    return path


T0 = 1_766_000_000  # a whole second, as the runners' names are


def test_a_seven_second_ci_job_inside_a_twenty_second_run_is_flagged(tmp_path):
    diag = tmp_path / "actions-runner-3" / "_diag"
    job(diag, T0 + 3, T0 + 10)
    hits = ci_windows.overlapping([str(diag)], T0, T0 + 20)
    assert len(hits) == 1, hits
    assert hits[0]["runner"] == "actions-runner-3" and hits[0]["start"] == T0 + 3 and hits[0]["end"] == T0 + 10, hits


def test_jobs_wholly_before_or_after_the_run_are_not_flagged_and_edges_are(tmp_path):
    diag = tmp_path / "actions-runner-2" / "_diag"
    job(diag, T0 - 60, T0 - 5)    # ended before the run began
    job(diag, T0 + 25, T0 + 40)   # began after it ended
    assert ci_windows.overlapping([str(diag)], T0, T0 + 20) == []
    job(diag, T0 - 30, T0)        # ends the second the run begins (names and mtimes are whole seconds)
    job(diag, T0 + 20, T0 + 50)   # begins the second it ends
    job(diag, T0 - 100, T0 + 100)  # spans the whole run
    assert len(ci_windows.overlapping([str(diag)], T0, T0 + 20)) == 3


def test_several_runners_are_read_and_other_files_are_ignored(tmp_path):
    for n in (2, 3, 4):
        job(tmp_path / ("actions-runner-%d" % n) / "_diag", T0 + n, T0 + n + 2)
    (tmp_path / "actions-runner-2" / "_diag" / "Runner_20251217-000000-utc.log").write_text("listener, not a job")
    (tmp_path / "actions-runner-2" / "_diag" / "Worker_garbled.log").write_text("x")
    hits = ci_windows.overlapping([str(tmp_path / "actions-runner-*" / "_diag")], T0, T0 + 20)
    assert sorted(h["runner"] for h in hits) == ["actions-runner-2", "actions-runner-3", "actions-runner-4"], hits


def test_unreadable_or_unset_runner_records_are_an_error_not_a_clean_run(tmp_path, monkeypatch):
    # "No CI seen" must mean the records were read, never that there were none to read.
    monkeypatch.delenv(ci_windows.ENV, raising=False)
    try:
        ci_windows.overlapping(None, T0, T0 + 20)
        raise AssertionError("no runner records configured, yet no error")
    except ci_windows.NotChecked as e:
        assert ci_windows.ENV in str(e)
    try:
        ci_windows.overlapping([str(tmp_path / "nowhere" / "_diag")], T0, T0 + 20)
        raise AssertionError("a missing records folder passed as clean")
    except ci_windows.NotChecked:
        pass


def test_the_command_line_exits_1_on_an_overlap_0_on_none_and_2_when_it_cannot_tell(tmp_path):
    diag = tmp_path / "actions-runner-3" / "_diag"
    job(diag, T0 + 3, T0 + 3 + ci_windows.MIN_OVERLAP_S)
    cli = [sys.executable, str(HERE / "ci_windows.py")]
    env = dict(os.environ, **{ci_windows.ENV: str(diag)})
    hit = subprocess.run(cli + ["--from", str(T0), "--to", str(T0 + 60)], env=env, capture_output=True, text=True)
    assert hit.returncode == 1 and "actions-runner-3" in hit.stdout, (hit.returncode, hit.stdout, hit.stderr)
    clean = subprocess.run(cli + ["--from", str(T0 + 90), "--to", str(T0 + 150)], env=env, capture_output=True, text=True)
    assert clean.returncode == 0 and clean.stdout == "", (clean.returncode, clean.stdout, clean.stderr)
    env.pop(ci_windows.ENV)
    blind = subprocess.run(cli + ["--from", str(T0), "--to", str(T0 + 20)], env=env, capture_output=True, text=True)
    assert blind.returncode == 2, (blind.returncode, blind.stdout, blind.stderr)


# run.py: every run's record says whether a CI job ran beside it (`ci_overlap`: the jobs, [] for none, None when the
# runners' records could not be read), and report.py keeps such a run's record but not its score.
import json  # noqa: E402

import run  # noqa: E402


def test_a_run_record_lists_the_ci_jobs_that_overlapped_it(tmp_path, monkeypatch):
    diag = tmp_path / "actions-runner-3" / "_diag"
    job(diag, T0 + 3, T0 + 10)
    monkeypatch.setenv(ci_windows.ENV, str(diag))
    hits = run.ci_overlap(T0, T0 + 20)
    assert [h["runner"] for h in hits] == ["actions-runner-3"], hits
    assert run.ci_overlap(T0 + 30, T0 + 50) == []
    monkeypatch.delenv(ci_windows.ENV)
    assert run.ci_overlap(T0, T0 + 20) is None


def test_report_discards_a_run_a_ci_job_overlapped(tmp_path):
    def rec(label, n, overlap):
        r = {"schema": 1, "suite": "speedometer", "engine": "chrome", "label": label, "status": "ok", "score": 60.0 - 10 * n,
             "partial": False, "binary_sha1": label * 5, "suite_sha": "0" * 40, "wall_s": 20.0,
             "load_avg_before": [1.0, 1.0, 1.0], "sub_scores": {}, "live_turn_budget_ms": None, "ci_overlap": overlap}
        (tmp_path / ("speedometer_%s_%d.json" % (label, n))).write_text(json.dumps(r))
    rec("base", 0, [])
    rec("cand", 0, [])
    rec("cand", 1, [{"runner": "actions-runner-3", "start": T0 + 3, "end": T0 + 10}])  # CI beside it: discarded
    p = subprocess.run([sys.executable, str(HERE / "report.py"), "--compare", "base", "cand", "--json", str(tmp_path)],
                       capture_output=True, text=True)
    rows = {r["suite"]: r for r in json.loads(p.stdout)}
    cand = rows["speedometer"]["cand"]
    assert p.returncode == 0 and cand["n"] == 1 and cand["discarded"] == 1, rows


def hooked_job(diag, start, hook_end, end, hook="job-started.sh", hook_start=None):
    """A job on a runner with the pre-job hook: the Worker log shows the hook process and when it finished."""
    path = job(diag, start, end)
    hook_start = start + 1 if hook_start is None else hook_start
    stamp = lambda t: datetime.datetime.fromtimestamp(t, datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%SZ")  # noqa: E731
    path.write_text(
        "[%s INFO ProcessInvokerWrapper]   Arguments: '-e /x/%s'\n" % (stamp(hook_start), hook)
        + "[%s INFO ProcessInvokerWrapper] Process started with process id 4242, waiting for process exit.\n" % stamp(hook_start)
        + "[%s INFO ProcessInvokerWrapper] Finished process 4242 with exit code 0, and elapsed time 00:00:05.07.\n" % stamp(hook_end)
        + "[%s INFO Worker] Job completed.\n" % stamp(end))
    os.utime(path, (end, end))
    return path


def test_a_job_held_by_the_pre_job_hook_through_the_whole_run_did_not_run_beside_it(tmp_path):
    # The hook (job-started.sh) holds a job while gate.busy is up: while it holds, the job does nothing. A job that
    # arrived, set up and reached its hook before the run, and was let go after it, did not run beside it.
    diag = tmp_path / "actions-runner" / "_diag"
    hooked_job(diag, T0 - 10, T0 + 23, T0 + 150, hook_start=T0 - 6)
    assert ci_windows.overlapping([str(diag)], T0, T0 + 20) == []
    # A hook that let the job go mid-run (its 45 min cap) is a job beside the run, from the release on.
    hooked_job(diag, T0 - 40, T0 + 12, T0 + 40, hook_start=T0 - 36)
    hits = ci_windows.overlapping([str(diag)], T0, T0 + 20)
    assert len(hits) == 1 and hits[0]["start"] == T0 + 12 and hits[0]["spans"] == [[T0 + 12, T0 + 40]], hits


def test_a_held_job_s_setup_before_its_hook_inside_the_run_is_a_hit(tmp_path):
    # R1 on #2002 (6393190309): the runner downloads and unpacks the job's actions (JobExtension InitializeJob,
    # PrepareActionsAsync) before it starts the pre-job hook. That setup is real work beside the run even when the
    # hook then holds the job past the run's end: [arrival, hook start] always counts.
    diag = tmp_path / "actions-runner" / "_diag"
    hooked_job(diag, T0 + 12, T0 + 30, T0 + 150, hook_start=T0 + 16)
    hits = ci_windows.overlapping([str(diag)], T0, T0 + 20)
    assert len(hits) == 1 and hits[0]["start"] == T0 + 12 and hits[0]["end"] == T0 + 16, hits
    assert hits[0]["spans"] == [[T0 + 12, T0 + 16]], hits
    # Both spans meet the window: one hit for the job, from arrival to its end, with both spans.
    diag2 = tmp_path / "actions-runner-2" / "_diag"
    hooked_job(diag2, T0 + 2, T0 + 9, T0 + 40, hook_start=T0 + 4)
    hits = ci_windows.overlapping([str(diag2)], T0, T0 + 20)
    assert len(hits) == 1 and hits[0]["spans"] == [[T0 + 2, T0 + 4], [T0 + 9, T0 + 40]], hits
    assert hits[0]["start"] == T0 + 2 and hits[0]["end"] == T0 + 40, hits


# R2 on #2002 (6392861978): every way the records can fail to be read is "not checked", never clean.
def gone_pid():
    """A process id with no process behind it."""
    p = subprocess.Popen([sys.executable, "-c", "pass"])
    p.wait()
    return p.pid


def test_a_hook_with_no_finish_line_and_no_live_process_counts_the_job_from_its_arrival(tmp_path):
    diag = tmp_path / "actions-runner" / "_diag"
    path = job(diag, T0 + 2, T0 + 15)
    stamp = lambda t: datetime.datetime.fromtimestamp(t, datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%SZ")  # noqa: E731
    path.write_text("[%s INFO ProcessInvokerWrapper]   Arguments: '-e /x/job-started.sh'\n" % stamp(T0 + 3)
                    + "[%s INFO ProcessInvokerWrapper] Process started with process id %d, waiting for process exit.\n"
                    % (stamp(T0 + 3), gone_pid())
                    + "[%s INFO StepsRunner] Processing step\n" % stamp(T0 + 5))
    os.utime(path, (T0 + 15, T0 + 15))
    hits = ci_windows.overlapping([str(diag)], T0, T0 + 20)
    assert len(hits) == 1 and hits[0]["start"] == T0 + 2, hits
    # A hook whose arguments line has no process line after it cannot be shown to hold the job either.
    path.write_text("[%s INFO ProcessInvokerWrapper]   Arguments: '-e /x/job-started.sh'\n" % stamp(T0 + 3))
    os.utime(path, (T0 + 15, T0 + 15))
    assert len(ci_windows.overlapping([str(diag)], T0, T0 + 20)) == 1


def held_record(diag, pid, arrival, hook_start, end):
    path = job(diag, arrival, end)
    stamp = lambda t: datetime.datetime.fromtimestamp(t, datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%SZ")  # noqa: E731
    path.write_text("[%s INFO ProcessInvokerWrapper]   Arguments: '-e /x/job-started.sh'\n" % stamp(hook_start)
                    + "[%s INFO ProcessInvokerWrapper] Process started with process id %d, waiting for process exit.\n"
                    % (stamp(hook_start), pid))
    os.utime(path, (end, end))


def test_a_hook_whose_process_is_alive_is_still_holding_the_job(tmp_path):
    # A live process whose command is the hook (job-started.sh) holds the job. Under a path long enough that
    # `/bin/bash <path>` passes 80 columns (procps cuts a command there without a terminal), run by bash as the
    # deployed hook is, and not ending on a lone command (a shell may exec its last command, and the hook's name
    # would leave the process table).
    deep = tmp_path / ("d" * 60)
    deep.mkdir()
    hook = deep / "job-started.sh"
    hook.write_text("sleep 30\nexit 0\n")
    assert len("/bin/bash %s" % hook) > 80
    p = subprocess.Popen(["/bin/bash", str(hook)])
    try:
        diag = tmp_path / "actions-runner" / "_diag"
        held_record(diag, p.pid, T0 - 10, T0 - 6, T0 + 15)
        assert ci_windows.overlapping([str(diag)], T0, T0 + 20) == []
    finally:
        p.kill()
        p.wait()


def test_a_live_process_that_is_not_the_hook_does_not_hold_the_job(tmp_path):
    # R1 on #2002: the hook's process id may since have gone to another process. Only a process whose command names
    # the hook holds the job; any other counts the job from its arrival.
    diag = tmp_path / "actions-runner" / "_diag"
    held_record(diag, os.getpid(), T0 - 10, T0 - 6, T0 + 15)
    hits = ci_windows.overlapping([str(diag)], T0, T0 + 20)
    assert len(hits) == 1 and hits[0]["start"] == T0 - 10, hits


def two_runners(tmp_path):
    good, bad = tmp_path / "actions-runner-2" / "_diag", tmp_path / "actions-runner-3" / "_diag"
    job(good, T0 - 100, T0 - 50)
    job(bad, T0 + 3, T0 + 10)
    return good, bad


@pytest.mark.skipif(os.geteuid() == 0, reason="root reads any folder")
def test_an_unreadable_runner_folder_beside_a_good_one_is_not_checked(tmp_path):
    good, bad = two_runners(tmp_path)
    bad.chmod(0o000)
    try:
        with pytest.raises(ci_windows.NotChecked):
            ci_windows.overlapping([str(tmp_path / "actions-runner-*" / "_diag")], T0, T0 + 20)
    finally:
        bad.chmod(0o755)


@pytest.mark.skipif(os.geteuid() == 0, reason="root reads any folder")
def test_a_runner_folder_that_lists_but_cannot_be_searched_is_not_checked(tmp_path):
    good, bad = two_runners(tmp_path)
    bad.chmod(0o444)
    try:
        with pytest.raises(ci_windows.NotChecked):
            ci_windows.overlapping([str(good), str(bad)], T0, T0 + 20)
    finally:
        bad.chmod(0o755)


def test_a_named_runner_folder_that_does_not_exist_is_not_checked(tmp_path):
    good, bad = two_runners(tmp_path)
    with pytest.raises(ci_windows.NotChecked):
        ci_windows.overlapping([str(good), str(tmp_path / "actions-runner-9" / "_diag")], T0, T0 + 20)


def test_run_py_keeps_its_record_when_the_check_fails_in_any_way(tmp_path, monkeypatch):
    # After a measurement nothing here may end run.py: the record is written with ci_overlap null.
    def boom(*a):
        raise OSError("listing failed")
    monkeypatch.setattr(ci_windows, "overlapping", boom)
    assert run.ci_overlap(T0, T0 + 20) is None
    monkeypatch.setattr(ci_windows, "overlapping", lambda *a: 1 / 0)
    assert run.ci_overlap(T0, T0 + 20) is None


def test_report_does_not_score_a_run_whose_ci_check_was_not_made(tmp_path):
    def rec(label, n, overlap, key=True):
        r = {"schema": 1, "suite": "speedometer", "engine": "chrome", "label": label, "status": "ok", "score": 60.0 - n,
             "partial": False, "binary_sha1": label * 5, "suite_sha": "0" * 40, "wall_s": 20.0,
             "load_avg_before": [1.0, 1.0, 1.0], "sub_scores": {}, "live_turn_budget_ms": None}
        if key:
            r["ci_overlap"] = overlap
        (tmp_path / ("speedometer_%s_%d.json" % (label, n))).write_text(json.dumps(r))
    rec("base", 0, [])
    rec("cand", 0, [])
    rec("cand", 1, None)            # records not read: not a clean run
    rec("cand", 2, None, key=False)  # from before the field: scored as before
    p = subprocess.run([sys.executable, str(HERE / "report.py"), "--compare", "base", "cand", "--json", str(tmp_path)],
                       capture_output=True, text=True)
    cand = {r["suite"]: r for r in json.loads(p.stdout)}["speedometer"]["cand"]
    assert cand["n"] == 2 and cand["discarded"] == 1 and cand.get("ci_unchecked") == 1, cand


def test_a_running_job_counts_until_now_though_its_last_write_is_older_than_a_short_window(tmp_path):
    # A running job's log is written about every 10 s: its mtime can be 11 s old. The runner's newest record without
    # its closing line is a job still running.
    diag = tmp_path / "actions-runner-4" / "_diag"
    now = int(__import__("time").time())
    path = job(diag, now - 60, now - 8)
    path.write_text("[x INFO Worker] steps running\n")
    os.utime(path, (now - 8, now - 8))
    hits = ci_windows.overlapping([str(diag)], now - 4, now - 1)
    assert len(hits) == 1, hits
    path.write_text("[x INFO Worker] Job completed.\n")
    os.utime(path, (now - 8, now - 8))
    assert ci_windows.overlapping([str(diag)], now - 4, now - 1) == []


# Delta R2 on #2002 (6393069048).
def test_a_record_with_an_impossible_date_is_not_checked_never_a_hit_or_a_crash(tmp_path):
    diag = tmp_path / "actions-runner" / "_diag"
    job(diag, T0 - 100, T0 - 50)
    (diag / "Worker_20261399-256199-utc.log").write_text("x\n")
    with pytest.raises(ci_windows.NotChecked):
        ci_windows.overlapping([str(diag)], T0, T0 + 20)


def test_the_cli_says_not_checked_on_any_unexpected_error(tmp_path, monkeypatch, capsys):
    monkeypatch.setattr(ci_windows, "overlapping", lambda *a: 1 / 0)
    monkeypatch.setattr(sys, "argv", ["ci_windows.py", "--from", str(T0), "--to", str(T0 + 20)])
    assert ci_windows.main() == 2
    assert "not checked" in capsys.readouterr().err


def test_an_empty_runner_folder_is_not_checked(tmp_path):
    # A live runner always keeps its listener log in `_diag`: an empty one is not a runner's records.
    diag = tmp_path / "actions-runner" / "_diag"
    diag.mkdir(parents=True)
    with pytest.raises(ci_windows.NotChecked):
        ci_windows.overlapping([str(diag)], T0, T0 + 20)


# R1 on #2002 (6393190309) should-fixes and nits.
def test_a_runner_folder_with_files_but_no_listener_log_is_not_checked(tmp_path):
    # HIWAVE_CI_DIAG naming a runner's root instead of its `_diag`, or records renamed: a live runner always keeps a
    # Runner_*-utc.log listener log in `_diag`.
    diag = tmp_path / "actions-runner" / "_diag"
    job(diag, T0 + 3, T0 + 10)
    (diag / "Runner_20251217-000000-utc.log").unlink()
    with pytest.raises(ci_windows.NotChecked):
        ci_windows.overlapping([str(diag)], T0, T0 + 20)
    root = tmp_path / "actions-runner"
    (root / "config.sh").write_text("x")
    with pytest.raises(ci_windows.NotChecked):
        ci_windows.overlapping([str(root)], T0, T0 + 20)


def test_job_completed_is_found_however_much_the_runner_wrote_after_it(tmp_path):
    diag = tmp_path / "actions-runner-4" / "_diag"
    now = int(__import__("time").time())
    path = job(diag, now - 60, now - 8)
    path.write_text("[x INFO Worker] Job completed.\n" + "[x INFO Worker] after the end\n" * 600)
    os.utime(path, (now - 8, now - 8))
    assert ci_windows.overlapping([str(diag)], now - 4, now - 1) == []


def test_report_labels_a_run_whose_ci_check_was_not_made(tmp_path):
    import argparse

    import report
    r = {"schema": 1, "suite": "speedometer", "engine": "chrome", "label": "cand", "status": "ok", "score": 60.0,
         "partial": False, "binary_sha1": "c" * 40, "suite_sha": "0" * 40, "wall_s": 20.0,
         "load_avg_before": [1.0, 1.0, 1.0], "sub_scores": {}, "live_turn_budget_ms": None, "ci_overlap": None}
    (tmp_path / "speedometer_cand_0.json").write_text(json.dumps(r))
    args = argparse.Namespace(dirs=[str(tmp_path)], partial=False, raised_budget=False)
    left = report.session_runs(args, "base", "cand")[("speedometer", "chrome")][2]
    assert len(left) == 1 and "not scored (ci not checked)" in left[0], left


# NIGHTLY-CONTAM-MIN (2026-12-18): the 02:00 periodic run set aside five runs (two ~38 min JetStream runs among
# them) for 2 s CI jobs. A job counts only when it overlapped the run for MIN_OVERLAP_S or more; a shorter one is
# a note in the run's record (`ci_short`), and the run is kept.
def test_a_two_second_job_inside_a_long_run_is_a_note_and_a_thirty_second_one_counts(tmp_path):
    diag = tmp_path / "actions-runner" / "_diag"
    job(diag, T0 + 100, T0 + 102)
    job(diag, T0 + 600, T0 + 600 + ci_windows.MIN_OVERLAP_S)
    counted, short = ci_windows.split(ci_windows.overlapping([str(diag)], T0, T0 + 2400))
    assert [(h["start"], h["overlap_s"]) for h in short] == [(T0 + 100, 2)], short
    assert [(h["start"], h["overlap_s"]) for h in counted] == [(T0 + 600, ci_windows.MIN_OVERLAP_S)], counted


def test_only_the_part_of_a_job_inside_the_run_counts_toward_the_minimum(tmp_path):
    diag = tmp_path / "actions-runner" / "_diag"
    job(diag, T0 - 600, T0 + 5)  # a ten-minute job that ended 5 s into the run
    counted, short = ci_windows.split(ci_windows.overlapping([str(diag)], T0, T0 + 2400))
    assert counted == [] and [h["overlap_s"] for h in short] == [5], (counted, short)


def test_the_command_line_keeps_a_run_beside_a_short_job_and_names_it_as_a_note(tmp_path):
    diag = tmp_path / "actions-runner" / "_diag"
    job(diag, T0 + 100, T0 + 102)
    env = dict(os.environ, **{ci_windows.ENV: str(diag)})
    p = subprocess.run([sys.executable, str(HERE / "ci_windows.py"), "--from", str(T0), "--to", str(T0 + 2400)],
                       env=env, capture_output=True, text=True)
    assert p.returncode == 0 and p.stdout == "" and "note: CI job on actions-runner" in p.stderr, \
        (p.returncode, p.stdout, p.stderr)


def test_a_run_record_keeps_short_ci_jobs_as_a_note_not_an_overlap(tmp_path):
    diag = tmp_path / "actions-runner" / "_diag"
    job(diag, T0 + 100, T0 + 102)
    hits = ci_windows.overlapping([str(diag)], T0, T0 + 2400)
    rec = run.ci_fields(hits)
    assert rec["ci_overlap"] == [] and [h["log"] for h in rec["ci_short"]] == [hits[0]["log"]], rec
    assert run.ci_fields(None) == {"ci_overlap": None, "ci_short": []}
