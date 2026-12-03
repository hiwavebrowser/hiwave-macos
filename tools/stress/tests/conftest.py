import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import run  # noqa: E402


@pytest.fixture(autouse=True)
def private_salt_in_tmp(monkeypatch, tmp_path):
    """Runs made by the tests key their hw_id with a salt in the test's tmp dir, never the machine's own."""
    monkeypatch.setattr(run, "HWID_SALT_FILE", tmp_path / "hwid-salt-of-this-test")
