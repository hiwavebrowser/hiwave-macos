"""Score directories of a WPT checkout that need WPT's own server (wptserve): `.py` handlers, `.headers`,
and the pages it generates from `.any.js`, `.window.js` and `.worker.js`.

    python3 scripts/wpt_served.py --wpt <checkout> --host <parity-capture> --output hw.jsonl eventsource workers
    PARITY_CHROME_PATH=... python3 scripts/wpt_served.py --wpt <checkout> --chrome --output chrome.jsonl eventsource
    python3 scripts/wpt_served.py --compare chrome.jsonl before.jsonl after.jsonl

Everything is on 127.0.0.1, for both browsers: tests that need WPT's other host names fail in both, so a
score is only read against Chrome's (`--compare`: of the subtests Chrome passes, how many the others do).
The checkout's testharnessreport.js is replaced by one that also hands the result to the runner.
"""
import argparse
import json
import re
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.request import urlopen

import wpt_testharness

HERE = Path(__file__).resolve().parent
SKIP_DIRS = {"resources", "support", "tools", "common"}


def pages(root, directory):
    """The URLs wptserve makes tests of, for one file or every file under a directory."""
    top = root / directory
    files = [top] if top.is_file() else sorted(p for p in top.rglob("*") if p.is_file())
    for path in files:
        rel = path.relative_to(root)
        if SKIP_DIRS & set(rel.parts[:-1]) or "tentative" in rel.name:
            continue
        name = rel.as_posix()
        if name.endswith(".any.js"):
            for scope in any_scopes(path.read_text(encoding="utf-8", errors="replace")):
                yield name[:-3] + scope
        elif name.endswith((".window.js", ".worker.js")):
            yield name[:-3] + ".html"
        elif path.suffix in (".html", ".htm") and "testharness.js" in path.read_text(encoding="utf-8", errors="replace"):
            yield name


def any_scopes(source):
    """`.any.js` runs in a window and a dedicated worker unless its `// META: global=` says otherwise."""
    meta = re.search(r"^// META:\s*global=(.*)$", source, re.M)
    scopes = [s.strip() for s in meta.group(1).split(",")] if meta else ["window", "dedicatedworker"]
    if "window" in scopes:
        yield ".html"
    if "dedicatedworker" in scopes or "worker" in scopes:
        yield ".worker.html"
    if "dedicatedworker-module" in scopes:
        yield ".worker-module.html"
    if "sharedworker" in scopes or "worker" in scopes:
        yield ".sharedworker.html"


def serve(root, port, log):
    """wptserve on the loopback, without its hosts-file check."""
    config = {
        "browser_host": "127.0.0.1", "alternate_hosts": {"alt": "localhost"}, "check_subdomains": False,
        "ports": {"http": [port, "auto"], "https": ["auto", "auto"], "ws": ["auto"], "wss": ["auto"]},
    }
    report = root / "resources/testharnessreport.js"
    ours = (HERE / "wpt_report.js").read_text()
    if ours not in report.read_text():
        report.write_text(report.read_text() + "\n;" + ours)
    path = Path(tempfile.mkdtemp(prefix="wpt-served-")) / "config.json"
    path.write_text(json.dumps(config))
    server = subprocess.Popen([sys.executable, str(root / "wpt"), "serve", "--config", str(path), "--no-h2"],
                              cwd=root, stdout=log, stderr=subprocess.STDOUT)
    for _ in range(120):
        try:
            urlopen(f"http://127.0.0.1:{port}/resources/testharness.js", timeout=2).read()
            return server
        except OSError:
            if server.poll() is not None:
                break
            time.sleep(0.5)
    server.terminate()
    raise SystemExit("wptserve did not start; see its log")


def run(args):
    root = args.wpt.resolve(strict=True)
    tests = [page for directory in args.tests for page in pages(root, directory)]
    if not tests:
        raise SystemExit("no tests found")
    log = args.output.with_suffix(".serve.log").open("w")
    server = serve(root, args.port, log)
    seconds = str(args.timeout * 1000)

    def one(page):
        url = f"http://127.0.0.1:{args.port}/{page}"
        command = (["node", str(HERE.parent / "tools/parity_oracle/wpt_page.mjs"), url, seconds] if args.chrome
                   else [args.host, "--wpt", "--url", url, "--timeout-ms", seconds])
        return wpt_testharness.run_page(command, page, args.timeout + 5)

    try:
        with ThreadPoolExecutor(args.jobs) as pool, args.output.open("w", encoding="utf-8") as output:
            for row in pool.map(one, tests):
                print(json.dumps(row, ensure_ascii=False), file=output, flush=True)
    finally:
        server.terminate()
        server.wait(20)
    show(args.output)


def load(path):
    return {row["test"]: row for row in map(json.loads, path.read_text().splitlines())}


def passes(rows):
    return {(page, s["name"]) for page, row in rows.items() for s in row["subtests"] if s["status"] == "PASS"}


def show(path):
    rows = load(path)
    states = {}
    for row in rows.values():
        states[row["status"]] = states.get(row["status"], 0) + 1
    total = sum(len(r["subtests"]) for r in rows.values())
    print(f"{path.name}: {len(rows)} pages {states}, {len(passes(rows))} of {total} subtests pass")


def compare(paths):
    chrome = passes(load(paths[0]))
    arms = [(p, passes(load(p))) for p in paths[1:]]
    print(f"Chrome passes {len(chrome)} subtests")
    for path, got in arms:
        print(f"{path.name}: {len(got & chrome)} of them ({100 * len(got & chrome) / max(1, len(chrome)):.1f}%)")
    if len(arms) == 2:
        for word, some in (("LOST", (arms[0][1] - arms[1][1]) & chrome), ("GAINED", (arms[1][1] - arms[0][1]) & chrome)):
            print(f"{word} {len(some)}")
            for page, name in sorted(some)[: None if word == "LOST" else 0]:
                print(f"  {page} | {name}")
    missing = {}
    for page, _ in chrome - arms[-1][1]:
        missing[page] = missing.get(page, 0) + 1
    for page, n in sorted(missing.items(), key=lambda kv: (-kv[1], kv[0]))[:60]:
        print(f"  misses {n:3} {page}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--wpt", type=Path)
    parser.add_argument("--host", type=Path)
    parser.add_argument("--chrome", action="store_true")
    parser.add_argument("--compare", action="store_true")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--timeout", type=int, default=15)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--port", type=int, default=8931)
    parser.add_argument("tests", nargs="+")
    args = parser.parse_args()
    if args.compare:
        return compare([Path(p) for p in args.tests])
    if not args.wpt or not args.output or bool(args.host) == args.chrome:
        parser.error("needs --wpt, --output and one of --host and --chrome")
    run(args)


if __name__ == "__main__":
    main()
