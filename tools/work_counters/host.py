"""The machine a counter set ran on: tools/stress's host record and its `hw_id` (#1623).

`hw_id` is HMAC-sha256 of the platform id keyed with a salt kept only on this machine
(~/.config/hiwave/hwid-salt), so the same machine keeps its id and the id cannot be linked to the
platform id. tools/stress/run.py `host_info()` is the one implementation; this module calls it.
Until #1623 lands it is not on this branch, so `host_info()` here falls back to the same
computation, read-only: it reads an existing salt (mode 600, 64 hex digits) and never makes one.
Without a salt the set records no hw_id, and compare.py refuses it.
"""
import hashlib
import hmac
import importlib.util
import os
import pathlib
import platform
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
STRESS_RUN = ROOT / "tools" / "stress" / "run.py"
SALT_FILE = pathlib.Path.home() / ".config" / "hiwave" / "hwid-salt"
SALT_SHOWN = "~/.config/hiwave/hwid-salt"


def _stress_host_info():
    try:
        spec = importlib.util.spec_from_file_location("stress_run", STRESS_RUN)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
    except (OSError, ImportError, SyntaxError):
        return None
    return getattr(mod, "host_info", None)


def _raw_hardware_id():
    try:
        if sys.platform == "darwin":
            out = subprocess.run(["ioreg", "-rd1", "-c", "IOPlatformExpertDevice"], capture_output=True,
                                 text=True, timeout=10).stdout
            m = re.search(r'"IOPlatformUUID" = "([^"]+)"', out)
            return m.group(1) if m else None
        for f in ("/etc/machine-id", "/var/lib/dbus/machine-id"):
            if os.path.exists(f):
                return pathlib.Path(f).read_text().strip() or None
    except (OSError, subprocess.SubprocessError):
        return None
    return None


def _fallback_host_info():
    u = platform.uname()
    out = {"cpus": os.cpu_count(), "machine": u.machine, "os": u.release, "hw_id": None}
    raw = _raw_hardware_id()
    try:
        if not SALT_FILE.exists():
            out["hw_id_problem"] = "no-salt: %s does not exist (tools/stress/run.py makes it)" % SALT_SHOWN
        elif os.name != "nt" and SALT_FILE.stat().st_mode & 0o777 != 0o600:
            out["hw_id_problem"] = "salt-mode: %s is not mode 600: not used" % SALT_SHOWN
        else:
            salt = SALT_FILE.read_text().strip()
            if not re.fullmatch(r"[0-9a-f]{64}", salt):
                out["hw_id_problem"] = "salt-content: %s does not hold 64 hex digits: not used" % SALT_SHOWN
            elif raw:
                out["hw_id"] = hmac.new(bytes.fromhex(salt), raw.encode(), hashlib.sha256).hexdigest()[:16]
    except OSError:
        out["hw_id_problem"] = "salt-io: %s could not be read" % SALT_SHOWN
    return out


def host_info():
    stress = _stress_host_info()
    out = stress() if stress else None
    if out is not None and "hw_id" in out:   # #1623's host_info; the one before it records no hw_id
        out["hw_id_source"] = "tools/stress/run.py"
        return out
    out = _fallback_host_info()
    out["hw_id_source"] = "tools/work_counters/host.py (read-only, until #1623 lands)"
    return out
