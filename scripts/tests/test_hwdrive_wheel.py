"""EVERYDAY-TASKS SCROLL-FRAMES: `hwdrive wheel` posts a steady wheel gesture in one process.

`hwdrive scroll` posts one wheel per launch (plus a 30 ms post sleep), so a gesture built from it
arrives at the spawn's pace, not the display's, and HiWave's frame log would read the gaps as
dropped frames (tools/everyday_tasks/frames.py). `wheel` posts `steps` continuous wheel events
`interval_ms` apart on a fixed schedule, phased as a trackpad's: began, changed..., then an ended
event with no delta. `plan` prints that schedule without posting anything, so this test needs no
grant, no window and no app: it compiles tools/real_window/hwdrive.swift and reads the plan.

Run by the script guards (`python3 scripts/tests/test_hwdrive_wheel.py` and `pytest scripts/tests`, CI
and the gate's scripts stage). Without swiftc it says SKIP and passes.
"""
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile

SWIFT = pathlib.Path(__file__).resolve().parents[2] / "tools" / "real_window" / "hwdrive.swift"
_EXE = []


def hwdrive():
    if not _EXE:
        d = pathlib.Path(tempfile.mkdtemp())
        exe = d / "hwdrive"
        r = subprocess.run(["swiftc", "-O", "-o", str(exe), str(SWIFT)], capture_output=True, text=True, timeout=600)
        assert r.returncode == 0, r.stderr[-2000:]
        _EXE.append(exe)
    return _EXE[0]


def run(*argv):
    p = subprocess.run([str(hwdrive())] + [str(a) for a in argv], capture_output=True, text=True, timeout=60)
    return p.returncode, json.loads(p.stdout.strip().splitlines()[-1])


def test_the_wheel_plan_is_a_steady_phased_gesture():
    if not shutil.which("swiftc"):
        return
    code, out = run("wheel", 1, 100, 100, -40, 5, 16.667, "plan")
    assert code == 0, out
    events = out["plan"]
    assert [e["phase"] for e in events] == ["began", "changed", "changed", "changed", "changed", "ended"]
    assert [e["dy"] for e in events] == [-40, -40, -40, -40, -40, 0]
    assert [round(e["t_ms"], 2) for e in events] == [round(i * 16.667, 2) for i in range(6)]


def test_a_wheel_gesture_needs_two_steps_and_a_positive_interval():
    if not shutil.which("swiftc"):
        return
    for argv in (("wheel", 1, 100, 100, -40, 1, 16), ("wheel", 1, 100, 100, -40, 5, 0), ("wheel", 1, 100, 100)):
        code, out = run(*argv, "plan")
        assert code == 2 and "error" in out, (argv, code, out)


if __name__ == "__main__":
    if not shutil.which("swiftc"):
        print("SKIP: no swiftc")
        sys.exit(0)
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
    for exe in _EXE:
        shutil.rmtree(exe.parent, ignore_errors=True)
    print("ok")
