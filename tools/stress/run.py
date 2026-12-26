#!/usr/bin/env python3
"""Stress category: one run of a pinned benchmark suite, served from 127.0.0.1.

    python3 tools/stress/run.py --suite speedometer --engine hiwave --binary target/release/hiwave
    python3 tools/stress/run.py --suite motionmark  --engine hiwave-headless --binary target/release/parity-capture
    python3 tools/stress/run.py --suite jetstream   --engine chrome --binary "<Chrome for Testing>"
    STRESS_LADYBIRD=<ladybird> python3 tools/stress/run.py --suite motionmark --engine ladybird

Suites: speedometer (3.1), motionmark (1.3.2), jetstream (2.2), pinned in
pins.json and checked out by fetch.sh under $STRESS_SUITES (no
default: a run without it stops). Nothing is fetched at run time; the checkout
must be clean and on its pin or the run is refused.

Engines:
  hiwave           the built app in its real window, launched as the
                   real-window driver launches it (tools/real_window/driver.py:
                   a throwaway profile under $HOME, the restored tab pointed
                   at the runner URL). Takes ~/.claude/realwindow.lock, needs
                   HID idle >= 180 s.
  hiwave-headless  parity-capture --url --live-ms: the same engine with no
                   window (offscreen GPU, nothing presented). Its live loop
                   waits between turns as the app's content thread does
                   (PACE1), but its turns are not the app's, so its pacing is
                   close to the app's, not the same; the record says which
                   wait the binary uses (`live_pacing`).
  chrome           Chrome for Testing, headless unless --headed (headed takes
                   the same lock). Its non-loopback requests go to a local
                   sink that refuses and records them.
  ladybird         a Ladybird release build (the executable inside
                   Ladybird.app), headless, a fresh profile per launch, under
                   the same loopback-only sandbox as hiwave-headless, with the
                   socket watch over its whole process tree. --binary, or
                   STRESS_LADYBIRD. The record's `ladybird_build` is read from
                   the build receipt (build-receipt.json in a folder above the
                   binary, or STRESS_LADYBIRD_RECEIPT): commit, preset, CMake
                   options, compiler, and whether the receipt describes this
                   binary.

The page reports to this server (reporter.js, added to the served runner
page; the suite on disk is not edited). Output: one JSON file per run in
--out (default $STRESS_SUITES/../stress-runs), read by report.py.

Exit code: 0 a score was read, 1 the suite did not finish (failed, hung,
crashed, timed out) or the run was not offline (`invalid`: something was
seen leaving this machine, and the score is dropped), 2 the run could not
start.
"""
import argparse
import datetime
import errno
import hashlib
import hmac
import json
import os
import pathlib
import platform
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit, parse_qs

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))
import census2x as c2x  # noqa: E402  (beside this file)
import ci_windows  # noqa: E402  (beside this file)
sys.path.insert(0, str(REPO / "tools" / "real_window"))

PINS = json.loads((HERE / "pins.json").read_text())["suites"]
SUITES_DIR = pathlib.Path(os.environ["STRESS_SUITES"]) if os.environ.get("STRESS_SUITES") else None


def suites_dir():
    """$STRESS_SUITES, or a stop that says so. It once fell back to ~/zg-measure, which is another seat's folder and off
    limits, reading included (the owner, 2026-12-22)."""
    if SUITES_DIR is None:
        sys.exit("STRESS_SUITES is not set: name the folder tools/stress/fetch.sh filled (on aftermath ~/repos/gate-state/stress-suites)")
    return SUITES_DIR
LOCK = pathlib.Path.home() / ".claude" / "realwindow.lock"
# Held for the whole of a timed run, so builds on the same machine can wait for it: "<pid> <run name>".
# Seats check it before a cargo invocation. Removed at exit, error or signal included (a run killed
# outright leaves its PID, which a reader can find is gone).
TIMED_LOCK = pathlib.Path.home() / ".claude" / "timed-run.lock"
MIN_IDLE_S = 180
# The Mac's load rule (2026-11-11): nothing starts at a 1-minute load of
# START_LOAD or more, and a score counts only when the run started below
# SCORE_LOAD. report.py discards the rest.
START_LOAD = 6.0
SCORE_LOAD = 3.0
MOTIONMARK_TESTS = ["Multiply", "Canvas Arcs", "Leaves", "Paths", "Canvas Lines", "Images", "Design", "Suits"]

CHROME_OWN_HOSTS = {"accounts.google.com", "clients2.google.com", "content-autofill.googleapis.com",
                    "update.googleapis.com", "optimizationguide-pa.googleapis.com", "android.clients.google.com",
                    "edgedl.me.gvt1.com", "safebrowsingohttpgateway.googleapis.com"}

# Runner page (the one reporter.js is added to) and default time limits.
SUITE = {
    # MotionMark's and Speedometer's runners load each test in an iframe and
    # wait for its load event. The engine issues no request for a frame unless
    # nested browsing contexts are on (off by default), so neither suite starts
    # without the flag (Speedometer: client-ready, then idle to the timeout).
    # `env` is what a suite's engine is started with (`suite_env`); the record
    # lists it under `engine_flags`.
    "speedometer": {"page": "/index.html", "timeout": 1500, "stall": 240,
                    "env": {"HIWAVE_NESTED_CONTEXTS": "1"}},
    "motionmark": {"page": "/MotionMark/index.html", "timeout": 900, "stall": 180,
                   "env": {"HIWAVE_NESTED_CONTEXTS": "1"}},
    # JetStream runs each test in a frame made inside a frame (`magic` > `magicframe`, written with
    # document.open/write): without the flag a headless run says `test <name>` and idles at 0% CPU.
    "jetstream": {"page": "/index.html", "timeout": 3600, "stall": 600,
                  "env": {"HIWAVE_NESTED_CONTEXTS": "1"}},
    # Not a benchmark: tools/stress/control/index.html tries one off-machine
    # fetch and then reports a score. A run of it must end `invalid` on
    # every engine; `ok` means the offline check is blind there.
    "control": {"page": "/index.html", "timeout": 60, "stall": 30},
    # Our own pages (census2x.py, docs/design/CENSUS2X_BENCH.md), generated rather than pinned. The
    # timing passes run each page in an iframe of the runner, so they need nested contexts too. A page
    # that posts nothing for `stall` seconds is a HANG in its phase; the run goes on from the next page.
    "census2x": {"page": "/index.html", "timeout": 1800, "stall": 60,
                 "env": {"HIWAVE_NESTED_CONTEXTS": "1"}},
}


def runner_url(base, suite, args):
    if suite == "speedometer":
        q = "?startAutomatically=true"
        if args.iterations:
            q += "&iterationCount=%d" % args.iterations
        if args.only:
            q += "&suites=" + ",".join(args.only)
        return base + "/index.html" + q
    if suite == "motionmark":
        if args.only:
            # developer.html's documented query mode: one subtest, the
            # release runner's parameters (benchmarkDefaultParameters).
            if len(args.only) != 1:
                sys.exit("motionmark --only takes one subtest: " + ", ".join(MOTIONMARK_TESTS))
            # --complexity: the suite's own fixed controller (developer.html's "Keep at a fixed
            # complexity"), the test held at that many elements for the whole interval.
            controller = "ramp" if args.complexity is None else "fixed&complexity=%d" % args.complexity
            q = ("?suite-name=MotionMark&test-name=%s&test-interval=%d&display=minimal&tiles=big&controller=%s"
                 "&kalman-process-error=1&kalman-measurement-error=4&time-measurement=performance"
                 "&warmup-length=2000&warmup-frame-count=30&first-frame-minimum-length=0"
                 "&system-frame-rate=60&frame-rate=60"
                 % (re.sub(r"[^A-Za-z0-9]", "", args.only[0]), args.test_interval or 30, controller))
            return base + "/MotionMark/developer.html" + q
        return base + "/MotionMark/index.html"
    if suite == "control":
        return base + "/index.html"
    if suite == "census2x":
        return base + args.c2x_launches.path()
    q = "?report=true"
    for t in args.only or []:
        q += "&test=" + t
    return base + "/index.html" + q


# JetStream with tests left out (`--skip`, e.g. WSL, which runs first and stops at the live turn's 30 s
# script limit, so nothing after it is measured). The driver (JetStreamDriver.js) reads a global
# `testList` before its default list and takes group names in it; this getter, added to the runner page
# ahead of the driver, gives it the default list (its groups, in its order, under its own `runX`
# switches, which it declares before it reads `testList`) less the skipped tests or groups. The suite
# on disk is not edited.
JETSTREAM_SKIP_JS = """(function (skip) {
  var groups = ["ARES", "CDJS", "CodeLoad", "Octane", "RexBench", "SeaMonster", "Simple", "SunSpider",
                "Wasm", "WorkerTests", "WSL", "WTB"];
  function on() {
    return {ARES: runARES, CDJS: runCDJS, CodeLoad: runCodeLoad, Octane: runOctane, RexBench: runRexBench,
            SeaMonster: runSeaMonster, Simple: runSimple, SunSpider: runSunSpider, Wasm: runWasm,
            WorkerTests: runWorkerTests, WSL: runWSL, WTB: runWTB};
  }
  Object.defineProperty(window, "testList", {configurable: true, get: function () {
    var flags = on(), list = [];
    groups.forEach(function (g) {
      if (!flags[g] || skip.indexOf(g) >= 0) return;
      (testsByGroup.get(Symbol.for(g)) || []).forEach(function (t) {
        if (skip.indexOf(t) < 0) list.push(t);
      });
    });
    window.__stressTests = list;
    return list;
  }});
})(%s);"""


def runner_inject(args):
    """What is added to the runner page's head: the run's settings and reporter.js, and with --skip the
    JetStream test list without the skipped tests."""
    html = ('<script>window.__stress=%s;</script><script src="/__stress/reporter.js"></script>'
            % json.dumps({"suite": args.suite, "trace": args.trace,
                          "start": args.suite == "motionmark" and not args.only}))
    if getattr(args, "skip", None):
        html += "<script>%s</script>" % (JETSTREAM_SKIP_JS % json.dumps(args.skip))
    return html


# ── the loopback server ────────────────────────────────────────────────────

class Record:
    """What the page told us, with arrival times."""

    def __init__(self):
        self.lock = threading.Lock()
        self.t0 = time.time()
        self.requests = 0
        self.last = time.time()
        self.last_path = None
        self.progress = []
        # JS-HEAP-GROWTH: a callable giving the engine process's resident MB (set once it runs), read on
        # each progress event so a test's start carries what the engine held when it began.
        self.rss_probe = None
        self.errors = []
        self.result = None
        self.done_score = None
        self.jetstream_report = None
        self.not_found = []

    def touch(self, path):
        with self.lock:
            self.requests += 1
            self.last = time.time()
            self.last_path = path

    def at(self):
        return round(time.time() - self.t0, 2)


def make_handler(root, record, inject_page, inject_html):
    class Handler(SimpleHTTPRequestHandler):
        extensions_map = dict(SimpleHTTPRequestHandler.extensions_map, **{
            ".mjs": "text/javascript", ".js": "text/javascript", ".wasm": "application/wasm",
            ".json": "application/json", ".svg": "image/svg+xml"})

        def __init__(self, *a, **kw):
            super().__init__(*a, directory=str(root), **kw)

        def log_message(self, *a):
            pass

        def end_headers(self):
            self.send_header("Cache-Control", "no-store")
            super().end_headers()

        def reply(self, code, body=b"ok", ctype="text/plain"):
            self.send_response(code)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            url = urlsplit(self.path)
            record.touch(url.path)
            if url.path == "/__stress/reporter.js":
                return self.reply(200, (HERE / "reporter.js").read_bytes(), "text/javascript")
            if url.path == "/__stress/done":
                record.done_score = parse_qs(url.query).get("score", [None])[0]
                return self.reply(200)
            if url.path in ("/__stress/progress", "/__stress/error", "/__stress/result"):
                # The plain-GET twin of the POST (?json=<body>), for an engine whose POST is broken.
                body = parse_qs(url.query).get("json", [""])[0]
                return self.reply(200) if store(url.path, body.encode("utf-8")) else self.reply(404, b"no such endpoint")
            if url.path in inject_page:
                f = root / url.path.lstrip("/")
                html = f.read_text(encoding="utf-8")
                head = re.search(r"<head[^>]*>", html, re.I)
                if not head:
                    return self.reply(500, b"runner page has no <head>")
                html = html[:head.end()] + inject_html + html[head.end():]
                return self.reply(200, html.encode("utf-8"), "text/html; charset=utf-8")
            if not (root / url.path.lstrip("/")).exists():
                with record.lock:
                    if len(record.not_found) < 50:
                        record.not_found.append(url.path)
            return super().do_GET()

        def do_POST(self):
            url = urlsplit(self.path)
            record.touch(url.path)
            body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
            self.reply(200) if store(url.path, body) else self.reply(404, b"no such endpoint")

    def store(path, body):
        arrived = time.time()
        try:
            data = json.loads(body.decode("utf-8", "replace") or "null")
        except ValueError:
            data = {"unparsed": body[:300].decode("utf-8", "replace")}
        if not isinstance(data, dict):
            data = {"value": data}
        with record.lock:
            if path == "/__stress/progress":
                data["t"] = record.at()
                if str(data.get("event", "")).startswith("c2x-"):
                    # census2x's clock check compares the page's clock with this one, to the ms.
                    data["t_ms"] = round((arrived - record.t0) * 1000.0, 2)
                if record.rss_probe is not None:
                    data["rss_mb"] = record.rss_probe()
                record.progress.append(data)
            elif path == "/__stress/error":
                data["t"] = record.at()
                record.errors.append(data)
            elif path == "/__stress/result":
                record.result = data
            elif path == "/report":
                record.jetstream_report = data
            else:
                return False
        return True

    return Handler


class Server(ThreadingHTTPServer):
    """The loopback server. An engine that drops a connection mid-body (a
    cancelled or refused request) is its business, not a traceback here.

    The listen backlog is socketserver's 5 by default. Speedometer's main.mjs
    imports six modules at once; on a fast machine (Aftermath, M5 Max) the
    sixth connect found the backlog full and was refused, so the engine
    reported "Failed to fetch dynamically imported module: network error" and
    the run hung. 128 leaves room for any suite's parallel fetches."""

    request_queue_size = 128

    def handle_error(self, request, client_address):
        if isinstance(sys.exc_info()[1], (BrokenPipeError, ConnectionResetError)):
            return
        super().handle_error(request, client_address)


class Sink:
    """A proxy that refuses everything and records who asked. Chrome sends
    its non-loopback requests here (loopback bypasses a proxy), so an empty
    list is a run that asked for nothing off this machine."""

    def __init__(self):
        self.hosts = []
        self.sock = socket.socket()
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(16)
        self.port = self.sock.getsockname()[1]
        threading.Thread(target=self.loop, daemon=True).start()

    def loop(self):
        while True:
            try:
                conn, _ = self.sock.accept()
            except OSError:
                return
            try:
                conn.settimeout(2)
                line = conn.recv(2048).split(b"\r\n")[0].decode("latin-1").split(" ")
                if len(line) >= 2:
                    target = line[1]
                    host = urlsplit(target).hostname if "://" in target else target.split(":")[0]
                    self.hosts.append("%s %s" % (line[0], host))
                conn.sendall(b"HTTP/1.1 502 refused by the stress harness\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            except OSError:
                pass
            finally:
                conn.close()


# The HiWave arms run under this seatbelt profile: every outbound
# connection that is not to this machine is refused by the kernel, the
# resolver included, so a run cannot leave the machine however briefly it
# tries. It covers the process and what it forks. It does not cover
# another service's process: the app's WebKit views (the
# HIWAVE_RUSTKIT_CHROME=0 escape hatch) fetch through
# com.apple.WebKit.Networking, so the RustKit chrome is forced on
# (`engine_env`) and a run whose app did not start with it is invalid.
SANDBOX_PROFILE = """(version 1)
(allow default)
(deny network-outbound)
(allow network-outbound (remote ip "localhost:*"))
(deny network-outbound (remote unix-socket (path-literal "/private/var/run/mDNSResponder")))
(deny mach-lookup (global-name "com.apple.dnssd.service"))
"""
SANDBOX_EXEC = "/usr/bin/sandbox-exec"
# The engine's own request log (`net start GET <url>` per request, script
# fetch()/XHR included), which `log_off_machine` reads: the sandbox refuses
# an off-machine request, this is what says one was tried.
NET_LOG_ENV = {"HIWAVE_CONSOLE_LOG": "1", "RUST_LOG": "warn,hiwave=info,rustkit_engine=info"}
# Variables that would move the app's own pages onto WebKit views, whose
# requests leave through com.apple.WebKit.Networking (outside the sandbox
# and the socket watch): the RustKit chrome needs HIWAVE_RUSTKIT_CHROME on
# and the content thread, which the app turns on itself when the variable
# is unset (hiwave-app main.rs).
FORCED_ENV = {"HIWAVE_RUSTKIT_CHROME": "1"}
DROPPED_ENV = ("HIWAVE_CONTENT_THREAD",)
# The app starts with its sidebar closed, whatever the profile's
# settings.json says (hiwave-app ipc/commands.rs, sidebar_open_at_startup):
# a score is not to carry the sidebar's 220 px or its UI work. A default,
# not forced: `--env HIWAVE_TEST_SIDEBAR=open` runs a look with it open.
SIDEBAR_ENV = {"HIWAVE_TEST_SIDEBAR": "closed"}


def suite_env(suite, asked):
    """The `--env` of a run of `suite`: the variables the suite cannot run
    without (`SUITE[suite]["env"]`), then what the caller asked for, which
    may change them (a run that looks at the suite with a flag off). The
    record's `engine_flags` says what the engine ended up with."""
    env = dict(SUITE[suite].get("env", {}))
    env.update(asked)
    return env


def engine_flags(engine, extra_env, inherited=None, turn_budget=None):
    """Every HIWAVE_ variable the engine process is started with, for the
    run record: a score is read with the flags it ran under. The shell's
    own count too (both HiWave arms start from this process's
    environment). Chrome reads none. The harness's turn-budget variable is
    the app's when a run raised it (`turn_budget`, as the app is started
    with it: `start_hiwave`); for the headless engine it is an argument,
    not a variable. The record has the number as `live_turn_budget_ms`
    either way."""
    if engine in ("chrome", "ladybird"):
        return {}
    inherited = os.environ if inherited is None else inherited
    forced, dropped = engine_env(extra_env, inherited)
    env = {k: v for k, v in inherited.items() if k not in dropped}
    if engine == "hiwave":
        env["HIWAVE_TEST_HOOKS"] = "0"  # start_hiwave
        env.update(SIDEBAR_ENV)  # start_hiwave
    env.update(forced)
    env.pop(TURN_BUDGET_ENV, None)
    if engine == "hiwave" and turn_budget is not None:
        env[TURN_BUDGET_ENV] = str(turn_budget)
    return {k: env[k] for k in sorted(env) if k.startswith("HIWAVE_")}


def engine_env(extra_env, inherited=None):
    """The engine process's environment: the caller's `--env` first, then
    what the offline checks rest on, applied last so that neither `--env`
    nor the shell this was started from can switch them off. Returns
    (overrides, names to remove from what is inherited)."""
    env = dict(extra_env)
    for name in DROPPED_ENV:
        env.pop(name, None)
    env.update(FORCED_ENV)
    env.update(NET_LOG_ENV)
    inherited = os.environ if inherited is None else inherited
    return env, [name for name in DROPPED_ENV if name in inherited or name in extra_env]


def unobserved(engine, log_text, runner):
    """Why this run's own log does not show that it was observed, as a
    list (empty: it does). The request log must be on (a `net start` line
    for the runner page), and the app must have started with the RustKit
    chrome."""
    why = []
    page = runner.split("?")[0]
    if not re.search(r"net start GET " + re.escape(page) + r"(\?|\s)", log_text):
        why.append("no request-log line for the runner page: the engine's request log is off")
    if engine == "hiwave":
        line = re.search(r"Chrome: [^\n]*", log_text)
        if not line or not line.group(0).startswith("Chrome: RustKit"):
            why.append("the app did not start with the RustKit chrome (%s)" % (line.group(0)[:80] if line else "no start-up line"))
    return why


# STRESS-WINDOWS: the parts of a run that differ on Windows. There is no load average, no
# sandbox-exec and no lsof; the load is read from the processors' current use, the engine runs
# without a sandbox (its request log and the socket watch still say whether anything left the
# machine), and the socket watch reads `netstat -ano`.
WINDOWS = sys.platform == "win32"
SANDBOXED = sys.platform == "darwin"


def load_avg():
    """The (1, 5, 15)-minute load average. Windows has none: there it is the processors' current
    use (Win32_Processor LoadPercentage, averaged over the processors) times the logical CPU
    count, the same figure three times: an instantaneous load, comparable in scale."""
    if hasattr(os, "getloadavg"):
        return os.getloadavg()
    try:
        r = subprocess.run(
            ["powershell", "-NoProfile", "-Command",
             "(Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average"],
            capture_output=True, text=True, timeout=30)
        pct = float(r.stdout.strip())
    except (OSError, subprocess.TimeoutExpired, ValueError):
        return (float("inf"),) * 3  # unknown: never read as idle
    load = round(pct / 100.0 * (os.cpu_count() or 1), 2)
    return (load, load, load)


def finite_load(load):
    """A load for the record: an unreadable one (inf) is null, which strict JSON readers take."""
    return [round(x, 2) if x != float("inf") else None for x in load]


def raw_hardware_id():
    """This machine's hardware identity (macOS IOPlatformUUID, Linux machine-id, Windows MachineGuid), or None."""
    try:
        if sys.platform == "darwin":
            out = subprocess.run(["ioreg", "-rd1", "-c", "IOPlatformExpertDevice"], capture_output=True, text=True,
                                 timeout=10).stdout
            m = re.search(r'"IOPlatformUUID" = "([^"]+)"', out)
            return m.group(1) if m else None
        if WINDOWS:
            out = subprocess.run(["reg", "query", r"HKLM\SOFTWARE\Microsoft\Cryptography", "/v", "MachineGuid"],
                                 capture_output=True, text=True, timeout=10).stdout
            m = re.search(r"MachineGuid\s+REG_SZ\s+(\S+)", out)
            return m.group(1) if m else None
        for f in ("/etc/machine-id", "/var/lib/dbus/machine-id"):
            if os.path.exists(f):
                return pathlib.Path(f).read_text().strip() or None
    except (OSError, subprocess.SubprocessError):
        return None
    return None


HWID_SALT_FILE = pathlib.Path.home() / ".config" / "hiwave" / "hwid-salt"


SALT_RE = re.compile(r"[0-9a-f]{64}")


SALT_SHOWN = "~/.config/hiwave/hwid-salt"   # how records name the salt file: never the expanded home path


class SaltProblem(Exception):
    """A salt that is not used; str() is a reason code and fixed words, safe to record."""
    pass


def hwid_salt():
    """A random salt made once per machine and kept only on it (mode 600, outside any repository). It is written to
    a temp file and linked into place, so the salt file is either absent or complete; a salt that is not 64 hex
    digits, or (off Windows) a file others can read, is refused (SaltProblem), never used."""
    def read():
        if not WINDOWS:
            mode = HWID_SALT_FILE.stat().st_mode & 0o777
            if mode != 0o600:
                raise SaltProblem("salt-mode: %s has mode %o, not 600: not used (chmod 600 it, or delete it to make a "
                                  "new one)" % (SALT_SHOWN, mode))
        salt = HWID_SALT_FILE.read_text().strip()
        if not SALT_RE.fullmatch(salt):
            raise SaltProblem("salt-content: %s does not hold 64 hex digits: not used (delete it to make a new one)"
                              % SALT_SHOWN)
        return salt

    if HWID_SALT_FILE.exists():
        return read()
    HWID_SALT_FILE.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=".hwid-salt.", dir=str(HWID_SALT_FILE.parent))   # mkstemp: mode 600
    try:
        with os.fdopen(fd, "w") as f:
            f.write(os.urandom(32).hex() + "\n")
            f.flush()
            os.fsync(f.fileno())
        try:
            os.link(tmp, str(HWID_SALT_FILE))   # atomic, and fails if another run linked its salt first
        except FileExistsError:
            pass
    finally:
        os.unlink(tmp)
    return read()


def host_info():
    """The machine a run ran on. `hw_id` tells machines of one model apart (report.py --paired holds a control to it).
    It is HMAC-sha256 of the platform id keyed with this machine's private salt (hwid_salt), cut to 16 hex: the same
    machine keeps its id, and the id cannot be linked to the platform id by anyone without the salt."""
    u = platform.uname()
    raw = raw_hardware_id()
    out = {"cpus": os.cpu_count(), "machine": u.machine, "os": (u.system + " " + u.version) if WINDOWS else u.release,
           "hw_id": None}
    if raw:
        try:
            out["hw_id"] = hmac.new(bytes.fromhex(hwid_salt()), raw.encode(), hashlib.sha256).hexdigest()[:16]
        except SaltProblem as e:
            # The run goes on without an id (report.py matches it on the model only, with a warning).
            out["hw_id_problem"] = str(e)
        except OSError as e:
            # errno name only: an OSError's text carries the expanded path
            out["hw_id_problem"] = "salt-io: %s could not be read or made (%s)" % (
                SALT_SHOWN, errno.errorcode.get(e.errno, "error") if e.errno else type(e).__name__)
        if out.get("hw_id_problem"):
            print("hw_id: %s" % out["hw_id_problem"], file=sys.stderr)
    return out


def sandboxed(binary, work):
    """A launcher for `binary` under SANDBOX_PROFILE. It `exec`s, so the
    process the caller starts and stops is the engine itself. Off macOS there
    is no sandbox-exec: the binary itself (see SANDBOXED)."""
    if not SANDBOXED:
        return binary
    profile = work / "loopback-only.sb"
    profile.write_text(SANDBOX_PROFILE)
    launcher = work / ("sandboxed-" + pathlib.Path(binary).name)
    launcher.write_text('#!/bin/sh\nexec %s -f "%s" "%s" "$@"\n' % (SANDBOX_EXEC, profile, binary))
    launcher.chmod(0o755)
    return launcher


class SocketWatch:
    """What a HiWave process is connected to, sampled once a second with
    `lsof -i`: any TCP or UDP peer that is not this machine is recorded.
    This is how the real-window arm is observed (the app has no network
    log to read and no offline switch). A connection that opens and closes
    between two samples is not seen; the app log's URLs are scanned too
    (`log_off_machine`), and headless runs also have the engine's event log
    when they are left to write it."""

    def __init__(self, interval=1.0, tree=False):
        # tree: also every descendant of the watched pids, looked up on each sample (a multi-process
        # engine such as Ladybird talks to the network from a helper process).
        self.pids, self.interval, self.peers, self.stop = [], interval, set(), threading.Event()
        self.tree = tree
        self.samples, self.failed = 0, 0  # samples that answered, samples that did not
        self.seen = set()  # every pid sampled (the run's process tree, for the sandbox's deny log)
        self.thread = threading.Thread(target=self.loop, daemon=True)
        self.thread.start()

    def add(self, pid):
        """Watch `pid` too (the app is started twice: once to write its
        first-run state, once on the runner page)."""
        self.pids.append(pid)

    def loop(self):
        while not self.stop.is_set():
            pids = list(self.pids)
            if self.tree and pids:
                ps = process_table()
                pids = descendants(pids, ps) if ps is not None else pids
            self.seen.update(pids)
            for pid in pids:
                out = netstat_sockets(pid) if WINDOWS else lsof_sockets(pid)
                if out is None:
                    self.failed += 1  # not an answer: never read as "no sockets"
                    continue
                self.samples += 1
                self.peers.update(off_machine_peers(out))
            self.stop.wait(self.interval)

    def close(self):
        self.stop.set()
        self.thread.join(timeout=12)
        return sorted(self.peers)


def process_table():
    """`ps -axo pid,ppid` output, or None when ps did not answer."""
    try:
        r = subprocess.run(["ps", "-axo", "pid,ppid"], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return r.stdout if r.returncode == 0 else None


def descendants(pids, ps_text):
    """`pids` and every process below them in `ps -axo pid,ppid` output, in pid order."""
    children = {}
    for line in ps_text.splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[0].isdigit() and parts[1].isdigit():
            children.setdefault(int(parts[1]), []).append(int(parts[0]))
    seen, todo = set(), list(pids)
    while todo:
        pid = todo.pop()
        if pid not in seen:
            seen.add(pid)
            todo.extend(children.get(pid, []))
    return sorted(seen)


def lsof_sockets(pid):
    """`lsof -i` name lines for `pid`, or None when lsof did not answer.
    lsof exits 1 with nothing on stderr when the process simply has no
    sockets (or is gone): that is an answer. Anything else is a failed
    sample."""
    try:
        r = subprocess.run(["lsof", "-nP", "-a", "-p", str(pid), "-i", "-Fn"], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if r.returncode == 0 or (r.returncode == 1 and not r.stderr.strip()):
        return r.stdout
    return None


def netstat_sockets(pid):
    """`pid`'s TCP connections from `netstat -ano`, as `lsof -Fn` name lines
    (`n127.0.0.1:50000->127.0.0.1:443`), or None when netstat did not answer.
    Listening sockets and UDP have no remote end and are left out."""
    try:
        r = subprocess.run(["netstat", "-ano"], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if r.returncode != 0:
        return None
    return parse_netstat(r.stdout, pid)


def parse_netstat(text, pid):
    lines = []
    for line in text.splitlines():
        parts = line.split()
        if len(parts) != 5 or not parts[0].upper().startswith("TCP") or parts[4] != str(pid):
            continue
        remote = parts[2]
        if remote in ("0.0.0.0:0", "[::]:0", "*:*"):
            continue
        lines.append("n%s->%s" % (parts[1], remote))
    return "\n".join(lines)


def is_loopback(host):
    host = host.strip("[]").lower()
    return host in ("localhost", "::1", "0:0:0:0:0:0:0:1") or host.startswith("127.")


def off_machine_peers(lsof_names):
    """Remote ends that are not loopback, from `lsof -Fn` name lines
    (`n127.0.0.1:50000->93.184.216.34:443`)."""
    peers = set()
    for line in lsof_names.splitlines():
        if not line.startswith("n") or "->" not in line:
            continue
        remote = line.split("->", 1)[1]
        host = remote.rsplit(":", 1)[0]
        if not is_loopback(host):
            peers.add(remote)
    return peers


def log_off_machine(path):
    """Hosts of http(s) URLs in the engine's log that are not loopback."""
    try:
        text = pathlib.Path(path).read_text(errors="replace")
    except OSError:
        return []
    hosts = {m.group(1) for m in re.finditer(r"https?://(\[[0-9a-fA-F:]+\]|[^/:\s\"']+)", text)}
    return sorted(h for h in hosts if not is_loopback(h))


# The loopback-only sandbox's own record of what it refused (kernel "Sandbox: <name>(<pid>) deny(1) network-outbound
# <target>", also inside "N duplicate reports for ..."): an engine whose request never shows in its own log or on a
# socket (Ladybird's network helper, R2 on #1999) is still seen trying to leave. Read with `log show` over the run.
DENY_LINE = re.compile(r"Sandbox: ([^\s()]+)\((\d+)\) deny\(\d+\) (network-outbound)\s*(\S*)")


def sandbox_denials_from(text, pids):
    """"<name>(<pid>) network-outbound <target>" for each refused connect of one of `pids` in `log show` output,
    first seen first, each once."""
    out = []
    for m in DENY_LINE.finditer(text):
        if int(m.group(2)) in pids:
            item = ("%s(%s) %s %s" % m.groups()).strip()
            if item not in out:
                out.append(item)
    return out


def sandbox_denials(t0, t1, pids):
    """The run's refused connects (sandbox_denials_from) between epoch seconds t0 and t1; None when the log could
    not be read (then this check is not counted among the run's offline checks)."""
    fmt = lambda t: time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(t))  # noqa: E731
    try:
        r = subprocess.run(["/usr/bin/log", "show", "--style", "compact", "--start", fmt(t0 - 1), "--end", fmt(t1 + 2),
                            "--predicate", 'sender == "Sandbox" AND eventMessage CONTAINS "network-outbound"'],
                           capture_output=True, text=True, timeout=180)
    except (OSError, subprocess.TimeoutExpired):
        return None
    return sandbox_denials_from(r.stdout, set(pids)) if r.returncode == 0 else None


DENY_CANARY_WAIT_S = 20.0  # the kernel's reports reach the log asynchronously
CANARY = ("import socket\ns = socket.socket()\ns.settimeout(3)\ntry:\n    s.connect(('203.0.113.1', 80))\n"
          "except OSError:\n    pass\n")  # TEST-NET-3 (RFC 5737): refused by the sandbox, routed nowhere besides


def deny_log_check(t0, t1, pids, work):
    """(the run's refused connects, True) once this run's canary, started under the same sandbox but outside the
    run's tree, is itself seen refused in the log; (None, False) when it is not (the log cannot be read, or this
    machine does not report sandbox denials): then nothing is said of the run either way."""
    try:
        probe = pathlib.Path(work) / "deny-canary.py"
        probe.write_text(CANARY)
        canary = subprocess.Popen([str(sandboxed(sys.executable, pathlib.Path(work))), str(probe)],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        canary.wait(timeout=30)
    except (OSError, subprocess.SubprocessError):
        return None, False
    end = time.time() + DENY_CANARY_WAIT_S
    while True:
        if sandbox_denials(t0, time.time(), {canary.pid}):
            denials = sandbox_denials(t0, max(t1, time.time()), set(pids) - {canary.pid})
            return (denials, True) if denials is not None else (None, False)
        if time.time() >= end:
            return None, False
        time.sleep(1.0)


def off_machine(engine, sink, watch_peers, log_hosts, events, denials=None):
    """Everything this run saw leave the machine, by how it was seen."""
    seen = {}
    if denials:
        seen["sandbox_denials"] = list(denials)
    if sink is not None:
        page = [h for h in sorted(set(sink.hosts)) if h.split(" ")[-1] not in CHROME_OWN_HOSTS]
        if page:
            seen["sink_proxy"] = page
    if watch_peers:
        seen["sockets"] = list(watch_peers)
    if log_hosts:
        seen["engine_log_urls"] = list(log_hosts)
    if events and events.get("non_loopback_origins"):
        seen["event_log_origins"] = list(events["non_loopback_origins"])
    return seen


# ── guards ─────────────────────────────────────────────────────────────────

def wait_for_load(limit, wait_s):
    """Block until the 1-minute load is below `limit`; False if it never was."""
    end = time.time() + wait_s
    while load_avg()[0] >= limit:
        if time.time() >= end:
            return False
        time.sleep(15)
    return True


def hid_idle_seconds():
    # The real-window arm reads the HID idle time from ioreg, which is macOS's: off macOS the run
    # is refused (exit 2) rather than ending in a traceback.
    if sys.platform != "darwin":
        raise SystemExit("the real-window arm (--engine hiwave, or --headed) needs macOS: the HID idle "
                         "time is read with ioreg")
    r = subprocess.run(["ioreg", "-c", "IOHIDSystem"], capture_output=True, text=True)
    m = re.search(r'"HIDIdleTime" = (\d+)', r.stdout)
    return int(m.group(1)) / 1e9 if m else 0.0


class WindowLock:
    """The real-window lock, for anything that puts a window on the screen."""

    def __init__(self, limit_s, wait_s):
        self.limit_s, self.wait_s, self.held = limit_s, wait_s, False

    def __enter__(self):
        if os.environ.get("STRESS_LOCK_HELD") == "1":
            # The caller (a batch loop) holds the lock around several runs.
            if not LOCK.is_dir():
                sys.exit("STRESS_LOCK_HELD=1 but %s does not exist" % LOCK)
        else:
            end = time.time() + self.wait_s
            while True:
                try:
                    LOCK.mkdir()
                    self.held = True
                    break
                except FileExistsError:
                    if time.time() >= end:
                        print("real window busy (%s); not run" % LOCK, file=sys.stderr)
                        sys.exit(2)
                    time.sleep(10)
        try:
            end = time.time() + self.wait_s
            while hid_idle_seconds() < MIN_IDLE_S:
                if time.time() >= end:
                    raise SystemExit("someone is using this Mac (HID idle %.0f s < %d s); not run"
                                     % (hid_idle_seconds(), MIN_IDLE_S))
                time.sleep(15)
        except SystemExit as e:
            self.__exit__()
            print(e, file=sys.stderr)
            sys.exit(2)
        return self

    def clear_to_launch(self):
        """The last check, immediately before the window goes up: someone
        may have sat down during the waits since the lock was taken (idle
        seat, load)."""
        if hid_idle_seconds() < MIN_IDLE_S:
            raise SystemExit("someone is using this Mac (HID idle %.0f s < %d s); not run"
                             % (hid_idle_seconds(), MIN_IDLE_S))

    def __exit__(self, *exc):
        if self.held:
            self.held = False
            try:
                LOCK.rmdir()
            except OSError:
                pass


class NoLock:
    def __enter__(self):
        return self

    def clear_to_launch(self):
        pass

    def __exit__(self, *exc):
        pass


# ── engines ────────────────────────────────────────────────────────────────

class NotOffline(Exception):
    """The run cannot be made without leaving this machine."""


def handle_pids(handle):
    """The pids a run's handle knows: its process and, for a multi-process engine, the helpers it recorded."""
    out = set()
    proc = getattr(handle, "proc", None)
    if proc is not None and getattr(proc, "pid", None):
        out.add(proc.pid)
    out.update(getattr(handle, "helpers", {}) or {})
    return out


def process_identity(pid):
    """Who `pid` is: its start time (`ps -o lstart=`), or None when there is no such process. A pid can be given to
    another process once its own ends, which then has its own start time; an exec keeps both pid and start time, so a
    helper that execs into another command is still itself (gate 246 on #2010)."""
    try:
        r = subprocess.run(["ps", "-p", str(int(pid)), "-o", "lstart="], capture_output=True, text=True, timeout=10)
    except (OSError, ValueError, subprocess.TimeoutExpired):
        return None
    out = r.stdout.strip()
    return out if r.returncode == 0 and out else None


def same_process(pid, identity):
    """`pid` is still the process recorded as `identity` (process_identity)."""
    return identity is not None and process_identity(pid) == identity


class Proc:
    """A process this run started; stop() ends that pid and nothing else."""

    def __init__(self, argv, log_path, env=None, cwd=None, tree=False):
        self.log_path = log_path
        self.log = open(log_path, "wb")
        self.proc = subprocess.Popen(argv, env=env, cwd=cwd, stdout=self.log, stderr=subprocess.STDOUT)
        # tree: the engine starts helper processes (Ladybird); stop() also ends those still running. Each helper is
        # recorded with its identity while the run goes (`helpers`: pid -> process_identity), so one whose parent
        # died first (and that was reparented) is still known at stop, and a pid is killed only while it is still
        # that process (R2 on #1999).
        self.tree = tree
        self.helpers = {}
        self._watching = threading.Event()
        if tree:
            threading.Thread(target=self._track, daemon=True).start()

    def _note_helpers(self):
        ps = process_table()
        if not ps:
            return
        for pid in descendants([self.proc.pid], ps):
            if pid != self.proc.pid and pid not in self.helpers:
                ident = process_identity(pid)
                if ident:
                    self.helpers[pid] = ident

    def _track(self):
        while not self._watching.is_set() and self.proc.poll() is None:
            self._note_helpers()
            self._watching.wait(0.5)

    def alive(self):
        return self.proc.poll() is None

    def stop(self):
        self._watching.set()
        if self.tree and self.proc.poll() is None:
            self._note_helpers()
        helpers = dict(self.helpers)
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        if helpers:
            time.sleep(2.0)  # the helpers' own shutdown when their parent goes
            for pid, ident in sorted(helpers.items()):
                if pid_alive(pid) and same_process(pid, ident):  # checked again just before the kill
                    try:
                        os.kill(pid, signal.SIGKILL)
                    except OSError:
                        pass
        self.log.close()
        return self.proc.returncode


FILTER_LISTS = pathlib.Path(os.environ.get(
    "STRESS_FILTER_LISTS", pathlib.Path.home() / "Library" / "Application Support" / "hiwave" / "filter-lists"))


FILTER_LIST_NAMES = ("easylist.txt", "easyprivacy.txt")  # hiwave-shield FILTER_LISTS


def seed_filter_lists(profile):
    """On a profile with no fresh filter-list cache the app downloads
    EasyList and EasyPrivacy at start-up (hiwave-shield `filter_lists.rs`):
    two off-machine requests before the suite has begun. Give the throwaway
    profile this machine's cached copies (public lists, nothing personal),
    dated now so the app takes them as fresh. Returns how many it copied."""
    dest = profile / "Library" / "Application Support" / "hiwave" / "filter-lists"
    copied = 0
    if FILTER_LISTS.is_dir() and not FILTER_LISTS.is_symlink():
        dest.mkdir(parents=True, exist_ok=True)
        # Only the two files the app reads, and only real files: a link
        # (or any other name) in that directory is not followed or copied.
        for name in FILTER_LIST_NAMES:
            f = FILTER_LISTS / name
            if f.is_symlink() or not f.is_file() or f.stat().st_size == 0:
                continue
            shutil.copyfile(f, dest / name, follow_symlinks=False)  # copyfile: the copy's mtime is now
            copied += 1
    return copied


def start_hiwave(binary, url, work, extra_env, on_pid=lambda pid: None, turn_budget=None):
    """As tools/real_window/driver.py does: let the app write its own
    first-run state under a throwaway $HOME, point the restored tab at
    `url`, start again. `on_pid` is told each process it starts.
    `turn_budget`: the raised live-turn watchdog, which the app reads from
    TURN_BUDGET_ENV; without one the variable is taken out of the app's
    environment, whatever the shell had."""
    import driver as rw
    profile = work / "profile"
    profile.mkdir(parents=True)
    if seed_filter_lists(profile) == 0:
        raise NotOffline("no cached filter lists under %s: the app's first launch would download them. "
                         "Start HiWave once on this machine, or point STRESS_FILTER_LISTS at a copy" % FILTER_LISTS)
    forced, dropped = engine_env(extra_env)
    env = {"HIWAVE_TEST_HOOKS": "0"}
    env.update(SIDEBAR_ENV)
    env.update(forced)
    env.update(app_turn_budget_env(turn_budget))
    for name in dropped:
        os.environ.pop(name, None)  # the driver's App starts from os.environ
    binary = sandboxed(binary, work)
    seed = rw.App(binary, profile, work / "seed.log", env).start()
    on_pid(seed.proc.pid)
    end = time.time() + 20
    while time.time() < end and seed.alive() and not seed.state_file.is_file():
        time.sleep(0.1)
    time.sleep(0.5)
    seed.stop()
    if not seed.state_file.is_file():
        raise RuntimeError("the app wrote no workspace_state.json in 20 s; see %s" % (work / "seed.log"))
    state = json.loads(seed.state_file.read_text())
    if rw.set_tab_urls(state, url) == 0:
        raise RuntimeError("no tab url in the app's workspace_state.json")
    app = rw.App(binary, profile, work / "app.log", env)
    app.state_file.write_text(json.dumps(state))
    app.start()
    on_pid(app.proc.pid)

    class Handle:
        log_path = work / "app.log"
        proc = app.proc

        @staticmethod
        def alive():
            return app.alive()

        @staticmethod
        def stop():
            p = app.proc
            app.stop()
            return p.returncode if p else None
    return Handle


def headless_pacing(binary):
    """Whose wait parity-capture's live loop uses between turns: "content-thread" (from PACE1 on,
    the app's default loop) or "window-thread" (a binary from before PACE1, which waited at least as
    long as the last turn took). Runs with different pacing are not comparable. None if the binary
    does not answer --help as parity-capture."""
    try:
        out = subprocess.run([str(binary), "--help"], capture_output=True, timeout=60).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    if b"--live-ms" not in out:
        return None
    return "content-thread" if b"--window-thread-pacing" in out else "window-thread"


# A stress run may raise the engine's live-turn watchdog so a long computation, such as MotionMark's
# end-of-test analysis, finishes and the next blocker shows. The same number is also the turn's whole
# allowance of script time, so a raised run paces frames differently even when no callback is long. Only
# when this is set; the run says so loudly and records it, report.py keeps such runs apart, and its score
# is not a default-engine score.
TURN_BUDGET_ENV = "HIWAVE_STRESS_TURN_BUDGET_MS"
# The engine's own allowance (`EngineConfig::live_turn_budget_ms`), for messages. A running script is
# stopped at 30 s (`LIVE_SCRIPT_STOP_MS`, owner 2026-11-21) or at a raised allowance, whichever is higher.
ENGINE_TURN_BUDGET_MS = 5000
# What parity-capture's --live-turn-budget-ms takes at most (an hour).
TURN_BUDGET_MAX_MS = 3600000
# What the app honours at most (hiwave-app `STRESS_TURN_BUDGET_MAX_MS`), and only when it is started with
# the console log on, which every app this harness starts is (NET_LOG_ENV).
APP_TURN_BUDGET_MAX_MS = 300000


def turn_budget_ms():
    """The raised live-turn budget from the environment, or None when it is not set: plain digits, 1 to
    TURN_BUDGET_MAX_MS."""
    raw = os.environ.get(TURN_BUDGET_ENV)
    if raw is None:
        return None
    value = int(raw) if re.fullmatch(r"[0-9]{1,8}", raw) else 0
    if not 1 <= value <= TURN_BUDGET_MAX_MS:
        raise SystemExit("%s must be a whole number of milliseconds from 1 to %d, not %r"
                         % (TURN_BUDGET_ENV, TURN_BUDGET_MAX_MS, raw))
    return value


def app_turn_budget_env(turn_budget):
    """What the app is started with for a run's turn budget: the variable set to the run's number (after
    the clamp to the wall limit), or, with no raised budget, nothing, and the shell's own value removed so
    a default run cannot pick one up."""
    if turn_budget is None:
        os.environ.pop(TURN_BUDGET_ENV, None)  # the driver's App starts from os.environ
        return {}
    return {TURN_BUDGET_ENV: str(turn_budget)}


# The headless engine's script budget (`--script-budget-ms`), which also caps one drain of the promise job
# queue (rustkit-js executor, "Job queue execution timeout").
SCRIPT_BUDGET_MS = 15000


def script_budget_ms(turn_budget):
    """The run's `--script-budget-ms`: the default, or a raised turn budget when that is higher. A raised
    run is for finding the next blocker (report.py keeps it apart), and JetStream runs each benchmark from
    an async function, so its job-queue drain would otherwise stop at 15 s whatever the turn budget."""
    return max(SCRIPT_BUDGET_MS, turn_budget or 0)


# The headless engine's timer horizon: how far its virtual timer clock runs after `load`
# (`--timer-horizon-ms`). 0: none, so no timer or frame runs before its time on the real clock.
HEADLESS_TIMER_HORIZON_MS = 0
# The app's: the engine's live horizon (`rustkit_engine::LIVE_TIMER_HORIZON_MS`, which the app's
# webview takes), 0 since TOPLEVEL-CLOCK-REAL (#1637). Before it the app's top-level page clock ran 5 s
# ahead at the load as the headless engine's did, with nothing in its records to say so.
APP_TIMER_HORIZON_MS = 0


def timer_horizon_ms(engine):
    """The timer horizon a run of `engine` has, for its record (`timer_horizon_ms`); None for Chrome,
    which has none to state. A HiWave record without the field is from before TOPLEVEL-CLOCK-REAL
    (report.py labels it pre-fix)."""
    return {"hiwave-headless": HEADLESS_TIMER_HORIZON_MS, "hiwave": APP_TIMER_HORIZON_MS}.get(engine)


def headless_argv(launcher, url, work, limit_s, turn_budget, frame_stages=False, flight=False, max_rss_mb=None):
    argv = [str(launcher), "--url", url, "--width", "1280", "--height", "800",
            "--live-ms", str(int(limit_s * 1000)), "--timeout-ms", str(int((limit_s + 120) * 1000)),
            "--post-load-live", "--animations", "--script-budget-ms", str(script_budget_ms(turn_budget)),
            "--interrupt-scripts",
            "--event-log", str(work / "events.jsonl"), "--event-summary",
            "--event-log-error-text", "--event-log-console-text",
            # No timer horizon (TOPLEVEL-CLOCK-REAL): with the engine's default, the load ran up to 5 s of a
            # top-level page's timers and frames in about 0 ms of real time and performance.now() jumped with
            # them. At 0 every timer waits for real time, as in an iframe. The record says so (`timer_horizon_ms`).
            "--timer-horizon-ms", str(HEADLESS_TIMER_HORIZON_MS)]
    if turn_budget is not None:
        argv += ["--live-turn-budget-ms", str(turn_budget)]
    if frame_stages:
        argv.append("--frame-stages")
    if max_rss_mb is not None:
        # parity-capture's own cap (--max-rss-mb, default 6144) ends the process with exit 0.
        argv += ["--max-rss-mb", str(max_rss_mb)]
    if flight:
        # FLIGHT-RECORDER: the engine's timeline, summarised into the record (`flight_summary`).
        argv += ["--flight-log", str(work / "flight.jsonl")]
    return argv


def flight_on(env):
    """Whether the engine records its FLIGHT-RECORDER timeline: HIWAVE_FLIGHT_RECORDER=1 in the
    environment it runs with (parity-capture compiles the recorder in, switched off)."""
    return env.get("HIWAVE_FLIGHT_RECORDER") == "1"


def flight_summary(path):
    """A FLIGHT-RECORDER dump's counts for the record: events by kind, events a full ring dropped,
    the threads, and the dump's file name (beside the record's work files). None with no dump."""
    try:
        lines = pathlib.Path(path).read_text(errors="replace").splitlines()
    except OSError:
        return None
    by_kind, threads, dropped, events = {}, set(), 0, 0
    for line in lines:
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        if not isinstance(ev, dict):
            continue
        if "dropped" in ev:
            dropped += int(ev.get("dropped") or 0)
            continue
        events += 1
        kind = str(ev.get("kind"))
        by_kind[kind] = by_kind.get(kind, 0) + 1
        threads.add(str(ev.get("thread")))
    return {"events": events, "by_kind": dict(sorted(by_kind.items())), "dropped": dropped,
            "threads": sorted(threads), "path": pathlib.Path(path).name}


# What a run's work directory keeps beside its record (`<name>.work/`), and the one file kept
# whatever the run: a FLIGHT-RECORDER dump exists only when the recorder was switched on, so it is
# the point of the run (Prometheus R1 on #1521: it was deleted with the work directory).
KEPT_FILES = ("app.log", "seed.log", "events.jsonl", "trace.json", "flight.jsonl")
ALWAYS_KEPT = ("flight.jsonl",)


def keep_work(work, out, name, keep):
    """Copy the work directory's files worth keeping to `out/<name>.work/`: all of KEPT_FILES when
    `keep`, else only ALWAYS_KEPT. Returns the names copied."""
    kept = []
    for f in KEPT_FILES:
        if (work / f).is_file() and (keep or f in ALWAYS_KEPT):
            dest = out / (name + ".work")
            dest.mkdir(exist_ok=True)
            shutil.copy(work / f, dest / f)
            kept.append(f)
    return kept


def start_headless(binary, url, work, limit_s, extra_env, turn_budget=None, frame_stages=False, max_rss_mb=None):
    forced, dropped = engine_env(extra_env)
    env = dict(os.environ)
    for name in dropped:
        env.pop(name, None)
    env.update(forced)
    argv = headless_argv(sandboxed(binary, work), url, work, limit_s, turn_budget, frame_stages, flight_on(env), max_rss_mb)
    return Proc(argv, work / "app.log", env=env, cwd=str(work))


# Chrome's own trace for the per-frame stage split (--frame-stages): startup tracing, so nothing
# drives it from outside, written as JSON when its duration ends (frame_stages.py reads it).
CHROME_TRACE_CATEGORIES = ("devtools.timeline,disabled-by-default-devtools.timeline,toplevel,v8,blink,cc,gpu,viz,"
                           "disabled-by-default-devtools.timeline.frame")


def chrome_trace_args(path, seconds):
    return ["--trace-startup=" + CHROME_TRACE_CATEGORIES, "--trace-startup-format=json",
            "--trace-startup-file=" + str(path), "--trace-startup-duration=%d" % seconds]


def await_file(path, deadline):
    """Wait until `path` exists and has stopped growing, or `deadline`; True if it did."""
    last = -1
    while time.time() < deadline:
        size = path.stat().st_size if path.is_file() else -1
        if size > 0 and size == last:
            return True
        last = size
        time.sleep(1.0)
    return False


def start_chrome(binary, url, work, headed, sink, trace=None):
    # A new profile for every launch: a launch after a stopped one in the same profile restores the
    # stopped one's tab, which then runs beside the new page (census2x relaunches between page files;
    # the restored runner re-ran its first run alongside the next launch's runs).
    profile = tempfile.mkdtemp(prefix="chrome-profile-", dir=str(work))
    argv = [str(binary), "--user-data-dir=" + profile,
            "--no-first-run", "--no-default-browser-check", "--disable-background-networking",
            "--disable-component-update", "--disable-sync", "--disable-default-apps", "--disable-extensions",
            "--metrics-recording-only", "--password-store=basic", "--use-mock-keychain",
            "--disable-features=Translate,OptimizationHints,MediaRouter,AutofillServerCommunication",
            "--disable-client-side-phishing-detection", "--disable-domain-reliability", "--no-pings",
            "--disable-breakpad", "--no-service-autorun",
            "--window-size=1280,800", "--proxy-server=http://127.0.0.1:%d" % sink.port]
    if not headed:
        argv.append("--headless=new")
    if trace is not None:
        argv += chrome_trace_args(*trace)
    argv.append(url)
    return Proc(argv, work / "app.log")


# Ladybird (STRESS-LADYBIRD-ARM): headless with no screenshot to take (`manual`), the window size Chrome
# runs at, and its own helper sandboxing off: the run's loopback-only sandbox (`sandboxed`) encloses the
# whole process tree, and a helper's own sandbox cannot be applied inside it.
LADYBIRD_ARGS = ["--headless=manual", "--window-width", "1280", "--window-height", "800", "--disable-sandbox"]
LADYBIRD_ENV = "STRESS_LADYBIRD"
LADYBIRD_RECEIPT_ENV = "STRESS_LADYBIRD_RECEIPT"
LADYBIRD_RECEIPT = "build-receipt.json"


def ladybird_argv(launcher, url, profile):
    return [str(launcher)] + LADYBIRD_ARGS + ["--profile-path", str(profile), url]


def start_ladybird(binary, url, work):
    # A new profile for every launch, as Chrome's (census2x relaunches between page files).
    profile = tempfile.mkdtemp(prefix="ladybird-profile-", dir=str(work))
    return Proc(ladybird_argv(sandboxed(binary, work), url, profile), work / "app.log", cwd=str(work), tree=True)


def ladybird_receipt(binary):
    """The build receipt for `binary`: STRESS_LADYBIRD_RECEIPT, else the nearest build-receipt.json in a
    folder above it (the build job writes it beside the source checkout). None when there is none."""
    named = os.environ.get(LADYBIRD_RECEIPT_ENV)
    candidates = [pathlib.Path(named)] if named else \
        [d / LADYBIRD_RECEIPT for d in list(pathlib.Path(binary).resolve().parents)[:10]]
    for path in candidates:
        try:
            return json.loads(path.read_text())
        except (OSError, ValueError):
            continue
    return None


def ladybird_build(binary):
    """What the record says Ladybird was built from: the receipt's commit, preset, CMake options, compiler
    and date, and whether the receipt's executable sha1 is this binary's."""
    receipt = ladybird_receipt(binary)
    if not isinstance(receipt, dict):
        return {"commit": None, "receipt": "not found"}
    return {"commit": receipt.get("sha"), "preset": receipt.get("preset"), "options": receipt.get("options"),
            "compiler": receipt.get("compiler"), "built": receipt.get("built"),
            "receipt_matches_binary": receipt.get("executable_sha1") == sha1(binary)}


# ── one run ────────────────────────────────────────────────────────────────

def sha1(path):
    h = hashlib.sha1()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def check_pin(suite):
    if suite == "census2x":
        return c2x.pages_root(suites_dir())
    if suite == "control":
        return HERE / "control", {"version": "offline positive control", "sha": "0" * 40}
    pin = PINS[suite]
    d = suites_dir() / pin["dir"]
    if not (d / ".git").is_dir():
        sys.exit("no checkout at %s; run tools/stress/fetch.sh" % d)
    rev = subprocess.run(["git", "-C", str(d), "rev-parse", "HEAD"], capture_output=True, text=True)
    st = subprocess.run(["git", "-C", str(d), "status", "--porcelain"], capture_output=True, text=True)
    if rev.returncode != 0 or st.returncode != 0:
        # An answer git could not give is not "clean and on its pin".
        sys.exit("git could not read %s (rev-parse %d, status %d): %s"
                 % (d, rev.returncode, st.returncode, (rev.stderr or st.stderr).strip()[:300]))
    head, dirty = rev.stdout.strip(), st.stdout.strip()
    if head != pin["sha"] or dirty:
        sys.exit("%s is not on its pin (head %s, pin %s%s); run tools/stress/fetch.sh"
                 % (d, head[:12], pin["sha"][:12], ", dirty" if dirty else ""))
    return d, pin


def scores(suite, record):
    """(score, sub_scores, detail) from what the page reported."""
    if suite == "jetstream" and record.jetstream_report:
        tests = next(iter(record.jetstream_report.values()))["tests"]
        sub = {name: t["metrics"]["Score"]["current"][0] for name, t in tests.items()}
        vals = [v for v in sub.values() if isinstance(v, (int, float)) and v > 0]
        geo = None
        if vals and len(vals) == len(sub):
            import math
            geo = math.exp(sum(math.log(v) for v in vals) / len(vals))
        return geo, sub, None
    r = record.result
    if not r:
        return None, {}, None
    if suite == "speedometer":
        metrics = r.get("metrics") or {}
        # Per-workload totals in ms (lower is better); the score is upstream's.
        sub = {k: v.get("mean") for k, v in metrics.items()
               if "/" not in k and "-" in k and v.get("unit") == "ms" and not k.startswith("Iteration-")}
        detail = {k: metrics[k] for k in ("Score", "Geomean", "Total") if k in metrics}
        return r.get("score"), sub, detail
    if suite == "motionmark":
        sub = {k: v.get("score") for k, v in (r.get("tests") or {}).items()}
        return r.get("score"), sub, {"lower": r.get("lower"), "upper": r.get("upper"), "fps": r.get("fps"),
                                     "tests": r.get("tests")}
    if suite == "control":
        return r.get("score"), {}, None
    return r.get("score"), r.get("tests") or {}, {"failedTest": r.get("failedTest")}


# The engine's running totals of frame spares (rustkit-engine refill_spare, SPARE-COST): one INFO line
# per spare built, "frames spare built: total N in M ms". The last one is the run's total.
SPARE_LINE = re.compile(r"frames spare built: total (\d+) in ([0-9.]+) ms")


def log_spares(path):
    """The record's `frame_spares`: {"built": N, "ms": M} from the engine log's last spare line, zeros when
    the log has none (no spare was built), None when there is no log to read."""
    try:
        text = pathlib.Path(path).read_text(errors="replace")
    except OSError:
        return None
    last = None
    for m in SPARE_LINE.finditer(text):
        last = m
    if last is None:
        return {"built": 0, "ms": 0.0}
    return {"built": int(last.group(1)), "ms": round(float(last.group(2)), 1)}


def log_memory_cut(path):
    """parity-capture's memory cap (`--max-rss-mb`, default 6144 MB) ends the process with exit code 0 and
    prints one JSON line, `{"status": "cut", "cut": "memory", "rss_mb": .., "max_rss_mb": ..}`, on stdout
    (this run's app.log). Without this the run reads as the app quitting: "exited", rc 0, no errors.
    {"rss_mb", "max_rss_mb"} from that line, or None. The line is the whole physical line: the same
    words inside a console record are the page's."""
    try:
        text = pathlib.Path(path).read_text(errors="replace")
    except OSError:
        return None
    for line in text.splitlines():
        if not line.startswith("{"):
            continue
        try:
            doc = json.loads(line)
        except ValueError:
            continue
        if isinstance(doc, dict) and doc.get("status") == "cut" and doc.get("cut") == "memory":
            return {"rss_mb": doc.get("rss_mb"), "max_rss_mb": doc.get("max_rss_mb")}
    return None


def log_findings(path):
    """Lines of the app's log that say why a page stopped (shapes only)."""
    try:
        text = re.sub(r"\x1b\[[0-9;]*m", "", pathlib.Path(path).read_text(errors="replace"))
    except OSError:
        return [], ""
    pat = re.compile(r"Script stopped|panicked|stack overflow|RuntimeLimit|uncatchable|SIGSEGV|SIGABRT|fatal runtime", re.I)
    hits = [line.strip()[:300] for line in text.splitlines() if pat.search(line)]
    return hits[:20], text[-1500:]


# A record of the engine's console log: a physical line that starts with the engine's own prefix (a
# timestamp, a level, the engine's open spans if any, then the console target), and what follows. The same words later on a line, or
# after another target, are text of that other line.
# Between the level and the target the engine's logger writes the spans that were open, `name{fields}:`
# each. Only the engine's own spans are allowed there, by name, with the fields they have (a view id, a
# count): a span this does not know, or one with any other text in its braces, is not the engine's prefix.
# The names are every span the engine's code opens (tests/test_stress.py reads them out of crates/ and
# holds this list to them: a span missing here would drop the records written inside it).
ENGINE_SPAN_NAMES = ("relayout", "render", "build_display_list", "build_layout_tree", "style_only_build", "layout_compute",
                     "renderer_execute", "get_surface_size", "get_surface_texture", "get_headless_texture_view")
ENGINE_SPAN = (r"(?:" + "|".join(ENGINE_SPAN_NAMES) + r")"
               r"(?:\{[a-z_]+=(?:EngineViewId\(\d+\)|\d+)(?: [a-z_]+=(?:EngineViewId\(\d+\)|\d+))*\})?")
ENGINE_CONSOLE_RECORD = re.compile(
    r"(?m)^\d{4}-\d\d-\d\dT[0-9:.]+Z[ \t]+(?:TRACE|DEBUG|INFO|WARN|ERROR)[ \t]+"
    r"(?:" + ENGINE_SPAN + r"(?::" + ENGINE_SPAN + r")*: )?hiwave::console: "
    r"((?:uncaught|unhandled rejection) .*)$")


def log_uncaught(path):
    """What the engine itself logged as uncaught (the app's console log: exceptions and rejections nothing
    handled, with where). The page-side reporter hears these only through the window's `error` and
    `unhandledrejection` events, so an engine that does not fire one for an exception leaves `errors`
    empty: this is the engine's own account, read from its log. An error the page cancelled is there too,
    as `uncaught (cancelled by the page) ...`. The reader matches the engine's line prefix
    (ENGINE_CONSOLE_RECORD). The first 20, 300 characters each."""
    try:
        text = re.sub(r"\x1b\[[0-9;]*m", "", pathlib.Path(path).read_text(errors="replace"))
    except OSError:
        return []
    hits = [m.group(1).strip()[:300] for m in ENGINE_CONSOLE_RECORD.finditer(text)]
    return hits[:20]


# The console target followed by an uncaught record's words, anywhere on a line.
CONSOLE_RECORD_WORDS = re.compile(r"hiwave::console: (?:uncaught|unhandled rejection) ")


def log_console_refused(path):
    """How many physical lines of the engine's log carry the console target and an uncaught record's
    words but are not a record to `log_uncaught` (the line does not start with the engine's own prefix).
    Such a line is a record written inside a span ENGINE_SPAN does not know, or other text that reads
    like one; either way the run record shows that something was left out. 0 when the log is missing."""
    try:
        text = re.sub(r"\x1b\[[0-9;]*m", "", pathlib.Path(path).read_text(errors="replace"))
    except OSError:
        return 0
    return sum(1 for line in text.split("\n")
               if CONSOLE_RECORD_WORDS.search(line) and not ENGINE_CONSOLE_RECORD.match(line))


def stage_split(engine, work):
    """The per-frame stage medians of a --frame-stages run (frame_stages.py), or why there are none."""
    if str(HERE) not in sys.path:
        sys.path.insert(0, str(HERE))
    import frame_stages
    try:
        if engine == "chrome":
            return frame_stages.chrome_summary(json.loads((work / "trace.json").read_text()))
        return frame_stages.hiwave_summary((work / "app.log").read_text(errors="replace"))
    except (OSError, ValueError, KeyError) as e:
        return {"error": "%s: %s" % (type(e).__name__, str(e)[:200])}


def process_rss_mb(pid):
    """Resident memory of `pid` in MB (a process this run started), or None. `ps -o rss=` reads KiB on
    macOS and Linux alike; the engine is one process (its threads share the number)."""
    try:
        out = subprocess.run(["ps", "-o", "rss=", "-p", str(int(pid))], capture_output=True, text=True, timeout=5).stdout
        return round(int(out.split()[0]) / 1024.0, 1)
    except (OSError, ValueError, IndexError, subprocess.SubprocessError):
        return None


def rss_probe_wanted(suite, engine):
    """Whether this run reads the engine's resident memory on each progress event (one `ps` launch each):
    JetStream's, whose `test` events are one per benchmark (a few dozen a run). Speedometer and MotionMark
    post progress by the hundreds inside timed runs, so they get no probe; Chrome is several processes."""
    return suite == "jetstream" and engine.startswith("hiwave")


def rss_growth(progress):
    """JS-HEAP-GROWTH: per test, the engine's resident MB when it started and what it held onto: the
    next test's start minus this one's (the last test has no next start, so no growth). A test's own
    growth is the difference between consecutive `test` events, so it includes what that test left
    behind, not its peak. [{"test", "t", "rss_mb", "grew_mb"}] in run order; events without a reading
    are left out."""
    starts = [p for p in progress if p.get("event") == "test" and isinstance(p.get("rss_mb"), (int, float))]
    rows = []
    for i, p in enumerate(starts):
        nxt = starts[i + 1]["rss_mb"] if i + 1 < len(starts) else None
        rows.append({"test": str(p.get("test")), "t": p.get("t"), "rss_mb": p["rss_mb"],
                     "grew_mb": None if nxt is None else round(nxt - p["rss_mb"], 1)})
    return rows


def frames_by_test(progress):
    """MotionMark: what each finished test measured (reporter.js `motionmarkFrames`), by test name."""
    return {str(p.get("test")): p["frames"] for p in progress if p.get("event") == "test-done" and p.get("frames")}


# The frame MotionMark draws in, in our 1280 px wide window (its `body.medium`: motionmark.js picks by the window's
# width). Another size is another amount of work.
MOTIONMARK_FRAME = [900, 600]


def frame_sizes(progress):
    """The test frame's box, viewport and canvas as reporter.js read them, by the test they were read at."""
    return {str(p.get("test")): p.get("size") for p in progress if p.get("event") == "frame-size"}


def not_comparable(suite, progress):
    """Why this MotionMark score can't be compared with others: a test whose frame did not have the expected size, or
    whose size was not read. None = every finished test drew in MOTIONMARK_FRAME, or another suite."""
    if suite != "motionmark":
        return None
    sizes = frame_sizes(progress)
    wrong = {}
    for test in [str(p.get("test")) for p in progress if p.get("event") == "test-done"]:
        seen = (sizes.get(test) or {}).get("viewport")
        if seen != MOTIONMARK_FRAME:
            why = "frame %dx%d, not %dx%d" % (*seen, *MOTIONMARK_FRAME) if seen else "frame size not read"
            wrong.setdefault(why, []).append(test)
    return "; ".join("%s: %s" % (why, ", ".join(tests)) for why, tests in wrong.items()) or None


def headless_events(path):
    """From parity-capture's event log: request hosts and script errors."""
    hosts, errors, unsupported = {}, [], {}
    try:
        lines = pathlib.Path(path).read_text(errors="replace").splitlines()
    except OSError:
        return None
    for line in lines:
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        blob = json.dumps(ev)
        for m in re.finditer(r'"url":\s*"(https?://[^"/]+)', blob):
            hosts[m.group(1)] = hosts.get(m.group(1), 0) + 1
        kind = str(ev.get("kind") or ev.get("type") or "")
        if "error" in kind.lower() and len(errors) < 40:
            errors.append(ev)
        if "unsupported" in kind.lower():
            key = str(ev.get("member") or ev.get("name") or ev.get("api") or blob[:120])
            unsupported[key] = unsupported.get(key, 0) + 1
    return {"request_origins": hosts,
            "non_loopback_origins": [h for h in hosts if urlsplit(h).hostname not in ("127.0.0.1", "localhost", "::1")],
            "script_errors": errors, "unsupported_apis": unsupported, "events": len(lines)}


# ── census2x (census2x.py has the pages' side) ─────────────────────────────

def keep_launch_log(work, n):
    """Before a census2x relaunch: keep the stopped launch's log as app-launch<n>.log, and clear the
    app's throwaway profile (start_hiwave makes a new one)."""
    for name in ("app.log", "seed.log"):
        f = work / name
        if f.is_file():
            f.rename(work / ("%s-launch%d.log" % (name[:-4], n)))
    shutil.rmtree(work / "profile", ignore_errors=True)


# How long a run waits for another live process's TIMED_LOCK before it refuses (HIWAVE_TIMED_LOCK_WAIT_S).
TIMED_LOCK_WAIT_S = 1800


def pid_alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def ancestors():
    """This process's parent, its parent, and so on (ps), to pid 1."""
    out, pid = set(), os.getppid()
    while pid > 1 and pid not in out:
        out.add(pid)
        r = subprocess.run(["ps", "-o", "ppid=", "-p", str(pid)], capture_output=True, text=True)
        try:
            pid = int(r.stdout.strip())
        except ValueError:
            break
    return out


def lock_holder():
    """(pid or None, the lock's text) of TIMED_LOCK, or None when there is none."""
    try:
        text = TIMED_LOCK.read_text()
    except FileNotFoundError:
        return None
    first = (text.split() or [""])[0]
    return (int(first) if first.isdigit() else None), text


def hold_timed_lock(name, wait_s=None, work=None):
    """TIMED_LOCK for this run ("<pid> <name>", as cargo-serial reads it), taken away at exit if it is still this
    process's. The text is written to a temp file and linked into place, so the lock never exists empty or half
    written. A lock another live process holds is never overwritten: this run waits for it up to `wait_s`
    (HIWAVE_TIMED_LOCK_WAIT_S, default TIMED_LOCK_WAIT_S) and then refuses (exit 2), saying which. A lock held by
    this process or one of its parents (a job that holds the lock around several runs) is run under, untouched.
    A lock whose holder is gone is stale and taken. A lock whose text is not "<pid> ..." (after a short grace for
    a shell writer between truncating and writing it) is left as it is and the run refuses, naming the file. On a
    refusal the run's `work` dir is removed."""
    import atexit
    if wait_s is None:
        wait_s = float(os.environ.get("HIWAVE_TIMED_LOCK_WAIT_S", TIMED_LOCK_WAIT_S))
    mine = "%d %s\n" % (os.getpid(), name)
    end = time.time() + wait_s
    said = False
    unreadable_since = None

    def refuse(why):
        print(why, file=sys.stderr)
        if work is not None:
            shutil.rmtree(work, ignore_errors=True)
        sys.exit(2)

    while True:
        try:
            TIMED_LOCK.parent.mkdir(parents=True, exist_ok=True)
            tmp = TIMED_LOCK.with_name(".%s.%d.tmp" % (TIMED_LOCK.name, os.getpid()))
            tmp.write_text(mine)
            try:
                os.link(str(tmp), str(TIMED_LOCK))
            finally:
                tmp.unlink()
            break
        except FileExistsError:
            held = lock_holder()
            if held is None:
                continue
            pid, text = held
            if pid is None:
                # Not "<pid> ...": nothing says whose it is, so it is neither stale nor ours. A shell writer
                # (`echo ... > lock`) can show it empty for a moment; past that it is left for a person.
                unreadable_since = unreadable_since or time.time()
                if time.time() - unreadable_since < 2.0:
                    time.sleep(0.2)
                    continue
                refuse("timed-run lock %s holds %r, not \"<pid> <name>\"; left as it is, not run (remove it by "
                       "hand if no timed run is going)" % (TIMED_LOCK, text[:80]))
            unreadable_since = None
            if pid == os.getpid() or pid in ancestors():
                print("timed-run lock held by pid %d (this run or a parent: %s); running under it"
                      % (pid, text.strip()), file=sys.stderr)
                return
            if not pid_alive(pid):
                print("timed-run lock stale (%s); taking it" % text.strip(), file=sys.stderr)
                try:
                    if TIMED_LOCK.read_text() == text:
                        TIMED_LOCK.unlink()
                except OSError:
                    pass
                continue
            if time.time() >= end:
                refuse("timed-run lock held by live pid %d (%s) after waiting %.0f s; not run"
                       % (pid, text.strip(), wait_s))
            if not said:
                print("timed-run lock held by live pid %d (%s); waiting up to %.0f s"
                      % (pid, text.strip(), wait_s), file=sys.stderr)
                said = True
            time.sleep(min(5.0, max(0.1, end - time.time())))
        except OSError:
            return

    def release():
        try:
            if TIMED_LOCK.read_text() == mine:
                TIMED_LOCK.unlink()
        except OSError:
            pass
    atexit.register(release)


def ci_overlap(t0, t1):
    """CI-OVERLAP-DETECT: the CI jobs whose run met [t0, t1], from the runners' own job records
    (ci_windows.py, HIWAVE_CI_DIAG); [] for none, None when the records could not all be read or the check failed
    in any way (not checked: never raised, so the record is still written)."""
    try:
        return ci_windows.overlapping(None, t0, t1)
    except ci_windows.NotChecked as e:
        print("CI NOT CHECKED: %s; report.py does not score this run" % e, file=sys.stderr)
        return None
    except Exception as e:  # noqa: BLE001  after a measurement nothing here may end the run: keep the record
        print("CI NOT CHECKED: the check failed (%s: %s); report.py does not score this run"
              % (type(e).__name__, e), file=sys.stderr)
        return None


def ci_fields(hits):
    """The record's CI fields from ci_overlap's hits: `ci_overlap` the jobs that ran beside the run for
    ci_windows.MIN_OVERLAP_S or more ([] none, None not checked), `ci_short` the shorter ones, a note that does not
    unscore the run (NIGHTLY-CONTAM-MIN)."""
    if hits is None:
        return {"ci_overlap": None, "ci_short": []}
    counted, short = ci_windows.split(hits)
    return {"ci_overlap": counted, "ci_short": short}


def browser_build(engine, binary, bin_sha):
    if engine == "ladybird":
        build = ladybird_build(binary)
        return "ladybird %s %s" % ((build["commit"] or "unknown")[:12], build.get("preset") or "") if build["commit"] \
            else "ladybird %s (no build receipt)" % bin_sha[:12]
    if engine != "chrome":
        return bin_sha
    try:
        r = subprocess.run([str(binary), "--version"], capture_output=True, text=True, timeout=20)
        return (r.stdout.strip() or bin_sha)[:120]
    except (OSError, subprocess.SubprocessError):
        return bin_sha


def census2x_ab(args):
    """--ab BASE HEAD: quick runs of the two binaries, interleaved by round (base first in odd rounds,
    head first in even ones), each a run of this script; then one census2x_ab_<stamp>.json with the
    per-page and per-phase deltas (head - base, ms) and, with --chrome-ref, the score delta."""
    out = pathlib.Path(args.out or suites_dir().parent / "stress-runs")
    out.mkdir(parents=True, exist_ok=True)
    arms = {"base": pathlib.Path(args.ab[0]).resolve(), "head": pathlib.Path(args.ab[1]).resolve()}
    for b in arms.values():
        if not b.is_file():
            print("no binary at %s; not run" % b, file=sys.stderr)
            return 2
    passthrough = ["--suite", "census2x", "--engine", args.engine, "--out", str(out), "--quick",
                   "--max-load", str(args.max_load), "--load-wait", str(args.load_wait), "--lock-wait", str(args.lock_wait)]
    for e in args.env:
        passthrough += ["--env", e]
    for o in args.only or []:
        passthrough += ["--only", o]
    if args.chrome_ref:
        passthrough += ["--chrome-ref", args.chrome_ref]
    results = {"base": [], "head": []}
    files = {"base": [], "head": []}
    for r in range(args.rounds):
        order = ["base", "head"] if r % 2 == 0 else ["head", "base"]
        for arm in order:
            before = set(out.glob("census2x_%s_*.json" % args.engine))
            label = "%s-%s" % (arm, sha1(arms[arm])[:8])
            rc = subprocess.run([sys.executable, str(pathlib.Path(__file__).resolve()), "--binary", str(arms[arm]),
                                 "--label", label] + passthrough).returncode
            new = sorted(set(out.glob("census2x_%s_*.json" % args.engine)) - before)
            if rc == 2 or not new:
                print("census2x --ab: the %s arm's round %d did not run (exit %d)" % (arm, r + 1, rc), file=sys.stderr)
                return 2 if rc == 2 else 1
            res = json.loads(new[-1].read_text())
            results[arm].append(res)
            files[arm].append(new[-1].name)
            first = (results["base"] or results["head"])[0]["summary"]
            differ = [k for k in ("page_set", "page_set_tree") if res["summary"].get(k) != first.get(k)]
            if differ:
                # Every arm and round must run the same pages from the same source, or the delta is the pages'.
                print("census2x --ab: the %s arm's round %d ran %s; the first run had %s; not compared (%s)"
                      % (arm, r + 1, ", ".join("%s %s" % (k, str(res["summary"].get(k))[:16]) for k in differ),
                         ", ".join("%s %s" % (k, str(first.get(k))[:16]) for k in differ), new[-1].name),
                      file=sys.stderr)
                return 2
    chrome_ref = c2x.load_chrome_ref(args.chrome_ref, results["base"][0]["summary"]["page_set"]) if args.chrome_ref else None
    ab = c2x.ab_result(results["base"], results["head"], chrome_ref)
    stamp = datetime.datetime.now().strftime("%Y%m%dT%H%M%S")
    path = out / ("census2x_ab_%s.json" % stamp)
    doc = {"summary": dict(ab["summary"], engine=args.engine, base=str(arms["base"].name), head=str(arms["head"].name),
                           rounds=args.rounds, page_set=results["base"][0]["summary"]["page_set"]),
           "phase_delta": ab["phase_delta"], "runs": files}
    path.write_text(json.dumps(doc, indent=1) + "\n")
    print("census2x --ab: score delta %s, %d page(s) broken in an arm -> %s"
          % (ab["summary"]["score_delta"], len(ab["summary"]["broken"]), path))
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--suite", required=True, choices=sorted(SUITE))
    ap.add_argument("--engine", required=True, choices=["hiwave", "hiwave-headless", "chrome", "ladybird"])
    ap.add_argument("--binary", help="hiwave, parity-capture, Chrome for Testing or Ladybird executable (required but with --ab; "
                         "ladybird: default $%s)" % LADYBIRD_ENV)
    ap.add_argument("--label", help="name for this binary in reports (default: its sha1's first 8)")
    ap.add_argument("--out", help="folder for the run records (default: stress-runs beside $STRESS_SUITES)")
    ap.add_argument("--timeout", type=int, help="wall limit for the run, seconds")
    ap.add_argument("--stall", type=int, help="seconds with nothing from the page before the run is called hung")
    ap.add_argument("--only", action="append", help="one workload/subtest (repeatable); a partial run, never a suite score")
    ap.add_argument("--iterations", type=int, help="speedometer iterationCount (default: upstream's 10); partial")
    ap.add_argument("--skip", action="append", default=[],
                    help="jetstream: leave out this test or group (repeatable; e.g. WSL), run the rest in the "
                         "driver's own order; partial")
    ap.add_argument("--test-interval", type=int, help="motionmark --only: seconds per subtest (default 30)")
    ap.add_argument("--complexity", type=int,
                    help="motionmark --only: hold the subtest at this complexity (the suite's fixed controller) "
                         "instead of the ramp; partial")
    ap.add_argument("--max-rss-mb", type=int,
                    help="hiwave-headless: parity-capture's memory cap in MB (its own default is 6144; 0 = off). Past "
                         "it the engine ends itself with exit 0; the record's `engine_cut` says so")
    ap.add_argument("--frame-stages", action="store_true",
                    help="per-frame stage split: hiwave-headless prints a stage line per live turn, chrome writes "
                         "its own trace; the record's `stage_split` has the per-frame medians (frame_stages.py)")
    ap.add_argument("--trace", action="store_true", help="report every subtest start (more requests; for finding a hang)")
    ap.add_argument("--headed", action="store_true", help="chrome: a visible window (takes the real-window lock)")
    ap.add_argument("--lock-wait", type=int, default=1200, help="seconds to wait for the lock and for an idle seat")
    ap.add_argument("--max-load", type=float, default=SCORE_LOAD,
                    help="start only below this 1-minute load (default %.0f, where a score counts; at most %.0f, "
                         "for runs that only look for where a suite stops)" % (SCORE_LOAD, START_LOAD))
    ap.add_argument("--load-wait", type=int, default=1800, help="seconds to wait for the load to come down")
    ap.add_argument("--env", action="append", default=[], help="KEY=VALUE for the engine process (repeatable)")
    ap.add_argument("--until-exit", action="store_true",
                    help="hiwave-headless: never stop the engine early, so its event log (requests, script errors) is written")
    ap.add_argument("--keep", action="store_true", help="keep the work directory (profile, logs)")
    c2 = ap.add_argument_group("census2x (docs/design/CENSUS2X_BENCH.md)")
    modes = c2.add_mutually_exclusive_group()
    modes.add_argument("--quick", action="store_true",
                       help="census2x: 1x and 2x, %d iterations (the default)" % c2x.ITERATIONS["quick"])
    modes.add_argument("--full", action="store_true",
                       help="census2x: every scale, %d iterations" % c2x.ITERATIONS["full"])
    modes.add_argument("--counters", action="store_true",
                       help="census2x, HiWave only: one pass at 1x with HIWAVE_BENCH_HOOKS=1, each page top-level; "
                            "its times are not timed-run times and never scored")
    c2.add_argument("--chrome-ref", metavar="FILE",
                    help="census2x: a chrome census2x result to score against (refused, exit 2, if its page set "
                         "is not this run's)")
    c2.add_argument("--ab", nargs=2, metavar=("BASE", "HEAD"),
                    help="census2x: two HiWave binaries, quick runs interleaved (--rounds), a delta per page and phase")
    c2.add_argument("--rounds", type=int, default=2, help="--ab: rounds, each running both arms (order alternates)")
    ap.add_argument("--round", type=int, help="the round of a paired session (tools/stress/paired.py): report.py "
                                               "--paired pairs the base and candidate runs of the same round")
    args = ap.parse_args()
    if args.suite != "census2x" and (args.quick or args.full or args.counters or args.chrome_ref or args.ab):
        sys.exit("--quick/--full/--counters/--chrome-ref/--ab are census2x options")
    if args.suite == "census2x":
        args.c2x_mode = "full" if args.full else "counters" if args.counters else "quick"
        if args.engine == "chrome" and (args.counters or args.chrome_ref or args.ab):
            print("census2x: --counters, --chrome-ref and --ab are for the HiWave engines", file=sys.stderr)
            return 2
        if args.engine == "ladybird" and (args.counters or args.ab):
            print("census2x: --counters and --ab are for the HiWave engines", file=sys.stderr)
            return 2
        if args.ab:
            if args.rounds < 1:
                print("census2x --ab: --rounds %d; at least 1" % args.rounds, file=sys.stderr)
                return 2
            return census2x_ab(args)
        if args.counters:
            # The hook reads the work counters, which are on only with RUSTKIT_WORK_COUNTERS=1.
            args.env = list(args.env) + ["HIWAVE_BENCH_HOOKS=1", "RUSTKIT_WORK_COUNTERS=1"]
    if not args.binary and args.engine == "ladybird":
        args.binary = os.environ.get(LADYBIRD_ENV)
        if not args.binary:
            sys.exit("--binary is required (ladybird: or set %s to the executable)" % LADYBIRD_ENV)
    if not args.binary:
        sys.exit("--binary is required")
    if args.engine == "ladybird" and (args.headed or args.frame_stages or args.until_exit or args.max_rss_mb is not None):
        sys.exit("--headed, --frame-stages, --until-exit and --max-rss-mb are not for ladybird")

    if args.complexity is not None and not (args.suite == "motionmark" and args.only):
        sys.exit("--complexity is for one motionmark subtest (--only)")
    if args.skip and (args.suite != "jetstream" or args.only):
        sys.exit("--skip is for a jetstream run of the whole suite (not with --only)")
    if args.frame_stages and args.engine == "hiwave":
        sys.exit("--frame-stages: the app has no per-turn stage line yet; use hiwave-headless (the real window's "
                 "present cost is the real-window pass's to measure)")
    asked = dict(kv.split("=", 1) for kv in args.env)
    if TURN_BUDGET_ENV in asked:
        # Through --env it would reach the app unrecorded: no flag, no raised-budget line, no clamp.
        sys.exit("%s is not a --env variable: set it in the environment of this command (%s=<ms> python3 "
                 "tools/stress/run.py ...), which records it in the run" % (TURN_BUDGET_ENV, TURN_BUDGET_ENV))
    extra_env = suite_env(args.suite, asked)
    turn_budget = turn_budget_ms()
    if turn_budget is not None:
        if args.engine in ("chrome", "ladybird"):
            sys.exit("%s is for the HiWave engines only (%s has no such watchdog)"
                     % (TURN_BUDGET_ENV, "Chrome" if args.engine == "chrome" else "Ladybird"))
        if args.engine == "hiwave" and turn_budget > APP_TURN_BUDGET_MAX_MS:
            sys.exit("%s is at most %d ms for the app (it ignores more), not %d"
                     % (TURN_BUDGET_ENV, APP_TURN_BUDGET_MAX_MS, turn_budget))
        print("TURN BUDGET RAISED: the live turn's script watchdog is %d ms, not the engine's %d (%s): "
              "this run finds blockers; its score is not a default-engine score and report.py keeps it apart"
              % (turn_budget, ENGINE_TURN_BUDGET_MS, TURN_BUDGET_ENV), file=sys.stderr)
    binary = pathlib.Path(args.binary).resolve()
    if not binary.is_file():
        sys.exit("no binary at %s" % binary)
    if args.suite != "control" or not args.out:
        suites_dir()   # stops here without $STRESS_SUITES, not after the wait for a quiet machine
    max_load = min(args.max_load, START_LOAD)
    if not wait_for_load(max_load, args.load_wait):
        now = load_avg()[0]
        if now == float("inf"):
            # Windows: Win32_Processor.LoadPercentage gave no number (some VMs do not report it).
            print("the load is unreadable on this host (no Win32_Processor.LoadPercentage); not run",
                  file=sys.stderr)
        else:
            print("1-minute load %.1f stayed at or above %.1f for %d s; not run"
                  % (now, max_load, args.load_wait), file=sys.stderr)
        return 2
    root, pin = check_pin(args.suite)
    census, chrome_ref = None, None
    if args.suite == "census2x":
        manifest = pin.pop("manifest")
        files, iterations = c2x.plan(manifest, args.c2x_mode, args.only)
        if not files:
            sys.exit("census2x: --only %s matches no page (pages: %s)"
                     % (",".join(args.only), ", ".join(sorted({p["page"] for p in manifest["pages"]}))))
        args.c2x_files, args.c2x_iterations = files, iterations
        if args.chrome_ref:
            try:
                chrome_ref = c2x.load_chrome_ref(args.chrome_ref, pin["sha"])
            except (c2x.RefusedRef, OSError, ValueError) as e:
                print("census2x: %s; not run" % e, file=sys.stderr)
                return 2
        census = args.c2x_launches = c2x.Launches(files, iterations, args.c2x_mode)
    limit = args.timeout or SUITE[args.suite]["timeout"]
    if turn_budget is not None and turn_budget > limit * 1000:
        # No turn can outlast the run itself.
        turn_budget = limit * 1000
        print("TURN BUDGET RAISED: clamped to the run's wall limit, %d ms" % turn_budget, file=sys.stderr)
    # After the clamp: the record's flags are what the engine is started with.
    flags = engine_flags(args.engine, extra_env, turn_budget=turn_budget)
    stall = args.stall or SUITE[args.suite]["stall"]
    # Chrome's trace covers the load, the warm-up and the interval with some to spare.
    trace_seconds = (args.test_interval or 30) + 20
    out = pathlib.Path(args.out or suites_dir().parent / "stress-runs")
    out.mkdir(parents=True, exist_ok=True)
    bin_sha = sha1(binary)
    label = args.label or bin_sha[:8]
    stamp = datetime.datetime.now().strftime("%Y%m%dT%H%M%S")
    name = "%s_%s_%s_%s" % (args.suite, args.engine, label, stamp)
    work = pathlib.Path(tempfile.mkdtemp(prefix="stress-" + name + "-"))
    hold_timed_lock(name, work=work)

    record = Record()
    inject = runner_inject(args)
    pages = {SUITE[args.suite]["page"], "/MotionMark/developer.html", "/MotionMark/", "/"} if args.suite == "motionmark" \
        else {SUITE[args.suite]["page"], "/"}
    pages = {p for p in pages if (root / p.lstrip("/")).is_file()}
    httpd = Server(("127.0.0.1", 0), make_handler(root, record, pages, inject))
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    base = "http://127.0.0.1:%d" % httpd.server_address[1]
    url = runner_url(base, args.suite, args)

    visible = args.engine == "hiwave" or (args.engine == "chrome" and args.headed)
    sink = Sink() if args.engine == "chrome" else None
    handle = None
    watch, watch_peers = None, []
    tree_pids = set()  # every process of the run's tree seen (the socket watch's samples, the handle's pids)
    status, exit_code = "not-started", None

    def bail(signum, frame):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, bail)
    if hasattr(signal, "SIGHUP"):
        signal.signal(signal.SIGHUP, bail)
    load_before = load_avg()
    started = time.time()
    try:
        with (WindowLock(limit + 60, args.lock_wait) if visible else NoLock()) as lock:
            try:
                refused = None
                if not wait_for_load(max_load, args.load_wait):
                    refused = "load rose to %.1f while waiting for the window" % load_avg()[0]
                else:
                    try:
                        lock.clear_to_launch()
                    except SystemExit as e:
                        refused = str(e)
                if refused:
                    print("%s; not run" % refused.replace("; not run", ""), file=sys.stderr)
                    httpd.shutdown()
                    shutil.rmtree(work, ignore_errors=True)
                    sys.exit(2)  # the lock is released on the way out
                load_before = load_avg()
                started = time.time()
                record.t0 = record.last = started
                while True:
                    if args.engine != "chrome":
                        watch = SocketWatch(tree=args.engine == "ladybird")
                    if args.engine == "hiwave":
                        try:
                            handle = start_hiwave(binary, url, work, extra_env, watch.add, turn_budget)
                        except NotOffline as e:
                            print("%s; not run" % e, file=sys.stderr)
                            watch.close()
                            httpd.shutdown()
                            shutil.rmtree(work, ignore_errors=True)
                            sys.exit(2)
                        if census is None or census.launches == 0:
                            record.t0 = record.last = started = time.time()
                    elif args.engine == "hiwave-headless":
                        handle = start_headless(binary, url, work, limit, extra_env, turn_budget, args.frame_stages, args.max_rss_mb)
                        watch.add(handle.proc.pid)
                    elif args.engine == "ladybird":
                        handle = start_ladybird(binary, url, work)
                        watch.add(handle.proc.pid)
                    else:
                        trace = (work / "trace.json", trace_seconds) if args.frame_stages else None
                        handle = start_chrome(binary, url, work, args.headed, sink, trace)
                    status = "running"
                    if rss_probe_wanted(args.suite, args.engine):
                        record.rss_probe = lambda pid=handle.proc.pid: process_rss_mb(pid)
                    # --until-exit (headless): parity-capture writes its event log
                    # when its live window (--timeout) ends, so let it end.
                    until_exit = args.until_exit and args.engine == "hiwave-headless"
                    verdict = None
                    while True:
                        time.sleep(0.5)
                        if not handle.alive():
                            status = verdict or "exited"
                            break
                        if verdict is None and (record.result is not None or record.jetstream_report is not None):
                            time.sleep(1.0)  # let /report or the result's twin arrive
                            failed = bool(record.result and record.result.get("failed")) and not record.jetstream_report
                            verdict = "failed" if failed else "ok"
                        if verdict is None and time.time() - started > limit and not until_exit:
                            verdict = "timeout"
                        if verdict is None and time.time() - record.last > stall:
                            verdict = "hung"
                        if until_exit and time.time() - started < limit + 150:
                            continue
                        if verdict:
                            status = verdict
                            break
                    if args.frame_stages and args.engine == "chrome" and handle is not None and handle.alive():
                        # The trace is written when its duration ends, after the result.
                        await_file(work / "trace.json", started + trace_seconds + 60)
                    if census is None or status not in ("hung", "exited", "ok"):
                        break
                    # census2x: the next engine launch (census2x.Launches), if any. A page that hung or took
                    # the engine down is named, and its launch goes on from the next run.
                    if status in ("hung", "exited"):
                        print("census2x: %s; going on from the next run" % status, file=sys.stderr)
                    if not census.after(status, record.progress):
                        break
                    if watch is not None:
                        tree_pids |= watch.seen
                    tree_pids |= handle_pids(handle)
                    watch_peers = (watch_peers or []) + (watch.close() if watch is not None else [])
                    watch = None
                    exit_code = handle.stop()
                    keep_launch_log(work, census.launches)
                    handle = None
                    record.result = None
                    record.last = time.time()
                    url = runner_url(base, args.suite, args)
            except KeyboardInterrupt:
                status = "interrupted"
            finally:
                if watch is not None:
                    tree_pids |= watch.seen
                    watch_peers = (watch_peers or []) + watch.close()
                if handle is not None:
                    tree_pids |= handle_pids(handle)
                    exit_code = handle.stop()
    finally:
        httpd.shutdown()

    ended = time.time()
    wall = round(ended - started, 1)
    # Read now, from the runners' records: a CI job of a few seconds between two samples of a watcher is still
    # there (CI-OVERLAP-DETECT). report.py keeps such a run's record but not its score.
    ci = ci_fields(ci_overlap(started, ended))
    ci_jobs = ci["ci_overlap"]
    score, sub, detail = scores(args.suite, record)
    partial = bool(args.only or args.skip or args.iterations or args.test_interval or args.complexity is not None) \
        or args.suite == "control"
    c2_summary = c2_detail = None
    if census is not None:
        if status in ("hung", "exited", "ok") and census.complete:
            status = "ok"  # the last run hung or crashed, and that page says so
        meta = {"engine": args.engine, "label": args.label or bin_sha[:8], "build": browser_build(args.engine, binary, bin_sha),
                "page_set": pin["sha"], "page_set_tree": pin.get("tree"), "mode": args.c2x_mode,
                "machine": os.environ.get("STRESS_MACHINE") or "%s, %d cpus" % (platform.machine(), os.cpu_count() or 0),
                "started": datetime.datetime.fromtimestamp(started).astimezone().isoformat(timespec="seconds")}
        c2_summary, c2_detail = c2x.build_result(args.c2x_files, args.c2x_iterations, record.progress, census.lost,
                                                 meta, chrome_ref, args.chrome_ref, census.first_in_launch)
        score, sub, detail = c2_summary["score"], c2_summary["totals"], None
    elif status == "ok" and score is None:
        status = "failed"
    findings, tail = log_findings(work / "app.log") if handle is not None else ([], "")
    # Offline is a condition of the run, not a note on it: anything seen
    # leaving this machine makes the run invalid and its score is dropped.
    events = headless_events(work / "events.jsonl") if args.engine == "hiwave-headless" else None
    log_hosts = sorted(set(log_off_machine(work / "app.log") + log_off_machine(work / "seed.log"))) \
        if args.engine != "chrome" else []
    # The sandbox's own deny log (#1999 follow-up): every sandboxed engine, over the whole run, the run's tree only.
    denials, deny_log_read = (deny_log_check(started, time.time(), tree_pids, work)
                              if SANDBOXED and args.engine != "chrome" and tree_pids else (None, False))
    left = off_machine(args.engine, sink, watch_peers, log_hosts, events, denials)
    if args.engine.startswith("hiwave") and handle is not None:
        # (Ladybird keeps no request log: the sandbox and the socket watch are its checks.)
        try:
            text = re.sub(r"\x1b\[[0-9;]*m", "", (work / "app.log").read_text(errors="replace"))
        except OSError:
            text = ""
        why = unobserved(args.engine, text, url)
        if why:
            left["unobserved"] = why
    if watch is not None and handle is not None and watch.samples == 0:
        # No socket sample ever answered: the run was not observed, and an
        # unobserved run is not an offline one.
        left.setdefault("unobserved", []).append("0 of %d socket samples answered" % watch.failed)
    discarded_score = None
    if left:
        status, discarded_score, score = "invalid", score, None
    run = {
        "schema": 1,
        "suite": args.suite,
        "suite_version": pin["version"],
        "suite_sha": pin["sha"],
        "engine": args.engine,
        "headed": bool(visible),
        "binary": str(binary),
        "binary_sha1": bin_sha,
        "label": label,
        "round": args.round,
        "url": url.replace(base, "http://127.0.0.1:<port>"),
        "complexity": args.complexity,
        "skipped": args.skip,
        "partial": partial,
        "status": status,
        "score": score,
        "sub_scores": sub,
        "detail": detail,
        "wall_s": wall,
        "load_avg_before": finite_load(load_before),
        "load_valid": load_before[0] < SCORE_LOAD,
        "load_avg_after": finite_load(load_avg()),
        # The CI jobs that ran in this run's window for ci_windows.MIN_OVERLAP_S or more ([] none; null: the
        # runners' records were not read), and the shorter ones, a note only.
        "ci_overlap": ci_jobs,
        "ci_short": ci["ci_short"],
        "started": datetime.datetime.fromtimestamp(started).astimezone().isoformat(timespec="seconds"),
        "exit_code": exit_code,
        "errors": record.errors,
        "progress_count": len(record.progress),
        "last_progress": record.progress[-6:],
        "requests": record.requests,
        "last_request": record.last_path,
        "seconds_since_last_request": round(time.time() - record.last, 1),
        "not_found": record.not_found,
        "done_get_score": record.done_score,
        "log_findings": findings,
        # Uncaught exceptions and rejections in the engine's own log (the app's console log).
        "engine_errors": log_uncaught(work / "app.log") if handle is not None else [],
        # The engine's own memory cap ended the process (exit 0): not the app quitting, not the page's end.
        "engine_cut": log_memory_cut(work / "app.log") if handle is not None and args.engine == "hiwave-headless" else None,
        "frame_spares": log_spares(work / "app.log") if handle is not None and args.engine.startswith("hiwave") else None,
        # Console lines that read like such a record but not behind the engine's own prefix: left out
        # of `engine_errors`, counted here. Not zero = a record was dropped or imitated; read the log.
        "engine_errors_refused": log_console_refused(work / "app.log") if handle is not None else 0,
        # MotionMark: frames by complexity for each finished test.
        "frames": frames_by_test(record.progress),
        "frame_sizes": frame_sizes(record.progress),
        "not_comparable": not_comparable(args.suite, record.progress),
        "rss_by_test": rss_growth(record.progress),
        "off_machine": left,
        "discarded_score": discarded_score,
        # Every HIWAVE_ variable the engine was started with (the suite's own, --env, the shell's).
        "engine_flags": flags,
        # Set only when the run raised the live-turn watchdog (HIWAVE_STRESS_TURN_BUDGET_MS).
        "live_turn_budget_ms": turn_budget,
        "offline_checks": (["sink_proxy"] if sink is not None else
                           (["loopback-only sandbox"] if SANDBOXED else [])
                           + (["sandbox deny log (canary seen)"] if deny_log_read else [])
                           + [
                            "sockets (%d samples, %d failed)" % ((watch.samples, watch.failed) if watch else (0, 0)),
                            "engine_log_urls"]
                           + (["event_log_origins"] if events else [])),
        "host": host_info(),
    }
    if census is not None:
        # The flat summary block first (its keys are a contract: census2x.py), the detail after.
        run = dict({"summary": c2_summary}, **run)
        run["census2x"] = c2_detail
        run["census2x_launches"] = census.launches
        run["census2x_abandoned"] = census.abandoned
    if status not in ("ok",):
        run["log_tail"] = tail
    if args.engine == "ladybird":
        # The commit and build flags the score belongs to (STRESS-LADYBIRD-ARM), and what it was started with.
        run["ladybird_build"] = ladybird_build(binary)
        run["engine_args"] = LADYBIRD_ARGS
    if sink is not None:
        # Chrome asks these for itself (sign-in, component updates, autofill)
        # whatever page is open. The sink refused them, so they did not
        # leave the machine either; anything else it saw is the page's.
        run["browser_own_requests"] = [h for h in sorted(set(sink.hosts)) if h.split(" ")[-1] in CHROME_OWN_HOSTS]
    if args.frame_stages:
        run["stage_split"] = stage_split(args.engine, work)
    # The horizon the run's engine had (headless_argv; the app's webview). A HiWave record without the
    # field is from before TOPLEVEL-CLOCK-REAL: its top-level page clock jumped at the load (5 s).
    horizon = timer_horizon_ms(args.engine)
    if horizon is not None:
        run["timer_horizon_ms"] = horizon
    if args.engine == "hiwave-headless":
        run["headless_events"] = events
        run["live_pacing"] = headless_pacing(binary)
        flight = flight_summary(work / "flight.jsonl")
        if flight is not None:
            # Kept beside the record (keep_work, below), whatever the run.
            flight["path"] = "%s.work/%s" % (name, flight["path"])
            run["flight"] = flight
    path = out / (name + ".json")
    path.write_text(json.dumps(run, indent=1) + "\n")
    if c2_summary is not None:
        print(c2x.verdict_line(c2_summary))
    if left:
        print("INVALID: this run was not offline: %s" % json.dumps(left), file=sys.stderr)
    if ci_jobs:
        print("CI OVERLAP: %s; report.py does not score this run"
              % "; ".join(ci_windows.describe(j) for j in ci_jobs), file=sys.stderr)
    if ci["ci_short"]:
        print("CI note (under %d s, run kept): %s" % (ci_windows.MIN_OVERLAP_S,
              "; ".join(ci_windows.describe(j) for j in ci["ci_short"])), file=sys.stderr)
    keep_work(work, out, name, args.keep or status != "ok" or args.frame_stages)
    shutil.rmtree(work, ignore_errors=True)
    cut = run.get("engine_cut")
    cut_note = "" if not cut else (" (ENGINE MEMORY CAP: resident %s MB over the %s MB cap; raise it with --max-rss-mb)"
                                   % (cut["rss_mb"], cut["max_rss_mb"]))
    print("%s %s %s: %s%s%s%s score=%s wall=%ss errors=%d engine_errors=%d%s -> %s"
          % (args.suite, args.engine, label, status, "" if run["load_valid"] else " (load %.1f: score not valid)" % load_before[0],
             "" if turn_budget is None else " (TURN BUDGET RAISED to %d ms: not a default-engine score)" % turn_budget, cut_note,
             "%.2f" % score if isinstance(score, (int, float)) else score, wall, len(record.errors),
             len(run["engine_errors"]),
             " engine_errors_refused=%d" % run["engine_errors_refused"] if run["engine_errors_refused"] else "", path))
    return 0 if status == "ok" else 1


if __name__ == "__main__":
    sys.exit(main())
