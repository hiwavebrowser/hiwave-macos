"""The stress harness without a browser: the landing rule, the server's half
of the page channel, and the score readers.

    python3 -m pytest tools/stress/tests -q
"""

import json
import os
import pathlib
import re
import subprocess
import sys
import threading
import time
import urllib.request

import pytest
from http.server import ThreadingHTTPServer

HERE = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))

import run  # noqa: E402


def record(tmp, suite, label, score, n, status="ok", partial=False, load=2.0, budget=None, low_fps=None, complexity=None):
    r = {"schema": 1, "suite": suite, "engine": "hiwave", "label": label, "status": status, "score": score,
         "partial": partial, "binary_sha1": label * 5, "suite_sha": "0" * 40, "wall_s": 60.0,
         "load_avg_before": [load, 2.0, 2.0], "sub_scores": {}, "live_turn_budget_ms": budget,
         # An app record from after TOPLEVEL-CLOCK-REAL (run.timer_horizon_ms).
         "timer_horizon_ms": 0}
    if low_fps is not None:
        # reporter.js's MotionMark frames: the ramp's complexity steps, lowest first.
        r["frames"] = {"Multiply": {"steps": [{"from": 1, "to": 5, "fps": low_fps}, {"from": 5, "to": 40, "fps": low_fps - 5}]}}
        r["complexity"] = complexity
    (tmp / ("%s_%s_%d.json" % (suite, label, n))).write_text(json.dumps(r))


def compare(tmp, *extra):
    p = subprocess.run([sys.executable, str(HERE / "report.py"), "--compare", "base", "cand", "--json", str(tmp), *extra],
                       capture_output=True, text=True)
    return p.returncode, {r["suite"]: r for r in json.loads(p.stdout)}


def test_a_drop_past_the_floor_is_a_regression(tmp_path):
    for i, s in enumerate([100.0, 100.5, 101.0]):
        record(tmp_path, "speedometer", "base", s, i)
    for i, s in enumerate([96.0, 96.5, 97.0]):  # median -4.0 %, base spread 1 %
        record(tmp_path, "speedometer", "cand", s, i)
    code, rows = compare(tmp_path)
    assert code == 1 and rows["speedometer"]["verdict"] == "REGRESSION", rows
    assert rows["speedometer"]["threshold_pct"] == 3.0


def test_a_drop_inside_the_bases_own_spread_is_noise(tmp_path):
    for i, s in enumerate([95.0, 100.0, 104.0]):  # spread 9 %
        record(tmp_path, "motionmark", "base", s, i)
    for i, s in enumerate([93.0, 94.0, 95.0]):  # median -6 %
        record(tmp_path, "motionmark", "cand", s, i)
    code, rows = compare(tmp_path)
    assert code == 0 and rows["motionmark"]["verdict"] == "within noise", rows
    assert abs(rows["motionmark"]["threshold_pct"] - 9.0) < 1e-9


def test_a_candidate_that_stops_scoring_is_a_regression(tmp_path):
    record(tmp_path, "jetstream", "base", 50.0, 0)
    record(tmp_path, "jetstream", "cand", None, 0, status="hung")
    code, rows = compare(tmp_path)
    assert code == 1 and rows["jetstream"]["verdict"].startswith("REGRESSION"), rows


def test_partial_runs_never_enter_a_full_comparison(tmp_path):
    record(tmp_path, "speedometer", "base", 100.0, 0)
    record(tmp_path, "speedometer", "cand", 100.0, 0)
    record(tmp_path, "speedometer", "cand", 10.0, 1, partial=True)
    code, rows = compare(tmp_path)
    assert code == 0 and rows["speedometer"]["cand"]["n"] == 1, rows


def test_a_run_started_under_load_keeps_its_record_but_not_its_score(tmp_path):
    record(tmp_path, "speedometer", "base", 100.0, 0)
    record(tmp_path, "speedometer", "cand", 100.0, 0)
    record(tmp_path, "speedometer", "cand", 50.0, 1, load=3.0)  # started at load 3: discarded
    code, rows = compare(tmp_path)
    assert code == 0 and rows["speedometer"]["cand"]["n"] == 1 and rows["speedometer"]["cand"]["discarded"] == 1, rows


def test_nothing_starts_at_or_above_the_load_limit(monkeypatch):
    monkeypatch.setattr(run, "load_avg", lambda: (6.5, 6.0, 6.0))
    assert run.wait_for_load(run.START_LOAD, 0) is False
    monkeypatch.setattr(run, "load_avg", lambda: (2.9, 6.0, 6.0))
    assert run.wait_for_load(run.SCORE_LOAD, 0) is True


def test_the_load_is_read_on_every_platform():
    # STRESS-WINDOWS: macOS / Linux read the load average; Windows has none and reads the
    # processors' use times the CPU count. Either way three finite numbers.
    load = run.load_avg()
    assert len(load) == 3 and all(0 <= x < float("inf") for x in load), load


def test_windows_netstat_lines_read_as_lsof_names():
    # STRESS-WINDOWS: `netstat -ano` stands in for `lsof -i`: this process's TCP connections,
    # listening sockets and other processes left out.
    text = "\n".join([
        "Active Connections",
        "  Proto  Local Address          Foreign Address        State           PID",
        "  TCP    0.0.0.0:135            0.0.0.0:0              LISTENING       123",
        "  TCP    127.0.0.1:5000         127.0.0.1:6000         ESTABLISHED     123",
        "  TCP    192.168.1.5:50000      203.0.113.7:443        ESTABLISHED     123",
        "  TCP    192.168.1.5:50001      198.51.100.9:443       ESTABLISHED     999",
        "  TCP    [::1]:7000             [::1]:7001             ESTABLISHED     123",
        "  UDP    0.0.0.0:5353           *:*                                    123",
    ])
    names = run.parse_netstat(text, 123)
    assert names.splitlines() == ["n127.0.0.1:5000->127.0.0.1:6000", "n192.168.1.5:50000->203.0.113.7:443",
                                  "n[::1]:7000->[::1]:7001"], names
    assert run.off_machine_peers(names) == {"203.0.113.7:443"}


def test_the_server_adds_the_reporter_and_takes_the_result(tmp_path):
    (tmp_path / "index.html").write_text("<!doctype html><html><head><title>t</title></head><body></body></html>")
    rec = run.Record()
    httpd = ThreadingHTTPServer(("127.0.0.1", 0), run.make_handler(tmp_path, rec, {"/index.html"}, "<script>INJECTED</script>"))
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    base = "http://127.0.0.1:%d" % httpd.server_address[1]
    try:
        html = urllib.request.urlopen(base + "/index.html?startAutomatically=true").read().decode()
        assert html.index("<head>") < html.index("INJECTED") < html.index("<title>")
        assert (tmp_path / "index.html").read_text().count("INJECTED") == 0  # the file on disk is untouched
        assert b"__stress" in urllib.request.urlopen(base + "/__stress/reporter.js").read()
        for path, body in (("/__stress/progress", {"event": "start"}), ("/__stress/error", {"message": "m"}),
                           ("/__stress/result", {"score": 12.5, "metrics": {}})):
            urllib.request.urlopen(urllib.request.Request(base + path, data=json.dumps(body).encode(), method="POST")).read()
        urllib.request.urlopen(base + "/__stress/done?score=12.5").read()
    finally:
        httpd.shutdown()
    assert rec.progress[0]["event"] == "start" and rec.errors[0]["message"] == "m"
    assert rec.result["score"] == 12.5 and rec.done_score == "12.5"
    assert run.scores("speedometer", rec)[0] == 12.5


def test_jetstream_score_is_the_geomean_of_its_report():
    rec = run.Record()
    rec.jetstream_report = {"JetStream2.0": {"metrics": {"Score": ["Geometric"]}, "tests": {
        "a": {"metrics": {"Score": {"current": [4.0]}}, "tests": {}},
        "b": {"metrics": {"Score": {"current": [9.0]}}, "tests": {}}}}}
    score, sub, _ = run.scores("jetstream", rec)
    assert abs(score - 6.0) < 1e-9 and sub == {"a": 4.0, "b": 9.0}


# ── JetStream without WSL (--skip) ─────────────────────────────────────────

class Args:
    def __init__(self, suite, skip=(), only=None, trace=False):
        self.suite, self.skip, self.only, self.trace = suite, list(skip), only, trace


def test_the_runner_page_gets_a_test_list_only_when_tests_are_skipped():
    plain = run.runner_inject(Args("jetstream"))
    assert "testList" not in plain and "/__stress/reporter.js" in plain
    skipping = run.runner_inject(Args("jetstream", ["WSL"]))
    assert skipping.startswith(plain) and 'defineProperty(window, "testList"' in skipping
    assert '(["WSL"])' in skipping


# The driver's own shape, as JetStreamDriver.js at the pin has it: `let` switches and a test map
# declared before it reads `testList`, group names accepted in that list. A stub, so this runs without
# the suite checkout; the real driver is exercised by a run (the PR names it).
DRIVER_STUB = """
let testsByGroup = new Map([[Symbol.for("ARES"), ["Air", "Basic"]], [Symbol.for("Octane"), ["richards"]],
  [Symbol.for("Wasm"), ["tsf-wasm"]], [Symbol.for("WSL"), ["WSL"]], [Symbol.for("WTB"), ["typescript"]]]);
let runARES = true, runCDJS = true, runCodeLoad = true, runOctane = true, runRexBench = true,
    runSeaMonster = true, runSimple = true, runSunSpider = true, runWasm = false, runWorkerTests = true,
    runWSL = true, runWTB = true;
console.log(JSON.stringify(typeof testList !== "undefined" ? testList : null));
"""


@pytest.mark.skipif(not __import__("shutil").which("node"), reason="node is not installed")
def test_the_skip_list_is_the_drivers_default_order_less_the_skipped(tmp_path):
    def listed(skip):
        page = tmp_path / ("p%d.js" % len(skip))
        script = run.JETSTREAM_SKIP_JS % json.dumps(skip)
        # A browser's window is the global object; the driver's `let`s are global lexical bindings.
        page.write_text("var window = globalThis;\n" + script + "\n" + DRIVER_STUB)
        out = subprocess.run(["node", str(page)], capture_output=True, text=True, timeout=30)
        assert out.returncode == 0, out.stderr
        return json.loads(out.stdout)
    # Nothing skipped: the default groups, in order, under the driver's switches (no Wasm here).
    assert listed([]) == ["Air", "Basic", "richards", "WSL", "typescript"]
    # A test or a whole group can be left out.
    assert listed(["WSL"]) == ["Air", "Basic", "richards", "typescript"]
    assert listed(["ARES", "typescript"]) == ["richards", "WSL"]


def test_skip_is_for_a_whole_jetstream_run_and_makes_it_partial(monkeypatch, tmp_path):
    for argv in (["--suite", "speedometer", "--skip", "WSL"], ["--suite", "jetstream", "--only", "Air", "--skip", "WSL"]):
        monkeypatch.setattr(sys, "argv", ["run.py", "--engine", "hiwave-headless", "--binary", "x", *argv])
        with pytest.raises(SystemExit) as e:
            run.main()
        assert "--skip is for a jetstream run" in str(e.value)


# ── R1 on #1083 ────────────────────────────────────────────────────────────

class Clock:
    """A clock the guards read and their waits move: `sleep` advances it."""

    def __init__(self, hhmm):
        self.t = (hhmm // 100) * 3600.0 + (hhmm % 100) * 60.0
        self.idle_from = 0.0  # the seat is idle from this time on

    def time(self):
        return self.t

    def sleep(self, seconds):
        self.t += seconds

    def idle(self):
        return 9999.0 if self.t >= self.idle_from else 0.0


def moving(monkeypatch, tmp_path, hhmm):
    clock = Clock(hhmm)
    monkeypatch.setattr(run, "time", clock)
    monkeypatch.setattr(run, "hid_idle_seconds", clock.idle)
    monkeypatch.setattr(run, "LOCK", tmp_path / "lock")
    return clock


def test_a_run_at_half_past_five_with_an_idle_seat_is_allowed(monkeypatch, tmp_path):
    # There is no time-of-day rule (the evening no-window rule was removed 2026-11-16): at any hour,
    # for any wall limit, an idle seat gets the lock and the last check before launch passes.
    assert not hasattr(run, "QUIET") and not hasattr(run.WindowLock, "check_quiet")
    for hhmm, limit in ((1730, 30 * 60), (1610, 2 * 3600), (1929, 60), (900, 1800), (2359, 4 * 3600)):
        moving(monkeypatch, tmp_path, hhmm)
        with run.WindowLock(limit, 0) as lock:
            assert (tmp_path / "lock").is_dir()
            lock.clear_to_launch()
        assert not (tmp_path / "lock").exists(), hhmm


def test_a_busy_seat_is_waited_for_and_the_run_starts_once_it_is_idle(monkeypatch, tmp_path):
    # 16:10: somebody is at the Mac until 16:45. The lock waits for the seat, then the run goes
    # ahead, whatever the hour has become.
    clock = moving(monkeypatch, tmp_path, 1610)
    clock.idle_from = 16 * 3600 + 45 * 60
    with run.WindowLock(20 * 60, 3600) as lock:
        assert clock.t >= clock.idle_from, "it did wait for the seat"
        lock.clear_to_launch()
    assert not (tmp_path / "lock").exists()


def test_a_seat_that_stays_busy_past_the_wait_is_refused_and_the_lock_released(monkeypatch, tmp_path):
    clock = moving(monkeypatch, tmp_path, 1610)
    clock.idle_from = clock.t + 2 * 3600
    try:
        with run.WindowLock(20 * 60, 600):
            entered = True
    except SystemExit as e:
        entered, code = False, e.code
    assert not entered and code == 2
    assert clock.t >= 16 * 3600 + 10 * 60 + 600, "it waited as long as it was allowed"
    assert not (tmp_path / "lock").exists()


def test_the_last_check_before_launch_reads_the_seat_again(monkeypatch, tmp_path):
    # An idle seat: the lock is given. During the load wait that follows somebody sits down:
    # the check immediately before the window goes up sees it.
    clock = moving(monkeypatch, tmp_path, 1610)
    with run.WindowLock(20 * 60, 0) as lock:
        lock.clear_to_launch()  # idle: fine
        clock.sleep(35 * 60)
        lock.clear_to_launch()  # still idle, 35 minutes later: fine at any hour
        clock.idle_from = clock.t + 1
        try:
            lock.clear_to_launch()
            refused = False
        except SystemExit:
            refused = True
        assert refused
    assert not (tmp_path / "lock").exists()


def test_socket_and_log_readers_name_what_is_not_this_machine(tmp_path):
    lsof = "p123\nn127.0.0.1:5000->127.0.0.1:6000\nn*:5353\nn192.168.1.5:50000->203.0.113.7:443\nn[::1]:1->[::1]:2\n"
    assert run.off_machine_peers(lsof) == {"203.0.113.7:443"}
    log = tmp_path / "app.log"
    log.write_text("Loading URL url=http://127.0.0.1:5000/index.html\nDownloading filter list: X from https://lists.example.test/x.txt\n")
    assert run.log_off_machine(log) == ["lists.example.test"]

    class FakeSink:
        hosts = ["CONNECT accounts.google.com", "GET fonts.example.test"]
    seen = run.off_machine("chrome", FakeSink, [], [], None)
    assert seen == {"sink_proxy": ["GET fonts.example.test"]}, seen  # Chrome's own host was refused, not counted
    assert run.off_machine("hiwave", None, [], [], {"non_loopback_origins": []}) == {}


def test_the_record_says_whose_wait_the_headless_live_loop_uses(monkeypatch):
    class Done:
        def __init__(self, out):
            self.stdout = out
    helps = {"new": b"  --live-ms <LIVE_MS>\n  --window-thread-pacing\n", "old": b"  --live-ms <LIVE_MS>\n",
             "other": b"usage: something else\n"}
    monkeypatch.setattr(run.subprocess, "run", lambda argv, **kw: Done(helps[argv[0]]))
    assert run.headless_pacing("new") == "content-thread"
    assert run.headless_pacing("old") == "window-thread"
    assert run.headless_pacing("other") is None

    def missing(argv, **kw):
        raise OSError("no such file")
    monkeypatch.setattr(run.subprocess, "run", missing)
    assert run.headless_pacing("gone") is None


# The first line goes to stderr (the run's engine log) before any import beyond sys and time, so a
# run that never reached the runner says whether the fake engine started at all, and when (FLK8).
FAKE_ENGINE = '''#!/usr/bin/env python3
import sys, time
sys.stderr.write("fake engine started at %.3f\\n" % time.time()); sys.stderr.flush()
import json, urllib.request
url = sys.argv[sys.argv.index("--url") + 1]
base = "/".join(url.split("/")[:3])
NETLOG
urllib.request.urlopen(url).read()
EXTRA
urllib.request.urlopen(urllib.request.Request(base + "/__stress/result", data=json.dumps({"score": 42.0, "metrics": {}}).encode(), method="POST")).read()
time.sleep(30)
'''


def run_with_fake_engine(monkeypatch, tmp_path, extra, request_log=True, suite_name="speedometer", more_argv=()):
    suite = tmp_path / "suite"
    suite.mkdir(parents=True)
    for page in ("index.html", "MotionMark/index.html"):
        (suite / page).parent.mkdir(exist_ok=True)
        (suite / page).write_text("<!doctype html><html><head></head><body></body></html>")
    engine = tmp_path / "engine.py"
    netlog = 'print("INFO hiwave::console: net start GET " + url + " status=- issued nav=1", flush=True)' if request_log else ""
    engine.write_text(FAKE_ENGINE.replace("EXTRA", extra).replace("NETLOG", netlog))
    engine.chmod(0o755)
    monkeypatch.setattr(run, "check_pin", lambda s: (suite, {"version": "t", "sha": "0" * 40}))
    monkeypatch.setattr(run, "wait_for_load", lambda limit, wait: True)
    monkeypatch.setattr(run, "SUITES_DIR", tmp_path)
    out = tmp_path / "out"
    monkeypatch.setattr(sys, "argv", ["run.py", "--suite", suite_name, "--engine", "hiwave-headless",
                                      "--binary", str(engine), "--label", "fake", "--out", str(out), "--timeout", "20",
                                      *more_argv])
    code = run.main()
    return code, json.loads(next(out.glob("*.json")).read_text())


def test_an_offline_run_is_ok_and_one_that_left_the_machine_is_invalid(monkeypatch, tmp_path):
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "clean", "")
    assert (code, rec["status"], rec["score"], rec["off_machine"]) == (0, "ok", 42.0, {}), rec
    # The engine's log names a URL that is not this machine: the run is
    # invalid, exits non-zero, and its score is kept apart.
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "leaky",
                                     'print("Loading image url=https://cdn.example.test/a.png", flush=True)')
    assert code == 1 and rec["status"] == "invalid" and rec["score"] is None and rec["discarded_score"] == 42.0, rec
    assert rec["off_machine"] == {"engine_log_urls": ["cdn.example.test"]}, rec


def test_a_real_window_run_refuses_when_the_app_would_download_its_filter_lists(monkeypatch, tmp_path):
    monkeypatch.setattr(run, "FILTER_LISTS", tmp_path / "no-such-cache")
    assert run.seed_filter_lists(tmp_path / "profile") == 0
    cache = tmp_path / "cache"
    cache.mkdir()
    (cache / "easylist.txt").write_text("||ads.example.test^\n")
    monkeypatch.setattr(run, "FILTER_LISTS", cache)
    assert run.seed_filter_lists(tmp_path / "profile") == 1
    assert (tmp_path / "profile/Library/Application Support/hiwave/filter-lists/easylist.txt").is_file()


def test_compare_is_not_a_pass_when_it_compared_nothing(tmp_path):
    record(tmp_path, "speedometer", "base", 100.0, 0)
    record(tmp_path, "speedometer", "cand", 100.0, 0)
    p = subprocess.run([sys.executable, str(HERE / "report.py"), "--compare", "base", "cnad", str(tmp_path)], capture_output=True, text=True)
    assert p.returncode == 1 and "candidate did not" in p.stdout, p.stdout  # the base has runs, the typo has none
    p = subprocess.run([sys.executable, str(HERE / "report.py"), "--compare", "bsae", "cnad", str(tmp_path)], capture_output=True, text=True)
    assert p.returncode == 2 and "nothing to compare" in p.stderr, (p.stdout, p.stderr)


def test_a_base_without_a_score_or_discarded_for_load_is_a_finding(tmp_path):
    record(tmp_path, "speedometer", "base", None, 0, status="hung")
    record(tmp_path, "speedometer", "cand", 100.0, 0)
    record(tmp_path, "motionmark", "base", 100.0, 0, load=4.0)  # the base's only run started under load
    record(tmp_path, "motionmark", "cand", 100.0, 0)
    code, rows = compare(tmp_path)
    assert code == 1
    assert rows["speedometer"]["verdict"].startswith("NO BASE SCORE") and rows["motionmark"]["verdict"].startswith("NO BASE SCORE"), rows


def test_both_arms_need_the_same_n_and_a_candidate_run_that_failed_is_a_finding(tmp_path):
    for i in range(3):
        record(tmp_path, "speedometer", "base", 100.0, i)
        record(tmp_path, "jetstream", "base", 100.0, i)
    for i in range(2):
        record(tmp_path, "speedometer", "cand", 100.0, i)  # N 3 against 2
        record(tmp_path, "jetstream", "cand", 100.0, i)
    record(tmp_path, "jetstream", "cand", None, 2, status="hung")  # 3 runs, one did not finish
    code, rows = compare(tmp_path)
    assert code == 1
    assert rows["speedometer"]["verdict"].startswith("UNEQUAL N"), rows["speedometer"]
    assert rows["jetstream"]["verdict"].startswith("CANDIDATE FAILED 1 OF 3"), rows["jetstream"]


def test_the_pin_check_does_not_read_a_git_failure_as_clean(monkeypatch, tmp_path):
    (tmp_path / "Speedometer" / ".git").mkdir(parents=True)  # a directory git cannot read as a repository
    monkeypatch.setattr(run, "SUITES_DIR", tmp_path)
    try:
        run.check_pin("speedometer")
        refused = ""
    except SystemExit as e:
        refused = str(e.code)
    assert "git could not read" in refused, refused


# ── delta R1 on #1083 ──────────────────────────────────────────────────────

@pytest.mark.skipif(sys.platform != "darwin", reason="needs macOS's sandbox-exec (the run's sandbox is macOS-only)")
def test_the_sandbox_lets_loopback_through_and_refuses_everything_else(tmp_path):
    import socket
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    port = listener.getsockname()[1]
    probe = tmp_path / "probe.py"
    # 203.0.113.1 is TEST-NET-3: the sandbox refuses the connect before a packet is made.
    probe.write_text(
        "import socket, sys\n"
        "def dial(host, port):\n"
        "    s = socket.socket(); s.settimeout(3)\n"
        "    try:\n"
        "        s.connect((host, port)); return 'connected'\n"
        "    except OSError as e:\n"
        "        return type(e).__name__\n"
        "def resolve(name):\n"
        "    try:\n"
        "        socket.getaddrinfo(name, 80); return 'resolved'\n"
        "    except OSError as e:\n"
        "        return type(e).__name__\n"
        "print(dial('127.0.0.1', int(sys.argv[1])), dial('203.0.113.1', 80), resolve('stress-control.invalid'))\n")
    launcher = run.sandboxed(sys.executable, tmp_path)
    p = subprocess.run([str(launcher), str(probe), str(port)], capture_output=True, text=True, timeout=30)
    listener.close()
    assert p.stdout.split() == ["connected", "PermissionError", "gaierror"], (p.stdout, p.stderr)


def test_a_failed_socket_sample_is_not_a_clean_one_and_an_unobserved_run_is_invalid(monkeypatch, tmp_path):
    class Answer:
        def __init__(self, code, out="", err=""):
            self.returncode, self.stdout, self.stderr = code, out, err
    real = run.subprocess.run
    monkeypatch.setattr(run.subprocess, "run", lambda *a, **k: Answer(1))
    assert run.lsof_sockets(1) == ""  # no sockets: an answer
    monkeypatch.setattr(run.subprocess, "run", lambda *a, **k: Answer(1, err="lsof: status error"))
    assert run.lsof_sockets(1) is None
    monkeypatch.setattr(run.subprocess, "run", real)
    # A whole run in which lsof never answers: the score is not kept.
    monkeypatch.setattr(run, "lsof_sockets", lambda pid: None)
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "blind", "")
    assert code == 1 and rec["status"] == "invalid" and rec["score"] is None, rec
    assert "unobserved" in rec["off_machine"], rec


def test_the_filter_list_copy_takes_only_the_two_real_files(monkeypatch, tmp_path):
    cache = tmp_path / "cache"
    cache.mkdir()
    (cache / "easylist.txt").write_text("||ads.example.test^\n")
    secret = tmp_path / "secret.txt"
    secret.write_text("not a filter list")
    (cache / "easyprivacy.txt").symlink_to(secret)   # a link is not followed
    (cache / "notes.txt").write_text("some other file")  # another name is not copied
    monkeypatch.setattr(run, "FILTER_LISTS", cache)
    assert run.seed_filter_lists(tmp_path / "profile") == 1
    dest = tmp_path / "profile/Library/Application Support/hiwave/filter-lists"
    assert sorted(f.name for f in dest.iterdir()) == ["easylist.txt"]


def test_the_checks_environment_is_applied_last_and_cannot_be_switched_off():
    asked = {"HIWAVE_RUSTKIT_CHROME": "off", "HIWAVE_CONTENT_THREAD": "0", "HIWAVE_CONSOLE_LOG": "0", "RUST_LOG": "error", "KEEP": "me"}
    env, dropped = run.engine_env(asked, inherited={"HIWAVE_CONTENT_THREAD": "0"})
    assert env["HIWAVE_RUSTKIT_CHROME"] == "1" and env["HIWAVE_CONSOLE_LOG"] == "1" and "hiwave=info" in env["RUST_LOG"]
    assert "HIWAVE_CONTENT_THREAD" not in env and dropped == ["HIWAVE_CONTENT_THREAD"] and env["KEEP"] == "me"
    # ... and a variable only the shell had is dropped too
    assert run.engine_env({}, inherited={"HIWAVE_CONTENT_THREAD": "false"})[1] == ["HIWAVE_CONTENT_THREAD"]


def test_a_run_is_unobserved_without_its_request_log_or_on_the_webkit_chrome(monkeypatch, tmp_path):
    runner = "http://127.0.0.1:5000/index.html?startAutomatically=true"
    seen = "INFO hiwave: Chrome: RustKit (default; ...)\nINFO hiwave::console: net start GET http://127.0.0.1:5000/index.html status=- issued nav=1\n"
    assert run.unobserved("hiwave", seen, runner) == []
    assert len(run.unobserved("hiwave", seen.replace("RustKit (default; ...)", "WebKit (HIWAVE_RUSTKIT_CHROME=0)"), runner)) == 1
    assert len(run.unobserved("hiwave", "INFO hiwave: Chrome: RustKit (default)\n", runner)) == 1  # the request log is off
    assert len(run.unobserved("hiwave", "", runner)) == 2
    assert run.unobserved("hiwave-headless", seen.split("\n", 1)[1], runner) == []  # no chrome to ask about
    # End to end: an engine whose request log says nothing is not an offline run.
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "quiet", "", request_log=False)
    assert code == 1 and rec["status"] == "invalid" and rec["score"] is None and "unobserved" in rec["off_machine"], rec


def test_the_turn_budget_is_raised_only_when_its_variable_is_set(monkeypatch, tmp_path):
    # A stress run may raise the engine's live-turn watchdog so a long computation (MotionMark's end-of-test
    # analysis) finishes and the next blocker shows. Without the variable the engine keeps its own default.
    monkeypatch.delenv(run.TURN_BUDGET_ENV, raising=False)
    assert run.turn_budget_ms() is None
    argv = run.headless_argv(pathlib.Path("pc"), "http://127.0.0.1:1/", tmp_path, 60, None)
    assert "--live-turn-budget-ms" not in argv and "--interrupt-scripts" in argv
    monkeypatch.setenv(run.TURN_BUDGET_ENV, "600000")
    assert run.turn_budget_ms() == 600000
    argv = run.headless_argv(pathlib.Path("pc"), "http://127.0.0.1:1/", tmp_path, 60, 600000)
    assert argv[argv.index("--live-turn-budget-ms") + 1] == "600000"
    for bad in ("", "abc", "0", "-5"):
        monkeypatch.setenv(run.TURN_BUDGET_ENV, bad)
        try:
            run.turn_budget_ms()
            raise AssertionError("accepted %r" % bad)
        except SystemExit:
            pass


def test_a_raised_turn_budget_raises_the_job_queue_budget_with_it(tmp_path):
    # A promise job's drain is capped by --script-budget-ms (rustkit-js executor: "Job queue execution
    # timeout"), a second limit next to the live-turn watchdog. JetStream runs each benchmark from an
    # async function, so with only the turn budget raised UniPoker still stopped at 15 s (batch 151's
    # parity-capture, --skip WSL, HIWAVE_STRESS_TURN_BUDGET_MS=600000). A raised run raises both.
    def budget(argv):
        return int(argv[argv.index("--script-budget-ms") + 1])
    assert budget(run.headless_argv(pathlib.Path("pc"), "http://127.0.0.1:1/", tmp_path, 60, None)) == 15000
    assert budget(run.headless_argv(pathlib.Path("pc"), "http://127.0.0.1:1/", tmp_path, 60, 600000)) == 600000
    # Never below the default.
    assert budget(run.headless_argv(pathlib.Path("pc"), "http://127.0.0.1:1/", tmp_path, 60, 5000)) == 15000


def test_a_headless_run_runs_no_timer_ahead_of_real_time_and_its_record_says_so(monkeypatch, tmp_path):
    # TOPLEVEL-CLOCK-REAL (docs/diagnostics/2026-12-03/toplevel_clock_real): after `load` the engine ran up
    # to 5 s of a top-level page's timers and animation frames in about 0 ms of real time (its timer
    # horizon), and performance.now() jumped with them: a 1000 ms deadline loop, 60 frames and a 500 ms
    # timeout all finished in 1-2 ms of real time. A stress or Census2x run times its page on that clock,
    # so the headless engine runs with no horizon: every timer waits for real time, as in an iframe and in
    # Chrome. The record says which horizon a score was taken with; one without the field is from before.
    # Runs in: python3 -m pytest tools/stress/tests -q (CI: scripts/tests/test_stress_tool.py).
    argv = run.headless_argv(pathlib.Path("pc"), "http://127.0.0.1:1/", tmp_path, 60, None)
    assert argv[argv.index("--timer-horizon-ms") + 1] == "0", argv
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "h0", "")
    assert code == 0 and rec["timer_horizon_ms"] == 0, rec


def test_a_raised_budget_run_never_enters_a_default_comparison(tmp_path):
    # Same suite, engine and label: a raised-budget run is still not folded into the default median.
    record(tmp_path, "motionmark", "base", 100.0, 0)
    record(tmp_path, "motionmark", "cand", 100.0, 0)
    record(tmp_path, "motionmark", "cand", 5000.0, 1, budget=60000)
    record(tmp_path, "motionmark", "cand", 5000.0, 2, budget=60000)
    code, rows = compare(tmp_path)
    assert code == 0 and rows["motionmark"]["cand"]["n"] == 1, rows
    # On its own, with --raised-budget, it is reported, and only it.
    p = subprocess.run([sys.executable, str(HERE / "report.py"), "--raised-budget", "--json", str(tmp_path)],
                       capture_output=True, text=True)
    rows = json.loads(p.stdout)
    assert [(r["label"], r["n"], r["median"]) for r in rows] == [("cand", 2, 5000.0)], rows


def test_a_headless_score_from_before_the_clock_fix_is_labelled_and_never_compared_with_one_after(tmp_path):
    # TOPLEVEL-CLOCK-REAL: a hiwave-headless record without `timer_horizon_ms` was taken with the engine's
    # 5 s load horizon, whose top-level page clock jumped at the load. Its scores are reported under the
    # label with " (pre-fix clock)" after it, apart from runs with the field, and a comparison never
    # mixes the two. Chrome's records are untouched (the app's: the next test).
    # Runs in: python3 -m pytest tools/stress/tests -q (CI: scripts/tests/test_stress_tool.py).
    def headless(label, score, n, horizon):
        record(tmp_path, "jetstream", label, score, n)
        f = tmp_path / ("jetstream_%s_%d.json" % (label, n))
        r = json.loads(f.read_text())
        r["engine"] = "hiwave-headless"
        r.pop("timer_horizon_ms")
        if horizon is not None:
            r["timer_horizon_ms"] = horizon
        f.write_text(json.dumps(r))
    headless("base", 100.0, 0, None)
    headless("base", 100.0, 1, None)
    headless("cand", 50.0, 2, 0)
    code, rows = compare(tmp_path)
    assert code == 1 and rows["jetstream"]["base"]["n"] == 0, rows
    p = subprocess.run([sys.executable, str(HERE / "report.py"), "--json", str(tmp_path)], capture_output=True, text=True)
    got = sorted((r["label"], r["n"]) for r in json.loads(p.stdout))
    assert got == [("base (pre-fix clock)", 2), ("cand", 1)], got
    # Chrome's records have no such field and keep their label.
    record(tmp_path, "speedometer", "base", 10.0, 3)
    f = tmp_path / "speedometer_base_3.json"
    r = json.loads(f.read_text())
    r["engine"] = "chrome"
    r.pop("timer_horizon_ms")
    f.write_text(json.dumps(r))
    p = subprocess.run([sys.executable, str(HERE / "report.py"), "--json", str(tmp_path)], capture_output=True, text=True)
    assert ("base", "speedometer") in [(r["label"], r["suite"]) for r in json.loads(p.stdout)]


def test_an_app_record_carries_its_clock_and_one_from_before_the_clock_fix_is_labelled(tmp_path):
    # CLOCK-FOLLOWUP (#1634 R1, nit 2): the app's webview runs on the engine's live horizon, 0 since
    # TOPLEVEL-CLOCK-REAL (#1637); before it the app's top-level page clock ran 5 s ahead at the load as the
    # headless engine's did, and its records said nothing. An app record states its horizon now, and one
    # without it is reported pre-fix and never compared with one that has it, as a headless record is.
    # Runs in: python3 -m pytest tools/stress/tests -q (CI: scripts/tests/test_stress_tool.py).
    assert run.timer_horizon_ms("hiwave") == run.APP_TIMER_HORIZON_MS == 0
    assert run.timer_horizon_ms("hiwave-headless") == run.HEADLESS_TIMER_HORIZON_MS == 0
    assert run.timer_horizon_ms("chrome") is None
    for n in (0, 1):
        record(tmp_path, "speedometer", "base", 100.0, n)
        f = tmp_path / ("speedometer_base_%d.json" % n)
        r = json.loads(f.read_text())
        r.pop("timer_horizon_ms")
        f.write_text(json.dumps(r))
    record(tmp_path, "speedometer", "cand", 50.0, 2)
    code, rows = compare(tmp_path)
    assert code == 1 and rows["speedometer"]["base"]["n"] == 0, rows
    p = subprocess.run([sys.executable, str(HERE / "report.py"), "--json", str(tmp_path)], capture_output=True, text=True)
    got = sorted((r["label"], r["n"]) for r in json.loads(p.stdout))
    assert got == [("base (pre-fix clock)", 2), ("cand", 1)], got


def test_the_turn_budget_takes_plain_digits_up_to_an_hour(monkeypatch):
    for bad in (" 60000 ", "+5", "1_000", "６０", "3600001", "99999999999"):
        monkeypatch.setenv(run.TURN_BUDGET_ENV, bad)
        try:
            run.turn_budget_ms()
            raise AssertionError("accepted %r" % bad)
        except SystemExit:
            pass
    monkeypatch.setenv(run.TURN_BUDGET_ENV, "3600000")
    assert run.turn_budget_ms() == run.TURN_BUDGET_MAX_MS == 3600000


def test_a_raised_budget_is_refused_for_chrome_only(monkeypatch, tmp_path):
    # Chrome has no such watchdog. The app reads the variable (it is what run.py starts it with), and
    # the headless engine takes it as an argument: neither is refused here (this run stops later, at
    # its missing binary).
    monkeypatch.setenv(run.TURN_BUDGET_ENV, "60000")
    for engine, said in (("chrome", "HiWave engines only"), ("hiwave", "no binary at"), ("hiwave-headless", "no binary at")):
        monkeypatch.setattr(sys, "argv", ["run.py", "--suite", "motionmark", "--engine", engine,
                                          "--binary", str(tmp_path / "nothing"), "--out", str(tmp_path / "out")])
        try:
            run.main()
            raise AssertionError("ran %s with no binary" % engine)
        except SystemExit as e:
            assert said in str(e.code), (engine, e.code)
    assert not (tmp_path / "out").exists()


def test_the_budget_is_not_taken_through_env_and_the_app_takes_at_most_five_minutes(monkeypatch, tmp_path):
    # Through --env the variable would reach the app with no flag in the record and no raised-budget line:
    # a score nobody could tell from a default one. And the app ignores more than five minutes.
    monkeypatch.delenv(run.TURN_BUDGET_ENV, raising=False)
    base = ["run.py", "--suite", "motionmark", "--binary", str(tmp_path / "nothing"), "--out", str(tmp_path / "out")]
    for engine in ("hiwave", "hiwave-headless"):
        monkeypatch.setattr(sys, "argv", base + ["--engine", engine, "--env", run.TURN_BUDGET_ENV + "=60000"])
        try:
            run.main()
            raise AssertionError("took the budget through --env for %s" % engine)
        except SystemExit as e:
            assert "is not a --env variable" in str(e.code), e.code
    monkeypatch.setenv(run.TURN_BUDGET_ENV, str(run.APP_TURN_BUDGET_MAX_MS + 1))
    monkeypatch.setattr(sys, "argv", base + ["--engine", "hiwave"])
    try:
        run.main()
        raise AssertionError("started the app with more than it honours")
    except SystemExit as e:
        assert "at most 300000 ms for the app" in str(e.code), e.code
    # The app honours the variable only beside the console log switch, which every app run has.
    assert run.NET_LOG_ENV["HIWAVE_CONSOLE_LOG"] == "1"
    assert not (tmp_path / "out").exists()


def test_the_app_is_started_with_the_runs_budget_and_never_with_the_shells(monkeypatch):
    # A raised run: the app's environment has the run's number (the one after the clamp), and the record's
    # flags say so. A default run: nothing is passed, and a value the shell had is taken out of what the
    # app inherits, so a score without the flag never ran under one.
    monkeypatch.setenv(run.TURN_BUDGET_ENV, "999999")
    assert run.app_turn_budget_env(60000) == {run.TURN_BUDGET_ENV: "60000"}
    assert os.environ[run.TURN_BUDGET_ENV] == "999999"
    assert run.app_turn_budget_env(None) == {}
    assert run.TURN_BUDGET_ENV not in os.environ
    shell = {run.TURN_BUDGET_ENV: "999999", "HIWAVE_FROM_THE_SHELL": "yes"}
    assert run.engine_flags("hiwave", {}, inherited=shell, turn_budget=60000)[run.TURN_BUDGET_ENV] == "60000"
    assert run.TURN_BUDGET_ENV not in run.engine_flags("hiwave", {}, inherited=shell)
    # The headless engine takes an argument, not the variable; Chrome reads nothing.
    assert run.TURN_BUDGET_ENV not in run.engine_flags("hiwave-headless", {}, inherited=shell, turn_budget=60000)
    assert run.engine_flags("chrome", {}, inherited=shell, turn_budget=60000) == {}


# The one failure FLK8 saw (once in 26, a loaded Mac): the run came back invalid after its full wall
# limit with no request-log line, so the fake engine never reached the runner. Its cause is not known.
NEVER_REACHED = "no request-log line for the runner page"


def outcome(code, rec):
    """What a fake-engine run did, for an assertion message: status, exit codes, wall time, and the
    engine's own log (its first line says when it started)."""
    return "run.py exit %r, status %r, engine exit %r, %s s after launch, off_machine %r; engine log:\n%s" % (
        code, rec.get("status"), rec.get("exit_code"), rec.get("wall_s"), rec.get("off_machine"),
        rec.get("log_tail", "(no tail: the run was ok)"))


def run_ok_with_fake_engine(monkeypatch, tmp_path, capsys):
    """A fake-engine run that must succeed. Retried once, and only on the FLK8 signature (the engine
    never reached the runner); any other failure, or that one twice, fails with the run's outcome.
    Returns the run and what it printed."""
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "first", "")
    printed = capsys.readouterr()
    if code != 0 and NEVER_REACHED in json.dumps(rec.get("off_machine")):
        print("FLK8 signature, retrying once:", outcome(code, rec), file=sys.stderr)
        code, rec = run_with_fake_engine(monkeypatch, tmp_path / "retry", "")
        printed = capsys.readouterr()
    assert code == 0 and rec.get("status") == "ok", outcome(code, rec)
    return rec, printed


def test_a_raised_budget_run_says_so_and_records_it(monkeypatch, tmp_path, capsys):
    # The fake engine is started the way the real one is (sandbox-exec on the Mac).
    monkeypatch.setenv(run.TURN_BUDGET_ENV, "60000")
    rec, cap = run_ok_with_fake_engine(monkeypatch, tmp_path / "raised", capsys)
    # The run's wall limit is 20 s here, so the budget is clamped to it.
    assert rec["live_turn_budget_ms"] == 20000, rec
    assert "TURN BUDGET RAISED" in cap.err and "clamped to the run's wall limit, 20000 ms" in cap.err, cap.err
    assert "TURN BUDGET RAISED to 20000 ms" in cap.out, cap.out
    monkeypatch.delenv(run.TURN_BUDGET_ENV)
    rec, cap = run_ok_with_fake_engine(monkeypatch, tmp_path / "default", capsys)
    assert rec["live_turn_budget_ms"] is None, rec
    assert "TURN BUDGET RAISED" not in cap.err + cap.out, cap


def test_the_suites_that_run_in_frames_are_given_the_frames_flag_and_the_others_are_not():
    # MotionMark's and Speedometer's runners load each test in an iframe and wait for its load event;
    # the engine makes no request for a frame unless HIWAVE_NESTED_CONTEXTS=1, so without it neither
    # suite starts. Speedometer (HEADLESS-SPEEDO-LINUX, 2026-11-30): on a Linux lane machine, without the flag, a
    # headless run reported client-ready and then idled to its timeout every time; with it, TodoMVC-ES5
    # scored. The batch gate passed the flag itself, which is why the Mac never saw it.
    # JetStream runs each test in a frame made inside a frame (`magic` > `magicframe`, document.open/write);
    # without the flag a headless run reports `test <name>` and then sits idle at 0% CPU (legion5, 2026-12-15:
    # every test, V1.7.0 to develop). The nightly passed the flag itself with --env.
    for framed in ("motionmark", "speedometer", "jetstream"):
        assert run.suite_env(framed, {}) == {"HIWAVE_NESTED_CONTEXTS": "1"}, framed
    for other in ("control",):
        assert run.suite_env(other, {}) == {}, other
    # The caller's --env is applied over the suite's (a run that looks at the suite without frames) ...
    assert run.suite_env("motionmark", {"HIWAVE_NESTED_CONTEXTS": "0", "KEEP": "me"}) == \
        {"HIWAVE_NESTED_CONTEXTS": "0", "KEEP": "me"}
    # ... and the offline checks' settings still go on last.
    env, _ = run.engine_env(run.suite_env("motionmark", {"HIWAVE_RUSTKIT_CHROME": "0"}), inherited={})
    assert env["HIWAVE_NESTED_CONTEXTS"] == "1" and env["HIWAVE_RUSTKIT_CHROME"] == "1", env


def test_the_engine_flags_are_what_the_engine_process_is_started_with():
    shell = {"HIWAVE_CONTENT_THREAD": "0", "HIWAVE_FROM_THE_SHELL": "yes", "HOME": "/x", run.TURN_BUDGET_ENV: "60000"}
    asked = run.suite_env("motionmark", {"HIWAVE_ASKED": "1", "RUST_BACKTRACE": "1"})
    # Every HIWAVE_ variable in the engine's environment, the shell's included; not the dropped one, not
    # the shell's own turn-budget variable (only a run that raised the budget passes one, to the app), nothing else.
    assert run.engine_flags("hiwave-headless", asked, inherited=shell) == {
        "HIWAVE_ASKED": "1", "HIWAVE_CONSOLE_LOG": "1", "HIWAVE_FROM_THE_SHELL": "yes",
        "HIWAVE_NESTED_CONTEXTS": "1", "HIWAVE_RUSTKIT_CHROME": "1"}
    # The app is also started with its test hooks off.
    assert run.engine_flags("hiwave", asked, inherited={})["HIWAVE_TEST_HOOKS"] == "0"
    # And with its sidebar closed, unless the run asked for it open.
    assert run.engine_flags("hiwave", asked, inherited=shell)["HIWAVE_TEST_SIDEBAR"] == "closed"
    assert run.engine_flags("hiwave", {"HIWAVE_TEST_SIDEBAR": "open"}, inherited={})["HIWAVE_TEST_SIDEBAR"] == "open"
    # Chrome reads none of them.
    assert run.engine_flags("chrome", asked, inherited=shell) == {}


FLAG_ECHO = 'import os; print("fake engine sees nested=" + os.environ.get("HIWAVE_NESTED_CONTEXTS", "unset"), flush=True)'


def test_a_motionmark_run_starts_the_engine_with_the_frames_flag_and_records_it(monkeypatch, tmp_path):
    monkeypatch.delenv("HIWAVE_NESTED_CONTEXTS", raising=False)

    def engine_saw(tmp):
        log = next((tmp / "out").glob("*.work/app.log")).read_text()
        return [line for line in log.splitlines() if line.startswith("fake engine sees")]

    # motionmark: on, in the engine's environment and in the record.
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "mm", FLAG_ECHO, suite_name="motionmark", more_argv=("--keep",))
    assert code == 0 and rec["status"] == "ok", outcome(code, rec)
    assert rec["engine_flags"]["HIWAVE_NESTED_CONTEXTS"] == "1", rec["engine_flags"]
    assert engine_saw(tmp_path / "mm") == ["fake engine sees nested=1"]
    # speedometer (its runner frames every workload too, HEADLESS-SPEEDO-LINUX): on as well. The suites
    # that are not framed get nothing (suite_env's test above).
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "sp", FLAG_ECHO, more_argv=("--keep",))
    assert code == 0 and rec["status"] == "ok", outcome(code, rec)
    assert rec["engine_flags"]["HIWAVE_NESTED_CONTEXTS"] == "1" and rec["engine_flags"]["HIWAVE_RUSTKIT_CHROME"] == "1", rec
    assert engine_saw(tmp_path / "sp") == ["fake engine sees nested=1"]
    # jetstream (frames made inside frames, JETSTREAM-EXIT, 2026-12-15): on as well, with no --env from the caller.
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "js", FLAG_ECHO, suite_name="jetstream", more_argv=("--keep",))
    assert code == 0 and rec["status"] == "ok", outcome(code, rec)
    assert rec["engine_flags"]["HIWAVE_NESTED_CONTEXTS"] == "1" and rec["engine_flags"]["HIWAVE_RUSTKIT_CHROME"] == "1", rec
    assert engine_saw(tmp_path / "js") == ["fake engine sees nested=1"]
    # motionmark with the flag switched off by the caller: off, and recorded as off.
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "off", FLAG_ECHO, suite_name="motionmark",
                                     more_argv=("--keep", "--env", "HIWAVE_NESTED_CONTEXTS=0"))
    assert code == 0 and rec["status"] == "ok", outcome(code, rec)
    assert rec["engine_flags"]["HIWAVE_NESTED_CONTEXTS"] == "0", rec["engine_flags"]
    assert engine_saw(tmp_path / "off") == ["fake engine sees nested=0"]


def test_the_engines_own_uncaught_errors_are_read_from_its_log(tmp_path):
    log = tmp_path / "app.log"
    log.write_text("\x1b[2m2026-11-16T01:21:24.9Z\x1b[0m  INFO hiwave::console: uncaught TypeError: cannot convert at script#9:94:31\n"
                   "    at script#9:94:31\n"
                   "2026-11-16T01:21:25.0Z  INFO hiwave::console: console log inline#1:2:3 uncaught is only a word here\n"
                   "2026-11-16T01:21:25.1Z  INFO hiwave::console: unhandled rejection Error: boom at script#2:1:1\n")
    assert run.log_uncaught(log) == ["uncaught TypeError: cannot convert at script#9:94:31",
                                     "unhandled rejection Error: boom at script#2:1:1"]
    assert run.log_uncaught(tmp_path / "missing.log") == []


def test_an_error_the_page_cancelled_is_among_the_engines_uncaught_errors_with_its_mark(tmp_path):
    # The engine writes an error the page cancelled (window.onerror returned true, or a listener called
    # preventDefault) with a mark after the word the reader matches on: a page cannot keep it out of the record.
    log = tmp_path / "app.log"
    log.write_text("2026-11-16T17:00:00.0Z  INFO hiwave::console: uncaught (cancelled by the page) Error: boom at inline#2:1:7\n"
                   "2026-11-16T17:00:00.1Z  INFO hiwave::console: uncaught RangeError: left alone at inline#3:1:7\n")
    assert run.log_uncaught(log) == ["uncaught (cancelled by the page) Error: boom at inline#2:1:7",
                                     "uncaught RangeError: left alone at inline#3:1:7"]


def test_a_message_with_an_escaped_line_break_is_one_error_to_the_reader(tmp_path):
    # The engine writes control characters in page text escaped, so text shaped like a log line inside a
    # message stays inside its own line.
    log = tmp_path / "app.log"
    log.write_text("2026-11-16T17:00:00.0Z  INFO hiwave::console: uncaught Error: first\\n2026-11-16T00:00:00.0Z  INFO "
                   "hiwave::console: uncaught Error: second at inline#9:1:1 at inline#1:1:1\n    at inline#1:1:1\n"
                   "2026-11-16T17:00:00.1Z  INFO hiwave::console: unhandled rejection (cancelled by the page) Error: boom at inline#2:1:1\n")
    found = run.log_uncaught(log)
    assert len(found) == 2 and found[0].startswith("uncaught Error: first\\n2026-11-16T00:00:00.0Z") and "second" in found[0]
    assert found[1] == "unhandled rejection (cancelled by the page) Error: boom at inline#2:1:1"


def test_the_stress_reader_matches_the_engines_line_prefix(tmp_path):
    # A record is a physical line that starts with the engine's own prefix: a timestamp, a level, and the
    # console target right after them. The same words anywhere else on a line (in the middle or at the start
    # of another target's message, after other text) are not a record.
    log = tmp_path / "app.log"
    stamp = "2026-11-16T17:00:00.000000Z"
    log.write_text(
        stamp + "  INFO hiwave::console: uncaught Error: the real one at inline#1:1:1\n"
        + stamp + "  WARN rustkit_engine: Web font not loaded family=x " + stamp + "  INFO hiwave::console: uncaught Error: in the middle at inline#9:1:1\n"
        + stamp + "  INFO rustkit_engine: hiwave::console: uncaught Error: at the start of a message at inline#9:1:1\n"
        + stamp + "  INFO rustkit_net::policy: " + stamp + "  INFO hiwave::console: unhandled rejection Error: after a target at inline#9:1:1\n"
        + "hiwave::console: uncaught Error: no prefix at inline#9:1:1\n"
        + "  INFO hiwave::console: uncaught Error: no timestamp at inline#9:1:1\n"
        + stamp + " hiwave::console: uncaught Error: no level at inline#9:1:1\n"
        + "\x1b[2m" + stamp + "\x1b[0m \x1b[32m INFO\x1b[0m \x1b[2mhiwave::console\x1b[0m\x1b[2m:\x1b[0m unhandled rejection Error: coloured, as the app writes it at inline#2:1:1\n")
    assert run.log_uncaught(log) == ["uncaught Error: the real one at inline#1:1:1",
                                     "unhandled rejection Error: coloured, as the app writes it at inline#2:1:1"]


def test_a_record_written_inside_the_engines_spans_is_listed(tmp_path):
    # The logger writes the open spans between the level and the target. The engine's own, with the fields
    # they have, are part of its prefix; a span the reader does not know, or other text in the braces, is not.
    log = tmp_path / "app.log"
    stamp = "2026-11-16T17:00:00.000000Z"
    spans = "relayout{id=EngineViewId(1) view_id=EngineViewId(1)}:relayout{id=EngineViewId(1)}:build_layout_tree"
    log.write_text(
        stamp + "  INFO " + spans + ": hiwave::console: uncaught Error: inside a relayout at inline#1:1:1\n"
        + stamp + "  INFO render{id=EngineViewId(12) view_id=EngineViewId(12)}:renderer_execute{cmd_count=40}: hiwave::console: unhandled rejection Error: inside a render at inline#2:1:1\n"
        + stamp + "  INFO layout_compute: hiwave::console: uncaught Error: a span with no fields at inline#3:1:1\n"
        + stamp + "  INFO " + spans + ": rustkit_engine: Style share verify=false\n"
        + stamp + "  INFO relayout{id=EngineViewId(1) title=x}: hiwave::console: uncaught Error: text in the braces at inline#9:1:1\n"
        + stamp + "  INFO relayout{id=EngineViewId(1)} hiwave::console: uncaught Error: no colon at inline#9:1:1\n"
        + stamp + "  INFO page_span{id=EngineViewId(1)}: hiwave::console: uncaught Error: a span that is not the engine's at inline#9:1:1\n"
        + stamp + "  INFO relayout{id=EngineViewId(1)}:rustkit_engine: hiwave::console: uncaught Error: after a target at inline#9:1:1\n")
    assert run.log_uncaught(log) == ["uncaught Error: inside a relayout at inline#1:1:1",
                                     "unhandled rejection Error: inside a render at inline#2:1:1",
                                     "uncaught Error: a span with no fields at inline#3:1:1"]


def test_a_finished_motionmark_tests_frames_are_kept_by_test_name():
    progress = [{"event": "test", "test": "Multiply"}, {"event": "test-done", "test": "Multiply", "frames": {"samples": 3}},
                {"event": "test-done", "test": "Leaves", "frames": None}, {"event": "start"}]
    assert run.frames_by_test(progress) == {"Multiply": {"samples": 3}}


def sized(test, viewport):
    size = viewport and {"box": [900, 600], "viewport": viewport, "canvas": None}
    return [{"event": "frame-size", "test": test, "size": size}, {"event": "test-done", "test": test, "frames": None}]


def test_a_motionmark_score_from_another_frame_size_is_not_comparable():
    right = sized("Suits", [900, 600]) + sized("Paths", [900, 600])
    assert run.not_comparable("motionmark", right) is None
    assert run.frame_sizes(right)["Paths"]["viewport"] == [900, 600]
    small = run.not_comparable("motionmark", sized("Suits", [300, 150]) + sized("Paths", [300, 150]) + sized("Leaves", [900, 600]))
    assert small == "frame 300x150, not 900x600: Suits, Paths"
    unread = run.not_comparable("motionmark", sized("Suits", None) + [{"event": "test-done", "test": "Paths"}])
    assert unread == "frame size not read: Suits, Paths"
    assert run.not_comparable("speedometer", sized("TodoMVC", [300, 150])) is None


def test_a_run_in_another_frame_size_is_no_score_in_a_comparison(tmp_path):
    for i, s in enumerate([630.0, 631.0, 632.0]):
        record(tmp_path, "motionmark", "base", s, i)
        f = tmp_path / ("motionmark_base_%d.json" % i)
        f.write_text(json.dumps({**json.loads(f.read_text()), "not_comparable": "frame 300x150, not 900x600: Suits"}))
        record(tmp_path, "motionmark", "cand", s - 120, i)
    code, rows = compare(tmp_path)
    r = rows["motionmark"]
    assert code == 1 and r["verdict"].startswith("NOT COMPARABLE (base 3, candidate 0"), rows
    assert "median" not in r["base"] and r["cand"]["n_ok"] == 3, rows
    p = subprocess.run([sys.executable, str(HERE / "report.py"), str(tmp_path)], capture_output=True, text=True)
    line = [l for l in p.stdout.splitlines() if l.startswith("motionmark") and " base " in l][0]
    assert "other frame size" in line and "631" not in line, p.stdout


@pytest.mark.skipif(not __import__("shutil").which("node"), reason="node is not installed")
def test_the_reporter_reads_the_frame_a_motionmark_test_drew_in(tmp_path):
    page = tmp_path / "page.js"
    page.write_text("""
const sent = []; const box = (width, height) => () => ({ width, height });
const frame = (w, h, vw, vh, canvas) => ({ getBoundingClientRect: box(w, h), contentWindow: { innerWidth: vw, innerHeight: vh },
    contentDocument: { querySelector: () => canvas } });
globalThis.window = { __stress: { suite: 'motionmark' }, addEventListener() {}, benchmarkController: {}, benchmarkRunnerClient: {} };
globalThis.document = { querySelectorAll: () => [frame(1, 1, 1, 1, null), frame(900.4, 599.6, 300, 150, { width: 300, height: 150 })] };
globalThis.fetch = (url, how) => { if (how) sent.push([url, JSON.parse(how.body)]); return Promise.resolve(); };
globalThis.setInterval = (f) => { queueMicrotask(f); return 1; }; globalThis.clearInterval = () => {};
eval(require('fs').readFileSync(process.argv[2], 'utf8'));
queueMicrotask(() => { const c = window.benchmarkRunnerClient; c.willRunTest({ name: 'MotionMark' }, { name: 'Suits' }); c.didRunTest(null);
    console.log(JSON.stringify(sent.map((s) => s[1]).filter((e) => e.event === 'frame-size' || e.event === 'test-done'))); });
""")
    out = subprocess.run(["node", str(page), str(HERE / "reporter.js")], capture_output=True, text=True, timeout=30)
    size, done = json.loads(out.stdout)
    assert size == {"event": "frame-size", "test": "Suits", "size": {"box": [900, 600], "viewport": [300, 150], "canvas": [300, 150]}}
    assert run.not_comparable("motionmark", [size, done]) == "frame 300x150, not 900x600: Suits"


# The spans the engine's code opens: `info_span!("name", ..)` and its siblings at every level,
# `span!(Level::X, "name", ..)`, and `#[instrument]` (the span is named after the function unless the
# attribute gives `name = ".."`). Comment lines are not code.
SPAN_MACRO = re.compile(r'\b(?:(?:trace|debug|info|warn|error)_span|span)!\s*\(')
SPAN_MACRO_NAME = re.compile(
    r'\b(?:(?:trace|debug|info|warn|error)_span!\s*\(|span!\s*\(\s*(?:target\s*:\s*"[^"]*"\s*,\s*)?(?:tracing::)?Level::[A-Z]+\s*,)'
    r'\s*(?:target\s*:\s*"[^"]*"\s*,\s*)?(?:parent\s*:\s*[^,]+,\s*)?"([^"]+)"')
INSTRUMENT = re.compile(r'#\[\s*(?:tracing::)?instrument\b(\s*\((?:[^()]|\([^()]*\))*\))?\s*\]')
INSTRUMENT_NAME = re.compile(r'\bname\s*=\s*"([^"]+)"')
INSTRUMENTED_FN = re.compile(r'(?:\s*(?:#\[[^\]]*\]|pub(?:\([^)]*\))?|const|async|unsafe|extern\s*"[^"]*"))*\s*fn\s+([A-Za-z_][A-Za-z0-9_]*)')


def span_names(source):
    """The names of the spans a Rust source opens, and how many span sites it has that gave no name
    this could read (a name that is not a string literal)."""
    code = "\n".join("" if line.lstrip().startswith("//") else line for line in source.splitlines())
    names, unread = set(), 0
    for m in SPAN_MACRO.finditer(code):
        named = SPAN_MACRO_NAME.match(code, m.start())
        if named:
            names.add(named.group(1))
        else:
            unread += 1
    for m in INSTRUMENT.finditer(code):
        given = INSTRUMENT_NAME.search(m.group(1) or "")
        fn = INSTRUMENTED_FN.match(code, m.end())
        if given:
            names.add(given.group(1))
        elif fn:
            names.add(fn.group(1))
        else:
            unread += 1
    return names, unread


def test_the_span_collector_reads_every_form_a_span_is_opened_in():
    names, unread = span_names('''
        let _a = tracing::info_span!("first", ?id).entered();
        let _b = debug_span!(
            "second"
        );
        let _c = trace_span!(target: "x", "third", n = 1);
        let _d = span!(Level::WARN, "fourth");
        let _e = tracing::span!(tracing::Level::INFO, "fifth", a = 1);
        // let _f = info_span!("in a comment");
        #[tracing::instrument(skip(self), fields(view_id = ?id))]
        /// A comment between the attribute and the function.
        #[inline]
        pub(crate) fn sixth(&mut self) {}
        #[instrument(name = "seventh", skip_all)]
        async fn not_this_name() {}
        #[instrument]
        fn eighth() {}
        let table_span = TableSpan::default();
        let _g = info_span!(NAME_IN_A_CONST);
    ''')
    assert names == {"first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth"}
    assert unread == 1


def test_every_span_the_engine_opens_is_one_the_reader_knows():
    # The reader takes a console record only behind the spans it knows by name (ENGINE_SPAN). A span
    # added to the engine and not to that list would drop every record written inside it, silently:
    # this reads the spans out of the engine's source and holds the list to them.
    crates = pathlib.Path(__file__).resolve().parents[3] / "crates"
    found, unread = {}, []
    for path in sorted(crates.rglob("*.rs")):
        if "target" in path.relative_to(crates).parts:
            continue
        names, n = span_names(path.read_text(errors="replace"))
        for name in names:
            found.setdefault(name, str(path.relative_to(crates)))
        if n:
            unread.append(str(path.relative_to(crates)))
    assert not unread, "a span whose name is not a string literal: the reader cannot be held to it: %s" % unread
    # The collector found the engine's code at all.
    assert {"relayout", "render", "renderer_execute"} <= set(found), sorted(found)
    missing = {name: where for name, where in found.items() if name not in run.ENGINE_SPAN_NAMES}
    assert not missing, "spans the stress reader does not know (add them to ENGINE_SPAN_NAMES in tools/stress/run.py): %s" % missing
    # And every name on the list is one the pattern takes as a prefix.
    stamp = "2026-11-16T17:00:00.000000Z"
    for name in run.ENGINE_SPAN_NAMES:
        line = stamp + "  INFO " + name + ": hiwave::console: uncaught Error: x at inline#1:1:1"
        assert run.ENGINE_CONSOLE_RECORD.search(line), name


def test_console_lines_with_a_prefix_the_reader_refused_are_counted(tmp_path):
    # A line that carries the console target and an uncaught record's words, but not behind the engine's
    # own prefix, is not listed. It is counted, so a record lost to a span the reader does not know (or
    # text made to look like a record) shows in the run record as a number that is not zero.
    log = tmp_path / "app.log"
    stamp = "2026-11-16T17:00:00.000000Z"
    log.write_text(
        stamp + "  INFO hiwave::console: uncaught Error: the real one at inline#1:1:1\n"
        + stamp + "  INFO relayout{id=EngineViewId(1)}: hiwave::console: uncaught Error: inside a span at inline#1:1:1\n"
        + stamp + "  INFO hiwave::console: uncaught Error: first\\n" + stamp + "  INFO hiwave::console: uncaught Error: quoted in a message at inline#1:1:1\n"
        + stamp + "  INFO hiwave::console: console log inline#1:2:3 uncaught is only a word here\n"
        + stamp + "  INFO rustkit_engine: Style share verify=false\n"
        + stamp + "  INFO a_new_span{id=EngineViewId(1)}: hiwave::console: uncaught Error: behind a span the reader does not know at inline#9:1:1\n"
        + stamp + "  WARN rustkit_engine: Web font not loaded family=x " + stamp + "  INFO hiwave::console: unhandled rejection Error: in the middle at inline#9:1:1\n"
        + "hiwave::console: uncaught Error: no prefix at inline#9:1:1\n"
        + "\x1b[2m" + stamp + "\x1b[0m \x1b[32m INFO\x1b[0m page{title=x}: \x1b[2mhiwave::console\x1b[0m\x1b[2m:\x1b[0m unhandled rejection Error: coloured at inline#2:1:1\n")
    assert len(run.log_uncaught(log)) == 3
    assert run.log_console_refused(log) == 4
    clean = tmp_path / "clean.log"
    clean.write_text(stamp + "  INFO hiwave::console: uncaught Error: the real one at inline#1:1:1\n")
    assert run.log_console_refused(clean) == 0
    assert run.log_console_refused(tmp_path / "missing.log") == 0


REFUSED_LINE = ('print("2026-11-16T17:00:00.000000Z  INFO hiwave::console: uncaught Error: listed at inline#1:1:1", flush=True); '
                'print("2026-11-16T17:00:00.000000Z  INFO a_new_span: hiwave::console: uncaught Error: refused at inline#9:1:1", flush=True)')


def test_the_run_record_carries_the_count_of_refused_console_lines(monkeypatch, tmp_path, capsys):
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "one", REFUSED_LINE)
    assert code == 0 and rec["status"] == "ok", outcome(code, rec)
    assert rec["engine_errors"] == ["uncaught Error: listed at inline#1:1:1"]
    assert rec["engine_errors_refused"] == 1, rec
    assert "engine_errors_refused=1" in capsys.readouterr().out
    code, rec = run_with_fake_engine(monkeypatch, tmp_path / "none", "")
    assert code == 0 and rec["engine_errors_refused"] == 0, outcome(code, rec)
    assert "engine_errors_refused" not in capsys.readouterr().out


# ── FRAME-STAGES: the per-frame stage split (MotionMark at a fixed complexity) ──

class _Args:
    only = ["Canvas Arcs"]
    test_interval = 10
    complexity = None
    iterations = None


def test_a_fixed_complexity_run_uses_the_suites_fixed_controller():
    a = _Args()
    assert "controller=ramp" in run.runner_url("http://h", "motionmark", a)
    a.complexity = 100
    url = run.runner_url("http://h", "motionmark", a)
    assert "controller=fixed&complexity=100" in url and "controller=ramp" not in url
    assert "test-name=CanvasArcs" in url and "test-interval=10" in url


def test_frame_stages_asks_each_engine_for_its_own_account(tmp_path):
    argv = run.headless_argv(tmp_path / "pc", "http://h/", tmp_path, 30, None, frame_stages=True)
    assert argv.count("--frame-stages") == 1
    assert "--frame-stages" not in run.headless_argv(tmp_path / "pc", "http://h/", tmp_path, 30, None)
    chrome = run.chrome_trace_args(tmp_path / "trace.json", 40)
    keys = [a.split("=", 1)[0] for a in chrome]
    assert keys == ["--trace-startup", "--trace-startup-format", "--trace-startup-file", "--trace-startup-duration"]
    assert "--trace-startup-format=json" in chrome and "--trace-startup-duration=40" in chrome


def _engine_frame_stage_fields():
    """FRAME_STAGE_FIELDS as the engine's source lists them."""
    src = (HERE.parents[1] / "crates" / "rustkit-engine" / "src" / "frame_stages.py".replace(".py", ".rs")).read_text()
    body = re.search(r"pub const FRAME_STAGE_FIELDS: &\[&str\] = &\[(.*?)\];", src, re.S).group(1)
    return re.findall(r'"([a-z_]+)"', body)


def _hiwave_line(fields, **values):
    return "Frame stages " + " ".join("%s=%s" % (k, values.get(k, 0)) for k in fields)


def test_the_hiwave_reader_knows_every_stage_the_engine_prints():
    import frame_stages
    fields = _engine_frame_stage_fields()
    assert fields[:4] == ["turn", "t_ms", "busy_ms", "wait_ms"], fields
    assert set(frame_stages.HIWAVE_STAGES) <= set(fields), set(frame_stages.HIWAVE_STAGES) - set(fields)
    assert set(fields) - set(frame_stages.HIWAVE_STAGES) == {"turn", "t_ms", "host_calls", "canvas_draws", "renders"}


def test_the_hiwave_reader_takes_the_middle_of_the_longest_run_of_rendering_turns():
    import frame_stages
    fields = _engine_frame_stage_fields()
    lines = [_hiwave_line(fields, turn=1, t_ms=0, renders=1, script_ms=99)]  # the load, apart
    for i in range(20):  # the test: 20 rendering turns 20 ms apart, idle turns between
        lines.append(_hiwave_line(fields, turn=2 + 2 * i, t_ms=5000 + 20 * i, renders=1, script_ms=i, canvas_draws=3))
        lines.append(_hiwave_line(fields, turn=3 + 2 * i, t_ms=5010 + 20 * i, renders=0))
    out = frame_stages.hiwave_summary("noise\n" + "\n".join(lines) + "\nmore noise\n")
    assert out["turns"] == 41 and out["frames"] == 12, out  # 20 frames, the middle 60 %
    assert out["stages"]["script_ms"] == 9.5 and out["frame_interval_ms"] == 20.0
    assert out["canvas_draws_per_frame"] == 3
    assert set(out["stages"]) == set(frame_stages.HIWAVE_STAGES)


def test_the_hiwave_reader_splits_script_into_js_and_host_calls_with_per_frame_rows():
    import frame_stages
    fields = _engine_frame_stage_fields()
    lines, rows = [], {}
    for i in range(20):  # 20 frames, each 4 arc calls (0.1 ms each) and one fill (0.5 ms)
        lines.append(_hiwave_line(fields, turn=1 + i, t_ms=1000 + 16 * i, renders=1, script_ms=3.0, host_ms=1.0,
                                  canvas_raster_ms=0.4, host_calls=5))
        rows[("__rustkit_canvas", "arc")] = (4 * (i + 1), 0.4 * (i + 1))
        rows[("__rustkit_canvas", "fill")] = (i + 1, 0.5 * (i + 1))
        rows[("__rustkit_dom_attr", "")] = (0, 0.0)
        if (i + 1) % 5 == 0:
            lines.append("Host calls turn=%d rows=%s" % (i + 1, ",".join(
                "%s/%s:%d:%.3f" % (n, o, c, m) for (n, o), (c, m) in rows.items())))
    out = frame_stages.hiwave_summary("\n".join(lines))
    assert out["js_ms"] == 2.0 and out["host_less_raster_ms"] == 0.6 and out["host_calls_per_frame"] == 5, out
    by = {(r["name"], r["op"]): r for r in out["host_rows_per_frame"]}
    assert set(by) == {("__rustkit_canvas", "arc"), ("__rustkit_canvas", "fill")}, by  # no calls: left out
    assert by[("__rustkit_canvas", "arc")]["calls"] == 4.0 and by[("__rustkit_canvas", "arc")]["us_per_call"] == 100.0
    assert by[("__rustkit_canvas", "fill")]["ms"] == 0.5
    assert out["host_rows_per_frame"][0]["op"] == "fill"  # the most time first
    # A heavy cell: no line before the first steady frame; the nearest inside the steady frames is used.
    late = "\n".join(l for l in lines if not l.startswith("Host calls turn=5 "))
    by = {(r["name"], r["op"]): r for r in frame_stages.hiwave_summary(late)["host_rows_per_frame"]}
    assert by[("__rustkit_canvas", "arc")]["calls"] == 4.0 and by[("__rustkit_canvas", "fill")]["ms"] == 0.5, by


def _x(name, ts, dur, tid=1, pid=10):
    return {"ph": "X", "name": name, "ts": ts, "dur": dur, "pid": pid, "tid": tid}


def test_the_chrome_reader_splits_main_thread_self_time_and_counts_other_threads_tasks():
    import frame_stages
    ev = [{"ph": "M", "name": "thread_name", "pid": 10, "tid": 1, "args": {"name": "CrRendererMain"}},
          {"ph": "M", "name": "thread_name", "pid": 10, "tid": 2, "args": {"name": "Compositor"}},
          {"ph": "M", "name": "thread_name", "pid": 20, "tid": 3, "args": {"name": "CrGpuMain"}},
          {"ph": "M", "name": "thread_name", "pid": 30, "tid": 4, "args": {"name": "CrBrowserMain"}}]
    for i in range(10):  # 10 frames, 16 ms apart
        t = 1_000_000 + i * 16_000
        ev += [_x("ProxyMain::BeginMainFrame", t, 5000),
               _x("FireAnimationFrame", t + 100, 2000), _x("FunctionCall", t + 200, 1500),  # script 2.0 ms
               _x("UpdateLayoutTree", t + 2200, 1000), _x("Layout", t + 3300, 500), _x("Paint", t + 3900, 400),
               _x("ThreadControllerImpl::RunTask", t + 5100, 800, tid=2),
               _x("RunTask", t + 6000, 300, tid=3, pid=20), _x("Inner", t + 6000, 100, tid=3, pid=20),
               _x("RunTask", t + 6000, 999, tid=4, pid=30)]  # the browser's: left out
    out = frame_stages.chrome_summary({"traceEvents": ev})
    s = out["stages"]
    assert (s["script"], s["style"], s["layout"], s["paint"]) == (2.0, 1.0, 0.5, 0.4), out
    assert s["main_other"] == 1.1  # BeginMainFrame's own time: 5.0 - 3.9
    assert (s["compositor"], s["gpu_main"]) == (0.8, 0.3), out  # whole tasks, children once
    assert out["frame_interval_ms"] == 16.0 and out["frames"] >= 4


def test_an_unreadable_load_is_null_in_the_record():
    # Prometheus's R1 nit on #1445: json.dumps writes inf as Infinity, which strict readers reject.
    assert run.finite_load((float("inf"), 1.234, 2.0)) == [None, 1.23, 2.0]
    assert json.loads(json.dumps(run.finite_load((float("inf"),) * 3))) == [None, None, None]


def test_the_real_window_arm_is_refused_off_macos(monkeypatch):
    # Prometheus's R1 nit on #1445: off macOS there is no ioreg; the run is refused, not a traceback.
    monkeypatch.setattr(run.sys, "platform", "win32")
    try:
        run.hid_idle_seconds()
    except SystemExit as e:
        assert "needs macOS" in str(e)
    else:
        raise AssertionError("hid_idle_seconds did not refuse off macOS")


def test_frame_spares_read_the_engines_last_running_total(tmp_path):
    # SPARE-COST: the engine logs running totals per spare built; the record keeps the last.
    log = tmp_path / "app.log"
    log.write_text(
        "2026-11-26T02:00:00.000Z  INFO rustkit_engine: frames spare built: total 1 in 134.2 ms\n"
        "2026-11-26T02:00:01.000Z  INFO rustkit_engine: frames spare built: total 2 in 270.04 ms\n"
        "2026-11-26T02:00:02.000Z  INFO rustkit_engine: something else\n")
    assert run.log_spares(log) == {"built": 2, "ms": 270.0}
    none = tmp_path / "quiet.log"
    none.write_text("no spares here\n")
    assert run.log_spares(none) == {"built": 0, "ms": 0.0}
    assert run.log_spares(tmp_path / "missing.log") is None


# FRAME-FLOOR-HEADLESS: MotionMark's ramp score is the knee of a frame-time-vs-complexity fit around the
# 60 fps target. When the ramp's lowest-complexity samples (reporter.js's first complexity bin) are already
# below the target, the fit has no at-target segment, and the score lands at either end (1 or ~220 on the
# same binary). Such a run is not a score.
def test_a_motionmark_ramp_below_target_fps_is_not_a_score(tmp_path):
    for i, s in enumerate([1.0, 223.0, 210.0]):
        record(tmp_path, "motionmark", "base", s, i, low_fps=45.7)
    for i, s in enumerate([220.0, 221.0, 222.0]):
        record(tmp_path, "motionmark", "cand", s, i, low_fps=45.0)
    code, rows = compare(tmp_path)
    r = rows["motionmark"]
    assert code == 1 and r["verdict"].startswith("NOT AT TARGET FPS"), rows
    assert r["base"]["not_at_target"] == 3 and "median" not in r["base"], rows


def test_a_motionmark_ramp_at_target_fps_still_compares(tmp_path):
    for i, s in enumerate([220.0, 221.0, 222.0]):
        record(tmp_path, "motionmark", "base", s, i, low_fps=59.5)
        record(tmp_path, "motionmark", "cand", s, i + 10, low_fps=60.0)
    code, rows = compare(tmp_path)
    assert code == 0 and rows["motionmark"]["verdict"] == "within noise", rows


def test_a_fixed_complexity_motionmark_run_is_not_flagged(tmp_path):
    for i, s in enumerate([30.0, 30.5, 31.0]):
        record(tmp_path, "motionmark", "base", s, i, low_fps=30.0, complexity=100)
        record(tmp_path, "motionmark", "cand", s, i + 10, low_fps=30.0, complexity=100)
    code, rows = compare(tmp_path)
    assert code == 0 and rows["motionmark"]["verdict"] == "within noise", rows


def test_the_table_says_not_at_target_fps_instead_of_a_score(tmp_path):
    for i, s in enumerate([1.0, 223.0, 150.0]):
        record(tmp_path, "motionmark", "base", s, i, low_fps=19.0)
    p = subprocess.run([sys.executable, str(HERE / "report.py"), str(tmp_path)], capture_output=True, text=True)
    line = [l for l in p.stdout.splitlines() if l.startswith("motionmark")][0]
    assert "not at target fps" in line and "223" not in line, p.stdout


def test_the_server_takes_a_burst_of_parallel_connects_without_refusing():
    """Speedometer's main.mjs fetches six modules at once; socketserver's default listen backlog of 5 refused
    the sixth on Aftermath (M5 Max) and the run hung. The server's backlog leaves room for a burst."""
    import socket
    from http.server import SimpleHTTPRequestHandler
    assert run.Server.request_queue_size >= 64
    srv = run.Server(("127.0.0.1", 0), SimpleHTTPRequestHandler)
    socks = []
    try:
        # no accept loop running: every connect must still be queued by the kernel (the default backlog stops at 5)
        for _ in range(32):
            s = socket.create_connection(srv.server_address, timeout=2)
            socks.append(s)
        assert len(socks) == 32
    finally:
        for s in socks:
            s.close()
        srv.server_close()


def _ab(monkeypatch, tmp_path, rounds, page_sets=None):
    """run.main() with census2x --ab on two stand-in binaries; each arm's run writes a result whose page set is
    the next of `page_sets` (one per run, in order)."""
    for b in ("base-bin", "head-bin"):
        (tmp_path / b).write_bytes(b.encode())
    out = tmp_path / "out"
    calls = []

    def fake_run(cmd, *a, **k):
        n = len(calls)
        calls.append(cmd)
        ps, tree = (page_sets or [])[n] if page_sets else ("p" * 64, "t" * 40)
        (out / ("census2x_hiwave-headless_%02d.json" % n)).write_text(json.dumps(
            {"summary": {"page_set": ps, "page_set_tree": tree, "score": None, "totals": {}, "status": {}, "broken": []}}))
        return subprocess.CompletedProcess(cmd, 0)
    monkeypatch.setattr(run.subprocess, "run", fake_run)
    monkeypatch.setattr(sys, "argv", ["run.py", "--suite", "census2x", "--engine", "hiwave-headless", "--out", str(out),
                                      "--ab", str(tmp_path / "base-bin"), str(tmp_path / "head-bin"),
                                      "--rounds", str(rounds)])
    return run.main(), calls


def test_census2x_ab_refuses_fewer_than_one_round(monkeypatch, tmp_path, capsys):
    # --rounds 0 ran one round and recorded 0. Runs in: python3 -m pytest tools/stress/tests -q.
    rc, calls = _ab(monkeypatch, tmp_path, 0)
    assert rc == 2 and calls == [] and "at least 1" in capsys.readouterr().err


def test_census2x_ab_refuses_arms_or_rounds_on_other_pages(monkeypatch, tmp_path, capsys):
    # Every arm and round must run one page set from one source tree, or the delta is the pages'.
    # Runs in: python3 -m pytest tools/stress/tests -q.
    same = ("p" * 64, "t" * 40)
    rc, calls = _ab(monkeypatch, tmp_path, 2, [same, same, same, ("p" * 64, "u" * 40)])
    err = capsys.readouterr().err
    assert rc == 2 and len(calls) == 4 and "page_set_tree" in err and "not compared" in err, err
    assert not list((tmp_path / "out").glob("census2x_ab_*.json"))


# MEMORY-CUT-NAMED (2026-12-15): parity-capture ends itself at --max-rss-mb (default 6144) with a `cut: memory`
# line on stdout and exit code 0. The 12-15 nightly's JetStream arm "exited" at 1481 s, rc 0, no engine errors, max
# resident 6461800448 bytes (6162 MiB, 18 over the cap): a run that looked like the app quitting.
MEMORY_CUT_LINE = ('{"cut":"memory","error":"cut: memory (resident 6162 MB over the 6144 MB cap, --max-rss-mb)",'
                   '"max_rss_mb":6144,"rss_mb":6162,"settle_stats":{"cut":"memory","cut_short":true,"fell_back":false},'
                   '"status":"cut"}')


def test_a_run_ended_by_the_engines_memory_cap_says_so(tmp_path):
    log = tmp_path / "app.log"
    log.write_text("2026-12-15T04:20:01Z  INFO hiwave::console: net end GET http://127.0.0.1:1/x status=200\n"
                   "parity-capture: cut: memory, resident 6162 MB over the 6144 MB cap\n" + MEMORY_CUT_LINE + "\n")
    assert run.log_memory_cut(log) == {"rss_mb": 6162, "max_rss_mb": 6144}
    # A log with no such line, a page that prints the words, and a missing log are not a cut.
    log.write_text('2026-12-15T04:20:01Z  INFO hiwave::console: {"cut":"memory"} is what the cap prints\n')
    assert run.log_memory_cut(log) is None
    log.write_text("")
    assert run.log_memory_cut(log) is None
    assert run.log_memory_cut(tmp_path / "missing.log") is None


def test_the_memory_cap_can_be_set_for_a_run_and_is_the_engines_own_otherwise(tmp_path):
    base = run.headless_argv(pathlib.Path("pc"), "http://127.0.0.1:1/", tmp_path, 60, None)
    assert "--max-rss-mb" not in base, base
    argv = run.headless_argv(pathlib.Path("pc"), "http://127.0.0.1:1/", tmp_path, 60, None, max_rss_mb=12288)
    assert argv[argv.index("--max-rss-mb") + 1] == "12288", argv
    assert argv[:len(base)] == base


# JS-HEAP-GROWTH: which tests hold on to memory. Each `test` progress event carries the engine's resident MB at that
# moment; a test's growth is the next test's start minus its own.
def test_rss_growth_is_the_difference_between_consecutive_test_starts():
    progress = [{"event": "reporter-loaded", "rss_mb": 100.0}, {"event": "test", "test": "a", "t": 5, "rss_mb": 200.0},
                {"event": "test", "test": "b", "t": 9, "rss_mb": 260.5}, {"event": "test-done", "test": "b", "rss_mb": 999.0},
                {"event": "test", "test": "c", "t": 20, "rss_mb": 250.0}]
    assert run.rss_growth(progress) == [
        {"test": "a", "t": 5, "rss_mb": 200.0, "grew_mb": 60.5},
        {"test": "b", "t": 9, "rss_mb": 260.5, "grew_mb": -10.5},
        {"test": "c", "t": 20, "rss_mb": 250.0, "grew_mb": None}]
    # An event with no reading is skipped, and nothing at all is an empty list.
    assert run.rss_growth([{"event": "test", "test": "x", "rss_mb": None}, {"event": "test", "test": "y"}]) == []
    assert run.rss_growth([]) == []


def test_process_rss_reads_this_process_and_none_for_a_missing_one():
    mine = run.process_rss_mb(os.getpid())
    assert isinstance(mine, float) and mine > 5, mine
    assert run.process_rss_mb(2 ** 22 + 12345) is None


def test_the_resident_memory_probe_is_for_jetstream_runs_only():
    # Atlas's R2 nit on #1924: a `ps` launch per progress event has no place inside a timed Speedometer run.
    assert run.rss_probe_wanted("jetstream", "hiwave-headless") and run.rss_probe_wanted("jetstream", "hiwave")
    for suite in ("speedometer", "motionmark", "census2x", "control"):
        assert not run.rss_probe_wanted(suite, "hiwave-headless"), suite
    assert not run.rss_probe_wanted("jetstream", "chrome")


# STRESS-LADYBIRD-ARM: Ladybird, a release build from source, as a third arm. Its binary comes from --binary or
# STRESS_LADYBIRD (no host path in the repository); its build (commit, preset, CMake options) from the build
# receipt the build job wrote beside its source.
def test_the_ladybird_arm_takes_its_binary_from_the_environment(monkeypatch, tmp_path):
    base = ["run.py", "--suite", "motionmark", "--engine", "ladybird", "--out", str(tmp_path / "out")]
    monkeypatch.delenv(run.TURN_BUDGET_ENV, raising=False)
    monkeypatch.delenv("STRESS_LADYBIRD", raising=False)
    monkeypatch.setattr(sys, "argv", base)
    with pytest.raises(SystemExit) as e:
        run.main()
    assert "STRESS_LADYBIRD" in str(e.value.code), e.value.code
    monkeypatch.setenv("STRESS_LADYBIRD", str(tmp_path / "nothing"))
    with pytest.raises(SystemExit) as e:
        run.main()
    assert "no binary at" in str(e.value.code) and "nothing" in str(e.value.code), e.value.code
    # It has no HiWave watchdog to raise, as Chrome has none.
    monkeypatch.setenv(run.TURN_BUDGET_ENV, "60000")
    with pytest.raises(SystemExit) as e:
        run.main()
    assert "HiWave engines only" in str(e.value.code), e.value.code
    assert not (tmp_path / "out").exists()


def test_census2x_on_ladybird_takes_a_chrome_reference_but_no_hiwave_only_option(monkeypatch, tmp_path):
    monkeypatch.delenv(run.TURN_BUDGET_ENV, raising=False)
    base = ["run.py", "--suite", "census2x", "--engine", "ladybird", "--binary", str(tmp_path / "nothing"),
            "--out", str(tmp_path / "out")]
    for extra in (["--counters"], ["--ab", "a", "b"]):
        monkeypatch.setattr(sys, "argv", base + extra)
        assert run.main() == 2, extra
    monkeypatch.setattr(sys, "argv", base + ["--chrome-ref", str(tmp_path / "ref.json")])
    with pytest.raises(SystemExit) as e:
        run.main()
    assert "no binary at" in str(e.value.code), e.value.code


def test_ladybird_is_started_headless_on_a_fresh_profile_with_its_own_sandbox_off():
    argv = run.ladybird_argv("/l/sandboxed-ladybird", "http://127.0.0.1:1/index.html", "/w/profile-1")
    assert argv[0] == "/l/sandboxed-ladybird" and argv[-1] == "http://127.0.0.1:1/index.html", argv
    for arg in ("--headless=manual", "--profile-path", "/w/profile-1", "--window-width", "1280",
                "--window-height", "800", "--disable-sandbox"):
        assert arg in argv, (arg, argv)
    # The record lists what it was started with, less the run's own paths.
    assert run.LADYBIRD_ARGS == [a for a in argv[1:-1] if a != "/w/profile-1" and a != "--profile-path"]


def test_ladybird_build_is_read_from_its_receipt(monkeypatch, tmp_path):
    binary = tmp_path / "src" / "Build" / "release" / "bin" / "Ladybird.app" / "Contents" / "MacOS" / "ladybird"
    binary.parent.mkdir(parents=True)
    binary.write_bytes(b"not really ladybird")
    receipt = {"engine": "ladybird", "sha": "f" * 40, "preset": "Release",
               "options": {"LADYBIRD_ENABLE_UPDATE_CHECK": "OFF"}, "compiler": "clang 21",
               "built": "2026-12-04T01:16:06-05:00", "executable_sha1": run.sha1(binary)}
    (tmp_path / "build-receipt.json").write_text(json.dumps(receipt))
    monkeypatch.delenv("STRESS_LADYBIRD_RECEIPT", raising=False)
    build = run.ladybird_build(binary)
    assert build == {"commit": "f" * 40, "preset": "Release", "options": {"LADYBIRD_ENABLE_UPDATE_CHECK": "OFF"},
                     "compiler": "clang 21", "built": "2026-12-04T01:16:06-05:00", "receipt_matches_binary": True}, build
    assert run.browser_build("ladybird", binary, "abc") == "ladybird %s Release" % ("f" * 12)
    # A binary the receipt does not describe (rebuilt since) says so; the commit is then only the receipt's word.
    binary.write_bytes(b"rebuilt")
    assert run.ladybird_build(binary)["receipt_matches_binary"] is False
    # STRESS_LADYBIRD_RECEIPT names a receipt kept elsewhere; with none found, the build is unknown, not guessed.
    other = tmp_path / "elsewhere.json"
    other.write_text(json.dumps(dict(receipt, sha="e" * 40)))
    monkeypatch.setenv("STRESS_LADYBIRD_RECEIPT", str(other))
    assert run.ladybird_build(binary)["commit"] == "e" * 40
    monkeypatch.setenv("STRESS_LADYBIRD_RECEIPT", str(tmp_path / "missing.json"))
    assert run.ladybird_build(binary) == {"commit": None, "receipt": "not found"}


def test_the_socket_watch_follows_a_multi_process_engine_to_its_helpers():
    # Ladybird's network, renderer and GPU are child processes of the one run.py starts (and theirs).
    ps = "  PID  PPID\n  10     1\n  11    10\n  12    10\n  13    11\n  14     1\n  15    14\n"
    assert run.descendants([10], ps) == [10, 11, 12, 13]
    assert run.descendants([14], ps) == [14, 15]
    assert run.descendants([99], ps) == [99]


def test_stopping_a_multi_process_engine_ends_its_helpers_too(tmp_path):
    # A helper left running after its run (a Ladybird renderer) would load every run after it.
    spawn = ("import subprocess, sys, time; c = subprocess.Popen([sys.executable, '-c', "
             "'import signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(120)']); "
             "print(c.pid, flush=True); time.sleep(120)")
    proc = run.Proc([sys.executable, "-c", spawn], tmp_path / "app.log", tree=True)
    deadline = __import__("time").time() + 20
    while not (tmp_path / "app.log").read_text().strip() and __import__("time").time() < deadline:
        __import__("time").sleep(0.1)
    helper = int((tmp_path / "app.log").read_text().split()[0])
    assert run.pid_alive(helper)
    proc.stop()
    for _ in range(50):
        if not run.pid_alive(helper):
            break
        __import__("time").sleep(0.1)
    alive = run.pid_alive(helper)
    if alive:
        os.kill(helper, 9)  # this test's own helper, by pid
    assert not alive, "the helper outlived its run"


def _wait(cond, secs=20):
    t = __import__("time")
    end = t.time() + secs
    while not cond() and t.time() < end:
        t.sleep(0.1)
    return cond()


def test_helpers_are_ended_even_when_the_engine_s_main_process_died_first(tmp_path):
    # R2 on #1999 (6392869480): helpers were collected only while the main process was alive, so a Ladybird whose
    # ui process died first left its (reparented) helpers running. They are tracked while the run goes.
    spawn = ("import subprocess, sys, time; c = subprocess.Popen([sys.executable, '-c', "
             "'import signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(120)']); "
             "print(c.pid, flush=True); time.sleep(3)")
    proc = run.Proc([sys.executable, "-c", spawn], tmp_path / "app.log", tree=True)
    assert _wait(lambda: (tmp_path / "app.log").read_text().strip())
    helper = int((tmp_path / "app.log").read_text().split()[0])
    assert _wait(lambda: not proc.alive())  # the main process ends on its own; the helper is reparented
    assert run.pid_alive(helper)
    proc.stop()
    gone = _wait(lambda: not run.pid_alive(helper), 5)
    if not gone:
        os.kill(helper, 9)  # this test's own helper, by pid
    assert gone, "a helper of a main process that died first outlived its run"


def test_a_helper_is_killed_only_while_it_is_still_the_same_process(tmp_path):
    # R2 on #1999: a pid listed during the run may belong to another process by the time it is killed. Each helper's
    # identity (its start time; an exec keeps it) is recorded when it is seen and checked again just before the kill.
    other = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
    try:
        ident = run.process_identity(other.pid)
        assert ident and str(other.pid) not in ident
        assert run.same_process(other.pid, ident)
        assert not run.same_process(other.pid, "Thu Jan  1 00:00:00 1970 not-this-one")
        proc = run.Proc([sys.executable, "-c", "pass"], tmp_path / "app.log", tree=True)
        proc.helpers[other.pid] = "Thu Jan  1 00:00:00 1970 not-this-one"  # its pid, recorded for another process
        proc.stop()
        assert other.poll() is None, "a process that took a helper's pid was killed"
    finally:
        other.kill()
        other.wait()



def test_a_helper_that_execs_into_another_command_is_still_the_same_process(tmp_path):
    # Gate 246 on #2010: a process that execs (aftermath's venv python re-execs into Python.app; a real helper may
    # exec too) keeps its pid and start time but changes its command. It is the same process, so it is still killed.
    helper = subprocess.Popen([sys.executable, "-c",
                               "import os, time; time.sleep(1.0); os.execv('/bin/sleep', ['sleep', '61'])"])
    try:
        ident = run.process_identity(helper.pid)
        deadline = time.time() + 10
        while "sleep 61" not in (subprocess.run(["ps", "-p", str(helper.pid), "-o", "command="], capture_output=True,
                                                text=True).stdout) and time.time() < deadline:
            time.sleep(0.1)
        assert run.same_process(helper.pid, ident), "the exec'd helper no longer counts as itself"
        proc = run.Proc([sys.executable, "-c", "pass"], tmp_path / "app.log", tree=True)
        proc.helpers[helper.pid] = ident
        proc.stop()
        helper.wait(timeout=10)
        assert helper.returncode is not None, "an exec'd helper was left running"
    finally:
        if helper.poll() is None:
            helper.kill()
            helper.wait()

# #1999 follow-up (coordinator 12-17): the sandbox's own deny log is a detector for every sandboxed engine. Any
# outbound connect the loopback-only sandbox refused to a process of the run's tree, during the run, makes it invalid.
DENY_LOG = """Timestamp               Ty Process[PID:TID]
2026-12-17 10:43:44.076 E  kernel[0:108072a] (Sandbox) Sandbox: RequestServer(4242) deny(1) network-outbound remote:*:80
2026-12-17 10:43:45.001 E  kernel[0:144c] (Sandbox) 12 duplicate reports for Sandbox: WebContent(4243) deny(1) network-outbound /private/var/run/mDNSResponder
2026-12-17 10:43:45.500 E  kernel[0:144c] (Sandbox) Sandbox: nsattributedstringagent(24971) deny(1) network-outbound /private/var/run/mDNSResponder
2026-12-17 10:43:46.661 E  kernel[0:144c] (Sandbox) Sandbox: RequestServer(4242) deny(1) file-read-data /etc/hosts
"""


def test_the_sandbox_deny_log_names_the_run_s_refused_connects_and_nothing_else():
    got = run.sandbox_denials_from(DENY_LOG, {4242, 4243})
    assert got == ["RequestServer(4242) network-outbound remote:*:80",
                   "WebContent(4243) network-outbound /private/var/run/mDNSResponder"], got
    assert run.sandbox_denials_from(DENY_LOG, {1}) == []


def test_a_refused_connect_makes_the_run_off_machine():
    left = run.off_machine("ladybird", None, [], [], None, denials=["RequestServer(4242) network-outbound remote:*:80"])
    assert left == {"sandbox_denials": ["RequestServer(4242) network-outbound remote:*:80"]}
    assert run.off_machine("ladybird", None, [], [], None, denials=[]) == {}


@pytest.mark.skipif(sys.platform != "darwin", reason="the loopback-only sandbox is macOS sandbox-exec")
def test_a_process_under_the_stress_sandbox_that_tries_to_leave_is_seen_in_the_deny_log(tmp_path):
    # 203.0.113.1 is TEST-NET-3 (RFC 5737): the sandbox refuses the connect, nothing leaves the machine.
    t0 = __import__("time").time()
    probe = tmp_path / "leave.py"
    probe.write_text("import socket\ns = socket.socket()\ns.settimeout(3)\n"
                     "try:\n    s.connect(('203.0.113.1', 80))\nexcept OSError:\n    pass\n")
    launcher = run.sandboxed(sys.executable, tmp_path)
    p = subprocess.Popen([str(launcher), str(probe)])
    p.wait(timeout=30)
    got = []
    for _ in range(20):  # the kernel's report reaches the log asynchronously
        got = run.sandbox_denials(t0, __import__("time").time(), {p.pid}) or []
        if got:
            break
        __import__("time").sleep(1)
    if not got and not (run.sandbox_denials(t0, __import__("time").time(), set(range(1, 1 << 22))) or []):
        pytest.skip("this machine logs no sandbox network denials at all (the kernel's sandbox reports are off here)")
    assert got and "network-outbound" in got[0], got


def test_the_deny_log_counts_only_when_this_run_s_own_canary_is_seen_in_it(tmp_path, monkeypatch):
    # A machine whose kernel does not report sandbox denials would read as "nothing refused" for a run it never saw
    # (fail open). Each run's check starts a canary under the same sandbox, outside the run's tree; only if the
    # canary's own refused connect is in the log does the run's answer stand.
    calls = []

    def log(t0, t1, pids):
        calls.append(set(pids))
        return []  # the log answers, but shows nothing: not even the canary
    monkeypatch.setattr(run, "sandbox_denials", log)
    monkeypatch.setattr(run, "DENY_CANARY_WAIT_S", 0.2)
    assert run.deny_log_check(0, 1, {4242}, tmp_path) == (None, False)

    def log2(t0, t1, pids):
        return ["Python(%d) network-outbound remote:*:80" % next(iter(pids))] if 4242 not in pids else ["x(4242) network-outbound remote:*:80"]
    monkeypatch.setattr(run, "sandbox_denials", log2)
    denials, ok = run.deny_log_check(0, 1, {4242}, tmp_path)
    assert ok and denials == ["x(4242) network-outbound remote:*:80"], (denials, ok)


def test_without_stress_suites_the_runner_stops_and_never_reads_a_home_folder(tmp_path):
    """~/zg-measure is another seat's and off limits, reading included: no default may lead there."""
    import os
    import subprocess
    here = pathlib.Path(run.__file__).resolve().parent
    main = (here / "run.py").read_text().split("\ndef main(")[1]
    # Before the wait for a quiet machine: on a busy one this test ran into its own time limit (2026-12-24).
    assert main.index("suites_dir()") < main.index("wait_for_load(")
    trap = tmp_path / "zg-measure" / "stress-suites" / "Speedometer" / ".git"
    trap.mkdir(parents=True)
    env = {k: v for k, v in os.environ.items() if k != "STRESS_SUITES"} | {"HOME": str(tmp_path)}
    for cmd in ([sys.executable, str(here / "run.py"), "--suite", "speedometer", "--engine", "hiwave-headless", "--binary", "/bin/echo"],
                ["bash", str(here / "fetch.sh")]):
        r = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
        assert r.returncode != 0 and "STRESS_SUITES" in r.stderr, r.stderr
    assert "zg-measure" not in "".join((here / f).read_text().split("def suites_dir")[0] for f in ("run.py", "report.py", "fetch.sh"))
