#!/usr/bin/env python3
"""The counter gate's input set, run once: one JSON for compare.py (perf track P5).

Runs every input of the set (README.md) once, one process per input, with RUSTKIT_WORK_COUNTERS=1:
- campaign/<case>: the 26 campaign cases (scripts/parity_lib.py BUILTINS + WEBSUITE + MICRO_TESTS)
  through parity-capture with --run-inline-scripts and each case's own capture arguments;
- jsbench/<workload>: the JIT plan's 16 JetStream 2.2 workloads and ic-site-retention through
  `jsbench --work-counters --iterations 3`; the load's counters are `load_<counter>`;
- frame-churn: frame_churn/churn.html over loopback with HIWAVE_NESTED_CONTEXTS=1.

Each input records its counters and its process's peak resident set (`peak_rss_bytes`, from the
kernel's rusage for that process: os.wait4), and the set records the machine (host.py: tools/stress's
`hw_id`, computed read-only; nothing is written outside --out). Counts and sizes only, never page content.

  python3 tools/work_counters/run_set.py --capture <parity-capture> --jsbench <jsbench> \\
      --suites <JetStream 2.2 checkout> --label base --out base.json [--only campaign,jsbench,frame-churn]
"""
import argparse
import datetime
import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import threading

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SCHEMA = "hiwave-work-counters/1"
JSBENCH_ITERATIONS = 3


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def run_measured(cmd, env, cwd, timeout):
    """Runs `cmd`; returns (exit code or None on timeout, stdout, peak RSS in bytes of that process)."""
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env, cwd=cwd)
    killed = []

    def kill():
        killed.append(True)
        p.kill()   # this child, by its own pid

    timer = threading.Timer(timeout, kill)
    timer.start()
    try:
        out = p.stdout.read().decode("utf-8", "replace")
        p.stdout.close()
        _, status, ru = os.wait4(p.pid, 0)
    finally:
        timer.cancel()
    p.returncode = os.waitstatus_to_exitcode(status)
    # ru_maxrss: bytes on macOS, KiB on Linux.
    rss = ru.ru_maxrss if sys.platform == "darwin" else ru.ru_maxrss * 1024
    return (None if killed else p.returncode), out, rss


def last_json(out):
    lines = [l for l in out.splitlines() if l.startswith("{")]
    return json.loads(lines[-1]) if lines else None


def campaign(a, record):
    sys.path.insert(0, str(ROOT / "scripts"))
    from parity_lib import BUILTINS, WEBSUITE, MICRO_TESTS, capture_args_for  # noqa: E402
    env = dict(os.environ, RUSTKIT_WORK_COUNTERS="1")
    env.pop("RUSTKIT_VM_STATS", None)
    tmp = tempfile.mkdtemp(prefix="wc_campaign_")
    for cid, html, w, h in BUILTINS + WEBSUITE + MICRO_TESTS:
        cmd = [a.capture, "--html-file", str(ROOT / html), "--width", str(w), "--height", str(h),
               "--dump-frame", os.path.join(tmp, cid + ".ppm"), *capture_args_for(html),
               "--run-inline-scripts"]
        rc, out, rss = run_measured(cmd, env, str(ROOT), 180)
        r = last_json(out) if rc is not None else None
        record("campaign/" + cid, r and r.get("status"), r and r.get("work_counters"), rss,
               None if rc is not None else "timeout")


def jsbench(a, record):
    drv = load("p4_jsbench_counters", ROOT / "docs" / "diagnostics" / "2026-12-03" / "p4_jsbench_counters.py")
    env = dict(os.environ)
    env.pop("RUSTKIT_VM_STATS", None)
    for name in list(drv.run_tiers.WORKLOADS) + list(drv.EXTRA):
        cmd = [a.jsbench, "--work-counters", "--iterations", str(JSBENCH_ITERATIONS)]
        for d in drv.run_tiers.DATA.get(name, []):
            cmd += ["--data", d]
        cmd += drv.files_of(a.suites, name)
        rc, out, rss = run_measured(cmd, env, a.suites, 600)
        r = last_json(out) if rc == 0 else None
        counters = None
        if r is not None:
            counters = dict(r["work_counters"])
            if r.get("gc_final_live_bytes") is not None:
                counters["gc_final_live_bytes"] = r["gc_final_live_bytes"]
            counters.update({"load_" + k: v for k, v in r["load_work_counters"].items()})
        record("jsbench/" + name, "ok" if r is not None else "error", counters, rss,
               None if rc is not None else "timeout")


def frame_churn(a, record):
    fc = load("frame_churn", HERE / "frame_churn.py")
    tmp = tempfile.mkdtemp(prefix="wc_churn_")
    with fc.serve() as url:
        rc, out, rss = run_measured(fc.capture_cmd(a.capture, url, os.path.join(tmp, "churn.ppm")),
                                    fc.capture_env(), str(ROOT), 180)
    r = last_json(out) if rc is not None else None
    record("frame-churn", r and r.get("status"), r and r.get("work_counters"), rss,
           None if rc is not None else "timeout")


GROUPS = {"campaign": campaign, "jsbench": jsbench, "frame-churn": frame_churn}


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--capture", required=True, help="parity-capture (parity profile)")
    ap.add_argument("--jsbench", help="jsbench example (parity profile); needed for the jsbench group")
    ap.add_argument("--suites", help="JetStream 2.2 checkout (tools/stress/pins.json); for jsbench")
    ap.add_argument("--label", default="run", help="e.g. base or cand; recorded, not compared")
    ap.add_argument("--out", required=True)
    ap.add_argument("--only", default=",".join(GROUPS), help="comma-separated groups: " + ", ".join(GROUPS))
    a = ap.parse_args(argv)
    a.capture = os.path.abspath(a.capture)
    groups = [g.strip() for g in a.only.split(",") if g.strip()]
    if "jsbench" in groups and not (a.jsbench and a.suites):
        ap.error("the jsbench group needs --jsbench and --suites")
    if a.jsbench:
        a.jsbench = os.path.abspath(a.jsbench)
    host = load("wc_host", HERE / "host.py").host_info()
    if not host.get("hw_id"):
        print("warning: no hw_id (%s): compare.py will refuse this set" % host.get("hw_id_problem"),
              file=sys.stderr)
    doc = {"schema": SCHEMA, "label": a.label, "host": host,
           "started": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
           "jsbench_iterations": JSBENCH_ITERATIONS, "inputs": {}}

    def record(name, status, counters, rss, problem):
        entry = {"status": status or "no-result", "counters": counters, "peak_rss_bytes": rss}
        if problem:
            entry["problem"] = problem
        doc["inputs"][name] = entry
        print("%-40s %-10s %s" % (name, entry["status"], "" if counters is None else "%d counters, peak RSS %.0f MB"
                                  % (len(counters), rss / 1e6)), flush=True)

    for g in groups:
        GROUPS[g](a, record)
    with open(a.out, "w") as f:
        json.dump(doc, f, indent=1, sort_keys=True)
        f.write("\n")
    bad = [n for n, e in doc["inputs"].items() if e["status"] != "ok"]
    print("%d inputs, %d not ok%s" % (len(doc["inputs"]), len(bad), (": " + ", ".join(bad)) if bad else ""))
    return 0


if __name__ == "__main__":
    sys.exit(main())
