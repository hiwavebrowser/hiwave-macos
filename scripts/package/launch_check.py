#!/usr/bin/env python3
"""Launch a built HiWave.app the way a user without a checkout would, and quit it through its menu.

    launch_check.py HiWave.app [--out DIR]

A real-window job: run it from the serial gate queue (it opens a window). It copies the bundle to a
fresh temporary folder outside any checkout, starts the bundle's binary there with a throwaway HOME
(the profile), working directory `/`, only the environment LaunchServices would give it (PATH, USER,
TMPDIR, and Info.plist's LSEnvironment) and no HIWAVE_TEST_HOOKS, then:

- the app logs `Chrome: RustKit` and is still running 5 s later;
- `HIWAVE_RUSTKIT_PANEL_PROBE` is ignored with the release build's warning (no test hooks);
- the profile was written under the throwaway HOME, and nothing under the copied bundle changed;
- Quit in the app menu (Accessibility, no HID event) ends it with exit code 0 within 20 s, no panic.

It waits until the real-window lock is free and nobody has used the keyboard or mouse for 180 s (at most
60 min), checks the display is awake and unlocked, and holds the lock while the app runs.
Python standard library, plus swiftc for tools/real_window/hwdrive.swift. Prints PASS/FAIL lines; rc 1 on a FAIL.
"""
from __future__ import annotations

import argparse
import json
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts" / "gate"))
HID_IDLE_S, HID_WAIT_S = 180, 3600


def snapshot(root: Path) -> dict:
    return {str(p.relative_to(root)): (p.stat().st_size, p.stat().st_mtime_ns) for p in root.rglob("*") if p.is_file()}


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("app")
    ap.add_argument("--out", help="where the log and hwdrive go (default: a temporary folder)")
    a = ap.parse_args(argv)
    results = []

    def expect(name, ok, detail=""):
        results.append((name, bool(ok)))
        print("%s %s%s" % ("PASS" if ok else "FAIL", name, (": " + detail) if detail and not ok else ""), flush=True)
        return ok

    from runner import hid_idle_s
    from store import Store
    store = Store()
    end = time.time() + HID_WAIT_S
    while True:
        try:
            if hid_idle_s() >= HID_IDLE_S:
                store.lock.mkdir()   # the real-window lock (a directory): mkdir is the atomic take
                break
        except FileExistsError:
            pass
        if time.time() > end:
            print("FAIL the real-window lock was held or the machine in use for %d min; not launched" % (HID_WAIT_S // 60))
            return 1
        time.sleep(15)
    try:
        pf = json.loads(subprocess.run([str(store.hwdrive_pre), "preflight"], capture_output=True, text=True,
                                       timeout=60).stdout.strip().splitlines()[-1])
    except (OSError, ValueError, IndexError, subprocess.TimeoutExpired):
        pf = {}
    if pf.get("display_asleep") is not False or pf.get("screen_locked") is not False:
        store.lock.rmdir()
        print("FAIL display asleep or screen locked (%s); not launched" % pf)
        return 1
    try:
        return run(a, results, expect)
    finally:
        store.lock.rmdir()


def run(a, results, expect) -> int:

    work = Path(tempfile.mkdtemp(prefix="hiwave-launch-"))
    out = Path(a.out) if a.out else work
    out.mkdir(parents=True, exist_ok=True)
    app = work / "Applications" / "HiWave.app"
    shutil.copytree(a.app, app, symlinks=True)
    home = work / "home"
    home.mkdir()
    before = snapshot(app)
    pl = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    exe = app / "Contents/MacOS" / pl["CFBundleExecutable"]
    hwdrive = out / "hwdrive"
    r = subprocess.run(["swiftc", "-O", "-o", str(hwdrive), str(REPO / "tools/real_window/hwdrive.swift")],
                       capture_output=True, text=True)
    if r.returncode:
        print("FAIL hwdrive did not compile: " + r.stderr[-500:])
        return 1
    env = {"HOME": str(home), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "USER": os.environ.get("USER", ""),
           "TMPDIR": str(work / "tmp") + "/", "HIWAVE_RUSTKIT_PANEL_PROBE": "#x"}
    (work / "tmp").mkdir()
    env.update(pl.get("LSEnvironment", {}))
    log_path = out / "launch.log"
    t0 = time.time()
    with open(log_path, "wb") as log:
        proc = subprocess.Popen([str(exe)], env=env, cwd="/", stdout=log, stderr=subprocess.STDOUT)
    text = lambda: log_path.read_text(errors="replace")
    try:
        while time.time() - t0 < 60 and proc.poll() is None and "Chrome: RustKit" not in text():
            time.sleep(0.2)
        expect("the app started (Chrome: RustKit)", "Chrome: RustKit" in text(), "rc %s" % proc.poll())
        time.sleep(5)
        expect("the app is still running 5 s later", proc.poll() is None)
        expect("the panel probe is ignored: no test hooks",
               "HIWAVE_RUSTKIT_PANEL_PROBE ignored: this build has no test hooks" in text())
        quit_item = None
        if proc.poll() is None:
            menu, item = pl["CFBundleName"], "Quit " + pl["CFBundleName"]
            for _ in range(3):
                r = subprocess.run([str(hwdrive), "menu", str(proc.pid), menu, item], capture_output=True, text=True)
                try:
                    got = json.loads(r.stdout.strip().splitlines()[-1])
                except (ValueError, IndexError):
                    got = {"error": (r.stdout + r.stderr)[-300:]}
                if r.returncode == 0:
                    quit_item = item
                    break
                if "menus" in got and got["menus"]:   # the app menu has another title: it comes first after Apple's
                    menu = next((m for m in got["menus"] if m and m != "Apple"), menu)
                elif "items" in got:
                    item = next((i for i in got["items"] if i.startswith("Quit")), item)
                else:
                    break
            expect("Quit pressed in the app menu", quit_item, json.dumps(got)[:300])
        try:
            rc = proc.wait(timeout=20)
        except subprocess.TimeoutExpired:
            rc = None
        expect("the app quit with exit code 0", rc == 0, "rc %s" % rc)
        expect("no panic in the log", "panicked" not in text())
        expect("the profile is under the throwaway HOME",
               (home / "Library/Application Support/hiwave").is_dir())
        expect("the bundle was not written to", snapshot(app) == before)
    finally:
        if proc.poll() is None:   # only the pid this script started
            proc.kill()
            proc.wait()
        if not a.out:
            print("log: %s" % log_path)
    shutil.rmtree(work / "Applications", ignore_errors=True)
    shutil.rmtree(home, ignore_errors=True)
    failed = [n for n, ok in results if not ok]
    print("launch check: %s" % ("FAIL (%s)" % ", ".join(failed) if failed else "ok"))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
