#!/usr/bin/env python3
"""P4 counter gate input: the frame-churn page (frame_churn/churn.html) through parity-capture.

Serves frame_churn/ on loopback (127.0.0.1, an ephemeral port, this process only) and captures
churn.html `--runs` times with RUSTKIT_WORK_COUNTERS=1 and HIWAVE_NESTED_CONTEXTS=1 (same-origin
frames; with --html-file the frames do not load), --deterministic-clock. Prints SAME or DIFF with
the counters that moved, then the first run's counters as one JSON line. Counts only.

  python3 tools/work_counters/frame_churn.py --capture target/parity/parity-capture [--runs 2] [--page churn.html]
"""
import argparse, contextlib, functools, http.server, json, os, subprocess, sys, tempfile, threading

HERE = os.path.dirname(os.path.abspath(__file__))


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def capture_env():
    env = dict(os.environ, RUSTKIT_WORK_COUNTERS="1", HIWAVE_NESTED_CONTEXTS="1")
    env.pop("RUSTKIT_VM_STATS", None)
    return env


def capture_cmd(binary, url, out):
    return [binary, "--url", url, "--width", "800", "--height", "600", "--deterministic-clock",
            "--dump-frame", out]


@contextlib.contextmanager
def serve(page="churn.html"):
    """frame_churn/ on 127.0.0.1 (an ephemeral port, this process only); yields the page's URL."""
    handler = functools.partial(Quiet, directory=os.path.join(HERE, "frame_churn"))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{server.server_address[1]}/{page}"
    finally:
        server.shutdown()


def capture(binary, url, out):
    env = capture_env()
    cmd = capture_cmd(binary, url, out)
    p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace",
                       timeout=180, env=env)
    lines = [l for l in p.stdout.splitlines() if l.startswith("{")]
    if not lines:
        return "no-result", None
    r = json.loads(lines[-1])
    return r.get("status"), r.get("work_counters")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--capture", required=True, help="parity-capture binary")
    ap.add_argument("--runs", type=int, default=2)
    ap.add_argument("--page", default="churn.html", help="a page in frame_churn/ (a variant)")
    a = ap.parse_args()
    out = tempfile.mkdtemp(prefix="p4churn_")
    with serve(a.page) as url:
        runs = [capture(os.path.abspath(a.capture), url, os.path.join(out, f"{k}.ppm"))
                for k in range(a.runs)]
    if any(c is None for _, c in runs):
        print(f"FAIL frame-churn statuses {[s for s, _ in runs]}")
        sys.exit(1)
    first = runs[0][1]
    # Every counter any run has: one missing from a run counts as moved (shown as None).
    keys = set().union(*(c for _, c in runs))
    moved = sorted(k for k in keys if any(c.get(k) != first.get(k) for _, c in runs[1:]))
    print(f"{'SAME' if not moved else 'DIFF'} frame-churn {[s for s, _ in runs]}" +
          ("" if not moved else "  " + " ".join(f"{k}:{[c.get(k) for _, c in runs]}" for k in moved)))
    print(json.dumps({"input": "frame-churn", **first}))


if __name__ == "__main__":
    main()
