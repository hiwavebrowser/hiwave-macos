#!/usr/bin/env python3
"""Launch a built HiWave.app the way a user without a checkout would, and quit it through its menu.

    launch_check.py HiWave.app [--out DIR]

A real-window job: run it from the serial gate queue (it opens a window). It copies the bundle to a
fresh temporary folder outside any checkout, gives the copy its own bundle id (TEST_BUNDLE_ID, signed
again ad hoc), starts its binary with a throwaway HOME (the profile), working directory `/`, only the
environment LaunchServices would give it (PATH, USER, TMPDIR) and no HIWAVE_TEST_HOOKS, then:

- the app logs `Chrome: RustKit` and is still running 5 s later;
- `HIWAVE_RUSTKIT_PANEL_PROBE` is ignored with the release build's warning (no test hooks);
- the profile was written under the throwaway HOME, and nothing under the copied bundle changed;
- Quit in the app menu (Accessibility, no HID event) ends it with exit code 0 within 20 s, no panic.

The profile starts with Settings' "keep cookies" off. With it on, the first launch reads or creates the
cookie key in the login Keychain, and a throwaway HOME has no login keychain: macOS then shows a dialog
that blocks startup, which nobody may answer on the gate machine. So the Keychain path is not covered here.

macOS keeps preferences and saved window state per bundle id under the real user's Library, whatever
HOME says: the copy's own id keeps an installed HiWave's apart, and the check removes the test id's
files when it ends. A SIGTERM (a serial-runner stop or deadline) stops the app it started, by pid, and
releases the real-window lock.

It waits until the real-window lock is free and nobody has used the keyboard or mouse for 180 s (at most
60 min), checks the display is awake and unlocked, and holds the lock while the app runs.
Python standard library, plus swiftc for tools/real_window/hwdrive.swift. Prints PASS/FAIL lines; rc 1 on a FAIL.
"""
from __future__ import annotations

import argparse
import json
import contextlib
import os
import plistlib
import pwd
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts" / "gate"))
HID_IDLE_S, HID_WAIT_S = 180, 3600
TEST_BUNDLE_ID = "com.hiwavebrowser.hiwave.launchcheck"
STARTED: list[subprocess.Popen] = []   # every process this script started; the only ones it stops
# UserSettings' defaults (crates/hiwave-app/src/state.rs) with persist_cookies off: see the docstring.
SETTINGS = {"theme": "dark", "default_mode": "balanced", "sidebar_default_open": True, "sidebar_auto_hide_secs": None,
            "sidebar_width": 220, "url_bar_auto_hide_secs": None, "tab_decay_days": 7, "auto_shelf_days": None,
            "new_tab_url": "", "shield_enabled": True, "shield_site_exceptions": [], "persist_cookies": False, "focus_duration_minutes": 25,
            "focus_break_minutes": 5, "import_prefix_style": "abbreviation", "devtools_enabled": False,
            "workspace_save_interval_secs": 30}


def start(argv, **kw) -> subprocess.Popen:
    proc = subprocess.Popen(argv, **kw)
    STARTED.append(proc)
    return proc


def stop_started():
    for proc in STARTED:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


class LockTaken(Exception):
    pass


@contextlib.contextmanager
def holding(lock: Path):
    """Hold the real-window lock (a directory: mkdir is the atomic take, the caller has checked it
    is free). A SIGTERM becomes SystemExit, so the processes started here are stopped and the lock
    released: without it Python exits at once and the lock stays for every later window job."""
    def on_term(signum, frame):
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        raise SystemExit(128 + signum)
    # The handler goes in first, and SIGTERM waits while the lock is taken: one that lands between
    # the mkdir and the try would otherwise leave the lock behind.
    old = signal.signal(signal.SIGTERM, on_term)
    taken = False
    try:
        signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTERM})
        try:
            lock.mkdir()
            taken = True
        except FileExistsError:
            raise LockTaken() from None
        finally:
            signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGTERM})
        yield
    finally:
        try:
            stop_started()
        finally:
            if taken:
                lock.rmdir()
            signal.signal(signal.SIGTERM, old)


def retag(app: Path, sign: bool = True):
    """Give the copied bundle TEST_BUNDLE_ID; the changed plist needs a new (ad-hoc) signature."""
    info = app / "Contents/Info.plist"
    pl = plistlib.loads(info.read_bytes())
    pl["CFBundleIdentifier"] = TEST_BUNDLE_ID
    info.write_bytes(plistlib.dumps(pl))
    if sign:
        subprocess.run(["codesign", "--force", "--sign", "-", str(app)], check=True, capture_output=True)


def bundle_state_paths(user_home: Path) -> list[Path]:
    """What macOS writes per bundle id under the real user's Library for an app it runs."""
    lib = user_home / "Library"
    return [lib / "Preferences" / (TEST_BUNDLE_ID + ".plist"),
            lib / "Saved Application State" / (TEST_BUNDLE_ID + ".savedState"),
            lib / "Caches" / TEST_BUNDLE_ID,
            lib / "HTTPStorages" / TEST_BUNDLE_ID,
            lib / "WebKit" / TEST_BUNDLE_ID]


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
        if not store.lock.exists() and hid_idle_s() >= HID_IDLE_S:
            try:
                with holding(store.lock):
                    return checked(a, results, expect, store)
            except LockTaken:   # taken between the look and the mkdir
                pass
        if time.time() > end:
            print("FAIL the real-window lock was held or the machine in use for %d min; not launched" % (HID_WAIT_S // 60))
            return 1
        time.sleep(15)


def checked(a, results, expect, store) -> int:
    try:
        pf = json.loads(subprocess.run([str(store.hwdrive_pre), "preflight"], capture_output=True, text=True,
                                       timeout=60).stdout.strip().splitlines()[-1])
    except (OSError, ValueError, IndexError, subprocess.TimeoutExpired):
        pf = {}
    if pf.get("display_asleep") is not False or pf.get("screen_locked") is not False:
        print("FAIL display asleep or screen locked (%s); not launched" % pf)
        return 1
    user_home = Path(pwd.getpwuid(os.getuid()).pw_dir)
    try:
        return run(a, results, expect)
    finally:
        for p in bundle_state_paths(user_home):   # only the test id's own files
            if p.is_dir():
                shutil.rmtree(p, ignore_errors=True)
            elif p.exists():
                p.unlink()


def run(a, results, expect) -> int:

    work = Path(tempfile.mkdtemp(prefix="hiwave-launch-"))
    out = Path(a.out) if a.out else work
    out.mkdir(parents=True, exist_ok=True)
    app = work / "Applications" / "HiWave.app"
    shutil.copytree(a.app, app, symlinks=True)
    retag(app)
    home = work / "home"
    data = home / "Library/Application Support/hiwave"
    data.mkdir(parents=True)
    (data / "settings.json").write_text(json.dumps(SETTINGS))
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
    # As from Finder: no output to see, so the app writes its log file.
    logs = home / "Library/Logs/HiWave"
    t0 = time.time()
    proc = start([str(exe)], env=env, cwd="/", stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    text = lambda: "".join(p.read_text(errors="replace") for p in sorted(logs.glob("hiwave-*.log")))
    try:
        while time.time() - t0 < 60 and proc.poll() is None and "Chrome: RustKit" not in text():
            time.sleep(0.2)
        expect("one log file was written under Library/Logs/HiWave", len(list(logs.glob("hiwave-*.log"))) == 1)
        expect("the app started (Chrome: RustKit)", "Chrome: RustKit" in text(), "rc %s" % proc.poll())
        time.sleep(5)
        expect("the app is still running 5 s later", proc.poll() is None)
        expect("the panel probe is ignored: no test hooks",
               "HIWAVE_RUSTKIT_PANEL_PROBE ignored: this build has no test hooks" in text())
        expect("the profile's settings were read, not moved aside", not list(data.glob("settings.json.corrupt*")))
        quit_item, got = None, {}
        if proc.poll() is None:
            subprocess.run([str(hwdrive), "activate", str(proc.pid)], capture_output=True, text=True)
            time.sleep(1)
            menu, item = pl["CFBundleName"], "Quit " + pl["CFBundleName"]
            for _ in range(6):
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
                    time.sleep(2)   # no menu bar yet
            expect("Quit pressed in the app menu", quit_item, json.dumps(got)[:300])
        try:
            rc = proc.wait(timeout=20)
        except subprocess.TimeoutExpired:
            rc = None
        expect("the app quit with exit code 0", rc == 0, "rc %s" % rc)
        expect("no panic in the log", "panicked" not in text())
        expect("the profile is under the throwaway HOME", (data / "workspace_state.json").is_file())
        expect("the bundle was not written to", snapshot(app) == before)
    finally:
        if proc.poll() is None:   # only the pid this script started
            proc.kill()
            proc.wait()
        (out / "launch.log").write_text(text())
        print("log: %s" % (out / "launch.log"))
    shutil.rmtree(work / "Applications", ignore_errors=True)
    shutil.rmtree(home, ignore_errors=True)
    failed = [n for n, ok in results if not ok]
    print("launch check: %s" % ("FAIL (%s)" % ", ".join(failed) if failed else "ok"))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
