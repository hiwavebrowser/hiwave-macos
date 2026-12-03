"""P4: run the 26 campaign cases twice with RUSTKIT_WORK_COUNTERS=1 and compare the counters.
Usage: python p4_bytecode_ops_determinism.py <repo> <parity-capture binary> [extra args...]"""
import json, os, subprocess, sys, tempfile
repo, binary = sys.argv[1], sys.argv[2]
extra = sys.argv[3:]
sys.path.insert(0, os.path.join(repo, "scripts"))
from parity_lib import BUILTINS, WEBSUITE, MICRO_TESTS, capture_args_for
cases = BUILTINS + WEBSUITE + MICRO_TESTS
env = dict(os.environ, RUSTKIT_WORK_COUNTERS="1")
env.pop("RUSTKIT_VM_STATS", None)
out = tempfile.mkdtemp(prefix="p4det_")
def run(cid, html, w, h, k):
    cmd = [binary, "--html-file", os.path.join(repo, html), "--width", str(w), "--height", str(h),
           "--dump-frame", os.path.join(out, f"{cid}.{k}.ppm"), *capture_args_for(html), *extra]
    p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=120, cwd=repo, env=env)
    line = [l for l in p.stdout.splitlines() if l.startswith("{")][-1]
    r = json.loads(line)
    return r.get("status"), r.get("work_counters")
print(f"{len(cases)} cases; extra={extra}")
same = 0
for cid, html, w, h in cases:
    a = run(cid, html, w, h, 1)
    b = run(cid, html, w, h, 2)
    ok = a == b and a[1] is not None
    same += ok
    print(f"{'SAME' if ok else 'DIFF'} {cid:40s} {a} {b}")
print(f"{same}/{len(cases)} identical")
