import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import run  # noqa: E402


@pytest.fixture(autouse=True)
def private_salt_in_tmp(monkeypatch, tmp_path):
    """Runs made by the tests key their hw_id with a salt in the test's tmp dir, never the machine's own."""
    monkeypatch.setattr(run, "HWID_SALT_FILE", tmp_path / "hwid-salt-of-this-test")


@pytest.fixture(autouse=True)
def timed_lock_in_tmp(monkeypatch, tmp_path):
    """Runs made by the tests (run.main() in this process) take a timed-run lock in the test's tmp dir, never the
    machine's ~/.claude/timed-run.lock, which a real timed run may hold."""
    monkeypatch.setattr(run, "TIMED_LOCK", tmp_path / "timed-run.lock")


@pytest.fixture(autouse=True)
def short_deny_canary_wait(monkeypatch):
    """Runs made by the tests look for the sandbox deny log's canary once, not for 20 s: on a machine that reports no
    sandbox denials every run.main() would otherwise wait the whole 20 s (and claim nothing, as it should)."""
    monkeypatch.setattr(run, "DENY_CANARY_WAIT_S", 0.0)
