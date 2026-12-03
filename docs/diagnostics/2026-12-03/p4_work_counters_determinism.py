"""P4 part 2: run the 26 campaign cases twice with RUSTKIT_WORK_COUNTERS=1 and compare every counter.

A counter that differs between the two runs of any case is UNSTABLE (the gate does not gate it).
Prints one line per case (SAME, or DIFF with the counters that moved), then each counter's verdict
and the counters of the first run as JSON lines. Counts only, never page content.

Usage: python3 p4_work_counters_determinism.py <repo> <parity-capture binary> [extra capture args...]
"""
import json, os, platform, subprocess, sys, tempfile

repo, binary = sys.argv[1], sys.argv[2]
extra = sys.argv[3:]
sys.path.insert(0, os.path.join(repo, "scripts"))
from parity_lib import BUILTINS, WEBSUITE, MICRO_TESTS, capture_args_for  # noqa: E402

cases = BUILTINS + WEBSUITE + MICRO_TESTS
env = dict(os.environ, RUSTKIT_WORK_COUNTERS="1")
env.pop("RUSTKIT_VM_STATS", None)
out = tempfile.mkdtemp(prefix="p4det_")


def run(cid, html, w, h, k):
    cmd = [binary, "--html-file", os.path.join(repo, html), "--width", str(w), "--height", str(h),
           "--dump-frame", os.path.join(out, f"{cid}.{k}.ppm"), *capture_args_for(html), *extra]
    p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace",
                       timeout=180, cwd=repo, env=env)
    lines = [l for l in p.stdout.splitlines() if l.startswith("{")]
    if not lines:
        return "no-result", None
    r = json.loads(lines[-1])
    return r.get("status"), r.get("work_counters")


def machine():
    """The host the counts came from (OS, version, CPU, model id; never a host name): some counters
    depend on the OS (`settings` branches on navigator.platform), so every receipt records it."""
    os_name, ver = platform.system(), platform.release()
    model = ""
    if os_name == "Darwin":
        ver = "macOS " + platform.mac_ver()[0]
        try:
            model = subprocess.run(["sysctl", "-n", "hw.model"], capture_output=True,
                                   text=True).stdout.strip()
        except OSError:
            pass
    return f"{os_name} ({ver}), {platform.machine()}" + (f", {model}" if model else "")


print(f"machine: {machine()}")
print(f"{len(cases)} cases; extra={extra}")
unstable, names, first = set(), [], {}
for cid, html, w, h in cases:
    sa, a = run(cid, html, w, h, 1)
    sb, b = run(cid, html, w, h, 2)
    if a is None or b is None:
        print(f"FAIL {cid:28s} status {sa} / {sb}, counters {a is not None} / {b is not None}")
        unstable.add("<no counters>")
        continue
    names = names or list(a.keys())
    moved = [k for k in sorted(set(a) | set(b)) if a.get(k) != b.get(k)]
    unstable.update(moved)
    first[cid] = a
    print(f"{'SAME' if not moved else 'DIFF'} {cid:28s} {sa}/{sb}" +
          ("" if not moved else "  " + " ".join(f"{k}:{a.get(k)}->{b.get(k)}" for k in moved)))
print("counters:")
for k in names:
    print(f"  {k:24s} {'UNSTABLE' if k in unstable else 'stable'}")
if "<no counters>" in unstable:
    print("  (a case returned no counters)")
print("first run's counters, per case:")
for cid, a in first.items():
    print(json.dumps({"case": cid, **a}))
