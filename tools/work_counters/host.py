"""The machine a counter set ran on, and its `hw_id`, as tools/stress records it (#1623).

`hw_id` is HMAC-sha256 of the platform id (macOS IOPlatformUUID, Linux machine-id) keyed with a
salt kept only on this machine (~/.config/hiwave/hwid-salt), cut to 16 hex digits: the same
machine keeps its id, and the id cannot be linked to the platform id. This is the same
computation as tools/stress/run.py `host_info()`, so a counter set and a stress record from one
machine carry the same id (checked on the MacBook), but it is READ-ONLY, permanently: it reads an
existing salt (mode 600, 64 hex digits) and never makes one. run.py makes the salt when it is
missing, so the counter gate does not call it; the gate never writes to the home directory.
Without a salt (run tools/stress once on the machine) a set records no hw_id, and compare.py
refuses it. Keep the HMAC in step with run.py's.
"""
import hashlib
import hmac
import os
import pathlib
import platform
import re
import subprocess
import sys

SALT_FILE = pathlib.Path.home() / ".config" / "hiwave" / "hwid-salt"
SALT_SHOWN = "~/.config/hiwave/hwid-salt"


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


def _read_only_host_info():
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
    out = _read_only_host_info()
    out["hw_id_source"] = "tools/work_counters/host.py (read-only)"
    return out
