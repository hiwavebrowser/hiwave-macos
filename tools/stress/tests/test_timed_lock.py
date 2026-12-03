"""run.py's timed-run lock (~/.claude/timed-run.lock, "<pid> <name>", as cargo-serial reads it): a run never
overwrites or removes a lock another live process holds. Runs in: python3 -m pytest tools/stress/tests -q
(CI: scripts/tests/test_stress_tool.py)."""
import os
import pathlib
import subprocess
import sys
import threading

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import run  # noqa: E402


def test_the_tests_never_touch_the_machines_lock(tmp_path):
    # conftest.timed_lock_in_tmp: run.main() in these tests holds a lock under the test's tmp dir.
    assert run.TIMED_LOCK == tmp_path / "timed-run.lock"
    assert run.TIMED_LOCK != pathlib.Path.home() / ".claude" / "timed-run.lock"


def test_a_free_lock_is_taken_with_this_pid(tmp_path):
    run.hold_timed_lock("speedometer_x", wait_s=0)
    assert run.TIMED_LOCK.read_text() == "%d speedometer_x\n" % os.getpid()


def test_a_live_holders_lock_is_refused_after_the_wait_and_left_as_it_was(tmp_path, capsys):
    other = subprocess.Popen(["sleep", "30"])
    try:
        run.TIMED_LOCK.write_text("%d someone-elses-run\n" % other.pid)
        with pytest.raises(SystemExit) as e:
            run.hold_timed_lock("speedometer_x", wait_s=0.3)
        assert e.value.code == 2
        err = capsys.readouterr().err
        assert "held by live pid %d" % other.pid in err and "not run" in err, err
        assert run.TIMED_LOCK.read_text() == "%d someone-elses-run\n" % other.pid
    finally:
        other.kill()
        other.wait()


def test_a_live_holders_lock_is_waited_for_and_taken_when_it_goes(tmp_path, capsys):
    other = subprocess.Popen(["sleep", "30"])
    run.TIMED_LOCK.write_text("%d someone-elses-run\n" % other.pid)

    def finish():
        other.kill()
        other.wait()
        run.TIMED_LOCK.unlink()
    t = threading.Timer(0.5, finish)
    t.start()
    try:
        run.hold_timed_lock("speedometer_x", wait_s=20)
    finally:
        t.join()
    assert "waiting up to" in capsys.readouterr().err
    assert run.TIMED_LOCK.read_text() == "%d speedometer_x\n" % os.getpid()


def test_a_stale_lock_is_taken_and_a_parents_is_run_under(tmp_path, capsys):
    dead = subprocess.Popen(["true"])
    dead.wait()
    run.TIMED_LOCK.write_text("%d gone\n" % dead.pid)
    run.hold_timed_lock("speedometer_x", wait_s=0)
    assert "stale" in capsys.readouterr().err
    assert run.TIMED_LOCK.read_text() == "%d speedometer_x\n" % os.getpid()
    # A job holding the lock around several runs (this process's parent): run under it, untouched.
    run.TIMED_LOCK.write_text("%d the-job\n" % os.getppid())
    run.hold_timed_lock("speedometer_y", wait_s=0)
    assert "running under it" in capsys.readouterr().err
    assert run.TIMED_LOCK.read_text() == "%d the-job\n" % os.getppid()
