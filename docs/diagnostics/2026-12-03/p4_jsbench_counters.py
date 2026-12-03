#!/usr/bin/env python3
"""P4 part 2: the JIT plan's 16 JetStream 2.2 workloads, and HiWave's IC-site-retention workload
(tools/work_counters/ic_site_retention.js), as fixed JS input for the counter gate.

Runs each workload through `jsbench --work-counters --iterations N` (a fixed iteration count, a fixed
clock and JetStream's seeded Math.random) twice and compares the counters of the two runs. A counter
that differs on any workload is UNSTABLE. Prints one line per workload, each counter's verdict, then
the first run's counters as JSON lines (the gate's input). The workload list and file order are
run_tiers.py's (docs/diagnostics/2026-11-15/jit_plan.md); the suite is the pinned JetStream 2.2
checkout (tools/stress/pins.json, tools/stress/fetch.sh). Counts only.

  cargo build --profile parity -p rustkit-js --example jsbench
  python3 docs/diagnostics/2026-12-03/p4_jsbench_counters.py --suites ~/zg-measure/stress-suites/JetStream \\
      --jsbench target/parity/examples/jsbench [--iterations 3] [--only richards,...] [--runs 2]
"""
import argparse, importlib.util, json, os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
# HiWave's own fixed workloads (tools/work_counters/README.md), after the JetStream ones.
EXTRA = {"ic-site-retention": [os.path.join(REPO, "tools", "work_counters", "ic_site_retention.js")]}
spec = importlib.util.spec_from_file_location(
    "run_tiers", os.path.join(HERE, "..", "2026-11-15", "run_tiers.py"))
run_tiers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(run_tiers)


def machine():
    """The host the counts came from (OS, version, CPU, model id; never a host name)."""
    import platform
    os_name, ver, model = platform.system(), platform.release(), ""
    if os_name == "Darwin":
        ver = "macOS " + platform.mac_ver()[0]
        model = subprocess.run(["sysctl", "-n", "hw.model"], capture_output=True,
                               text=True).stdout.strip()
    return f"{os_name} ({ver}), {platform.machine()}" + (f", {model}" if model else "")


def files_of(suites, name):
    if name in EXTRA:
        return EXTRA[name]
    files = run_tiers.WORKLOADS[name]
    if isinstance(files, str):
        files = run_tiers.driver_files(suites, name)
    return files


def run_once(a, name):
    cmd = [a.jsbench, "--work-counters", "--iterations", str(a.iterations)]
    for d in run_tiers.DATA.get(name, []):
        cmd += ["--data", d]
    cmd += files_of(a.suites, name)
    env = dict(os.environ)
    env.pop("RUSTKIT_VM_STATS", None)
    try:
        p = subprocess.run(cmd, cwd=a.suites, capture_output=True, text=True, timeout=a.timeout, env=env)
    except subprocess.TimeoutExpired:
        return {"error": f"timeout after {a.timeout}s"}
    if p.returncode != 0:
        lines = (p.stderr or p.stdout).strip().splitlines()
        msg = next((lines[i + 1] for i, l in enumerate(lines[:-1]) if "panicked at" in l),
                   lines[-1] if lines else f"exit {p.returncode}")
        return {"error": msg[:300]}
    r = json.loads(p.stdout.strip().splitlines()[-1])
    return {"gc_final_live_bytes": r.get("gc_final_live_bytes"), "work_counters": r["work_counters"],
            "load_work_counters": r["load_work_counters"]}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--suites", required=True)
    ap.add_argument("--jsbench", required=True)
    ap.add_argument("--iterations", type=int, default=3)
    ap.add_argument("--runs", type=int, default=2)
    ap.add_argument("--only", default="")
    ap.add_argument("--timeout", type=int, default=1800)
    a = ap.parse_args()
    a.jsbench = os.path.abspath(a.jsbench)
    only = set(filter(None, a.only.split(",")))
    workloads = list(run_tiers.WORKLOADS) + list(EXTRA)
    print(f"machine: {machine()}")
    print(f"{len(workloads)} workloads; iterations={a.iterations} runs={a.runs}")
    unstable, names, first = set(), [], {}
    for name in workloads:
        if only and name not in only:
            continue
        runs = [run_once(a, name) for _ in range(a.runs)]
        errors = [r["error"] for r in runs if "error" in r]
        if errors:
            print(f"FAIL {name:24s} {errors[0]}")
            continue
        moved = []
        for part in ("work_counters", "load_work_counters"):
            base = runs[0][part]
            names = names or list(base.keys())
            for r in runs[1:]:
                # Every counter either run has: one missing from a run counts as moved (None).
                diff = [k for k in sorted(set(base) | set(r[part])) if r[part].get(k) != base.get(k)]
                moved += [f"{part}.{k}:{base.get(k)}->{r[part].get(k)}" for k in diff]
                unstable.update(diff)
        for r in runs[1:]:
            if r["gc_final_live_bytes"] != runs[0]["gc_final_live_bytes"]:
                moved.append(f"gc_final_live_bytes:{runs[0]['gc_final_live_bytes']}->{r['gc_final_live_bytes']}")
                unstable.add("gc_final_live_bytes")
        first[name] = runs[0]
        print(f"{'SAME' if not moved else 'DIFF'} {name:24s}" + ("" if not moved else "  " + " ".join(moved)))
    print("counters:")
    for k in names + ["gc_final_live_bytes"]:
        print(f"  {k:24s} {'UNSTABLE' if k in unstable else 'stable'}")
    print("first run's counters, per workload:")
    for name, r in first.items():
        print(json.dumps({"workload": name, "iterations": a.iterations, **r}))


if __name__ == "__main__":
    main()
