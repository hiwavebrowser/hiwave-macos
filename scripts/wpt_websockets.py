#!/usr/bin/env python3
"""Run WPT's websockets/ pages over ws: in parity-capture or the pinned Chrome, with WPT's own socket server.

  wpt_websockets.py --root <WPT checkout> --host <parity-capture> --output rk.jsonl
  PARITY_CHROME_PATH=... wpt_websockets.py --root <WPT checkout> --chrome --output chrome.jsonl
  wpt_websockets.py --summary chrome.jsonl rk.jsonl [--known known.json]

--summary exits 1 when a subtest the reference passes does not pass and known.json has no reason for it:
{"websockets/page.html": {"reason": "...", "subtests": ["name", ...]}}, all of the page's without "subtests".

The checkout needs websockets/, resources/, common/, tools/third_party/pywebsocket3/ and tools/third_party/six/ at the pin in
trench/wpt/MANIFEST.json. Not run: wss: and h2 variants (they need a certificate), https and worker pages,
WebSocketStream, and what wptserve's Python handlers answer (those pages fail in both browsers).
"""
import argparse
import functools
import json
import os
import re
import socket
import subprocess
import sys
import threading
import time
from collections import Counter
from http.server import ThreadingHTTPServer
from pathlib import Path
from urllib.parse import quote, urlsplit

from wpt_testharness import Handler, run_page

SCRIPTED = (".any.html", ".window.html")


def wrapper(script, name):
    """The page wptserve makes for an .any.js or .window.js file."""
    scripts = re.findall(r"^// META: script=(\S+)", script, re.M)
    title = re.search(r"^// META: title=(.*)", script, re.M)
    lines = ["<!doctype html>", "<meta charset=utf-8>", f"<title>{title.group(1) if title else name}</title>"]
    if re.search(r"^// META: timeout=long", script, re.M):
        lines.append('<meta name="timeout" content="long">')
    lines += ["<script>self.GLOBAL = {isWindow: () => true, isWorker: () => false, isShadowRealm: () => false};</script>",
              '<script src="/resources/testharness.js"></script>', '<script src="/resources/testharnessreport.js"></script>']
    lines += [f'<script src="{s}"></script>' for s in scripts]
    return "\n".join(lines + ["<div id=log></div>", f'<script src="{name}"></script>', ""])


def substitute(text, ports):
    def value(match):
        key = match.group(1)
        port = re.fullmatch(r"ports\[(\w+)\]\[\d\]", key)
        if port:
            return str(ports.get(port.group(1), 1))
        return "127.0.0.1" if key == "host" or re.match(r"hosts\[|domains\[", key) else match.group(0)
    return re.sub(r"\{\{([^}]+)\}\}", value, text)


class Server(Handler):
    ports = {}

    def reply(self, text, kind):
        body = text.encode()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = Path(self.directory, urlsplit(self.path).path.lstrip("/"))
        if path.name.endswith(SCRIPTED) and not path.exists():
            script = path.with_suffix(".js")
            if script.is_file():
                return self.reply(wrapper(script.read_text(encoding="utf-8"), script.name), "text/html; charset=utf-8")
        if ".sub." in path.name and path.is_file():
            kind = "text/javascript" if path.suffix == ".js" else "text/html"
            return self.reply(substitute(path.read_text(encoding="utf-8"), self.ports), kind)
        return super().do_GET()


def pages(root):
    for path in sorted((root / "websockets").rglob("*")):
        name = path.relative_to(root).as_posix()
        if re.search(r"/(resources|support|handlers|stream|multi-globals)/|\.https\.|\.worker\.|\.sub\.|back-forward-cache|/unload-a-document/.*-\d", name):
            continue
        if name.endswith((".any.js", ".window.js")):
            globals_ = re.search(r"^// META: global=(.*)", path.read_text(encoding="utf-8"), re.M)
            if name.endswith(".any.js") and globals_ and "window" not in globals_.group(1):
                continue
            yield name[:-3] + ".html"
        elif name.endswith(".html") and "testharness.js" in path.read_text(encoding="utf-8", errors="replace"):
            yield name


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run(args):
    root = args.root.resolve(strict=True)
    third_party = root / "tools" / "third_party"
    port = free_port()
    env = {**os.environ, "PYTHONPATH": os.pathsep.join(str(third_party / name) for name in ("pywebsocket3", "six"))}
    said = args.output.with_suffix(".server.log")
    # Its directory is not on sys.path first: it has modules named like the standard library's.
    sockets = subprocess.Popen([sys.executable, "-m", "pywebsocket3.standalone", "-p", str(port), "-H", "127.0.0.1", "-d", str(root / "websockets" / "handlers"),
                                "-w", str(root / "websockets" / "handlers"), "--log-level", "error"], env=env, cwd=str(root),
                               stdout=subprocess.DEVNULL, stderr=said.open("wb"))
    try:
        for _ in range(100):
            with socket.socket() as s:
                if s.connect_ex(("127.0.0.1", port)) == 0:
                    break
            if sockets.poll() is not None:
                raise SystemExit(f"the socket server ended with {sockets.returncode}:\n{said.read_text(errors='replace')[-800:]}")
            time.sleep(0.1)
        Server.ports = {"ws": port}
        with ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Server, directory=str(root))) as server:
            Server.ports["http"] = server.server_port
            threading.Thread(target=server.serve_forever, daemon=True).start()
            wanted = [p for p in pages(root) if not args.only or args.only in p]
            with args.output.open("w", encoding="utf-8") as output:
                for page in wanted:
                    url = f"http://127.0.0.1:{server.server_port}/{quote(page)}?default"
                    limit = args.timeout + 5
                    if args.chrome:
                        limit = args.timeout * 2 + 30  # it ends by itself and closes Chrome; it is not killed over it
                        from wpt_chrome import page_command
                        command = page_command(url, args.timeout)
                    else:
                        # Timers in real time, as in the app: a capture's own run 5 s ahead inside the load, before any
                        # answer of a socket is heard.
                        command = [args.host.resolve(strict=True), "--wpt", "--url", url, "--timeout-ms", str(args.timeout * 1000),
                                   "--timer-horizon-ms", "0"]
                    print(json.dumps(run_page(command, page, limit), ensure_ascii=False), file=output, flush=True)
            server.shutdown()
    finally:
        sockets.terminate()
        sockets.wait(10)


def read(path):
    """The records by page. A server's port in a subtest's name is another one in every run."""
    rows = {r["test"]: r for r in map(json.loads, Path(path).read_text(encoding="utf-8").splitlines())}
    for row in rows.values():
        for t in row["subtests"]:
            t["name"] = re.sub(r"(?<=//127\.0\.0\.1:)\d+", "PORT", t["name"])
    return rows


def summary(reference, result, known=None):
    """Counts, and every subtest the reference passes and the result does not. 1 when `known` has no reason for one of them."""
    want, got = read(reference), read(result)
    known = json.loads(Path(known).read_text(encoding="utf-8")) if known else {}
    for page, entry in known.items():
        if not entry.get("reason"):
            raise SystemExit(f"{page}: no reason given")
    count = lambda rows: Counter(t["status"] for r in rows.values() for t in r["subtests"])
    for name, rows in ((reference, want), (result, got)):
        print(f"{name}: {len(rows)} pages {dict(Counter(r['status'] for r in rows.values()))}, subtests {dict(count(rows))}")
    unexplained = compared = 0
    for page, row in want.items():
        other = got.get(page, {"status": "ABSENT", "subtests": []})
        passed = {t["name"] for t in other["subtests"] if t["status"] == "PASS"}
        lost = [t["name"] for t in row["subtests"] if t["status"] == "PASS" and t["name"] not in passed]
        compared += sum(t["status"] == "PASS" for t in row["subtests"])
        entry = known.get(page, {"subtests": []})
        explained = [name for name in lost if name in entry.get("subtests", lost)]
        new = [name for name in lost if name not in explained]
        unexplained += len(new)
        if new:
            print(f"  {page} [{other['status']}]: {len(new)} lost: {'; '.join(new)[:300]}")
        if explained:
            print(f"  {page} [{other['status']}]: {len(explained)} known: {entry['reason']}")
        elif page in known:
            print(f"  {page}: nothing lost, its entry can go")
    print(f"{unexplained} of {compared} lost without a reason")
    return 1 if unexplained or not compared else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path)
    parser.add_argument("--host", type=Path)
    parser.add_argument("--chrome", action="store_true")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--only", help="pages whose path contains this")
    parser.add_argument("--timeout", type=int, default=15)
    parser.add_argument("--summary", nargs=2, metavar=("REFERENCE", "RESULT"))
    parser.add_argument("--known", type=Path, help="with --summary: the losses that have a reason")
    args = parser.parse_args()
    if args.summary:
        return summary(*args.summary, args.known)
    if not args.root or not args.output or bool(args.host) == args.chrome:
        parser.error("--root, --output and one of --host and --chrome")
    run(args)


if __name__ == "__main__":
    sys.exit(main())
