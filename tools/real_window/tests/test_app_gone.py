"""An app that died is not frontmost either: the HID stop after it must leave a FAIL row, not only a hold."""

import json
import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import driver as rw  # noqa: E402
from test_budget_stop_checks import driver_at  # noqa: E402


@pytest.mark.parametrize("alive,fails", [(False, 1), (True, 0)])
def test_a_hid_stop_fails_the_check_only_when_the_app_is_gone(tmp_path, monkeypatch, alive, fails):
    d = driver_at(tmp_path, monkeypatch, "")
    d.binary.write_bytes(b"x")
    app = type("A", (), {"alive": lambda self: alive, "stop": lambda self: None,
                         "proc": type("P", (), {"pid": 7, "returncode": 101})()})()

    def check():
        """a check whose click finds the app not in front"""
        d.app = app
        raise rw.HidUnsafe("pid 7 is not frontmost (frontmost 683)")

    d.h3 = check
    monkeypatch.setattr(rw, "ignore_stop_signals", lambda: None)
    assert d.run(["h3"]) == (1 if fails else 3)
    rows = json.loads((tmp_path / "result.json").read_text())["assertions"]
    gone = [r for r in rows if r["status"] == "FAIL"]
    assert len(gone) == fails
    if fails:
        assert (gone[0]["check"], gone[0]["name"]) == ("h3", "the app is still running")
        assert "exit code 101" in gone[0]["detail"]
