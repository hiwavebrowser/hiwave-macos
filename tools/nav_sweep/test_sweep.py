#!/usr/bin/env python3
"""Tests for tools/nav_sweep/sweep.py: classification and the home's script navigation (no
browser), and one loopback sweep with parity-capture when a binary is built
(PARITY_CAPTURE_BIN, else target/release, target/parity or target/debug; skipped without one).

  python3 tools/nav_sweep/test_sweep.py
"""
import argparse
import gzip
import http.server
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sweep  # noqa: E402

LINK = {"href": "https://a.test/next", "x": 10, "y": 10}


def hop(probe=None, navigate=None, asked=None, load=None, status="ok"):
    h = {"n": 1, "link": LINK, "click": {"status": status, "probe": probe or {}, "navigate": navigate,
                                          "navigation_requested": asked}}
    h["target"] = navigate or asked
    if load is not None:
        h["load"] = load
    return h


class Classify(unittest.TestCase):
    def test_a_link_that_loads_a_page_is_ok(self):
        load = {"status": "ok", "stats": {"text": 900, "boxes": 300}}
        self.assertEqual(sweep.classify(hop(navigate=LINK["href"], load=load)), "ok")

    def test_a_target_that_answers_an_error_is_blocked_or_refused(self):
        load = {"status": "error", "error": "Failed to load URL: HTTP 403"}
        self.assertEqual(sweep.classify(hop(navigate=LINK["href"], load=load)), "blocked-or-refused")

    def test_an_almost_empty_target_is_blank(self):
        load = {"status": "ok", "stats": {"text": 3, "boxes": 2}}
        self.assertEqual(sweep.classify(hop(asked=LINK["href"], load=load)), "loaded-blank")

    def test_a_timed_out_load_is_a_hang(self):
        self.assertEqual(sweep.classify(hop(navigate=LINK["href"], load={"status": "timeout"})), "crash-or-hang")
        self.assertEqual(sweep.classify(hop(status="timeout")), "crash-or-hang")

    def test_a_click_that_never_reached_the_link_did_nothing(self):
        probe = {"reached": False}
        self.assertEqual(sweep.classify(hop(probe=probe)), "click-did-nothing")

    def test_a_cancelled_click_with_no_navigation_is_script_no_navigation(self):
        probe = {"reached": True, "target": LINK["href"], "prevented": True, "hrefBefore": "u", "hrefAfter": "u"}
        self.assertEqual(sweep.classify(hop(probe=probe)), "script-no-navigation")

    def test_a_same_document_route_change_with_new_text_is_spa_ok(self):
        probe = {"reached": True, "target": LINK["href"], "prevented": True, "hrefBefore": "u", "hrefAfter": "v",
                 "textBefore": 10, "textAfter": 900}
        self.assertEqual(sweep.classify(hop(probe=probe)), "spa-ok")

    def test_an_uncancelled_click_that_started_nothing_did_nothing(self):
        probe = {"reached": True, "target": LINK["href"], "prevented": False, "hrefBefore": "u", "hrefAfter": "u"}
        self.assertEqual(sweep.classify(hop(probe=probe)), "click-did-nothing")

    def test_a_click_run_that_errored_is_a_harness_error_not_a_click_failure(self):
        # R2 on #1830: e.g. the home failed to reload; the probe is empty, the click never ran.
        self.assertEqual(sweep.classify(hop(status="error")), "harness-error")
        h = hop(status="error")
        h["class"] = sweep.classify(h)
        h["chrome"] = {"navigated": "none"}
        self.assertEqual(sweep.vs_chrome(h), "harness-error", "never turned into same-as-chrome")

    def test_a_click_run_skipped_by_the_live_cap_is_its_own_class(self):
        self.assertEqual(sweep.classify(hop(status="skipped")), "not-run-live-cap")

    def test_a_click_run_whose_final_read_failed_is_a_harness_error(self):
        # R2 6283648005 nit: status ok, but the READ_JS step errored, so the probe is empty.
        h = hop()
        h["click"]["read_status"] = "error"
        self.assertEqual(sweep.classify(h), "harness-error")

    def test_js_value_unwraps_execute_scripts_string(self):
        self.assertEqual(sweep.js_value('String("{\\"a\\":1}")'), '{"a":1}')


class HomeScriptNav(unittest.TestCase):
    """NAV-FOLLOW-HOME-SCRIPT-NAV: the home capture follows the page's own script navigation; a HAR
    that lacks where it went falls back to a live home."""

    def test_a_followed_hop_the_replay_missed_needs_live(self):
        self.assertTrue(sweep.replay_lacks_script_nav({"status": "ok", "script_navigations": [{"url": "u", "status": 404}]}))
        self.assertTrue(sweep.replay_lacks_script_nav({"status": "error", "error": "Failed to load script navigation 1 (u): x"}))
        self.assertFalse(sweep.replay_lacks_script_nav({"status": "ok", "script_navigations": [{"url": "u", "status": 200}]}))
        self.assertFalse(sweep.replay_lacks_script_nav({"status": "ok"}))
        self.assertFalse(sweep.replay_lacks_script_nav({"status": "error", "error": "Failed to load URL: HTTP 403"}))

    def test_load_home_follows_and_falls_back_to_live(self):
        calls = []

        def fake_capture(args, url, actions, work, tag, proxy=None, timeout_ms=None, extra=()):
            calls.append((url, proxy, tag, list(extra)))
            hop = {"url": "http://h.test/landed", "status": 404 if proxy else 200}
            return {"status": "ok", "script_navigations": [hop]}, []

        class FakeReplay:
            home, proxy = "http://h.test/", "http://127.0.0.1:1"

        args = argparse.Namespace(redirects=3)
        real, sweep.capture = sweep.capture, fake_capture
        try:
            home, proxy, source, res, _ = sweep.load_home(args, {"url": "http://h.test/"}, FakeReplay(), Path("run1"), ".")
        finally:
            sweep.capture = real
        self.assertEqual((home, proxy, source), ("http://h.test/", None, "live (script nav)"))
        self.assertEqual([c[1] for c in calls], ["http://127.0.0.1:1", None])
        self.assertTrue(all(c[3] == ["--follow-script-navigation", "3"] for c in calls))
        self.assertEqual(res["script_navigations"][0]["status"], 200)


class LiveBudgetTest(unittest.TestCase):
    """R2 on #1830: live traffic to a site is rate-limited by the tool: a minimum gap between live
    loads to one host, and a cap on live loads per site per run."""

    def test_defaults_are_conservative(self):
        b = sweep.LiveBudget()
        self.assertGreaterEqual(b.gap_s, 2.0)
        self.assertLessEqual(b.cap, 6)

    def test_loads_to_one_host_are_spaced_by_the_gap(self):
        now, slept = [100.0], []
        b = sweep.LiveBudget(gap_s=2.0, cap=6, clock=lambda: now[0], sleep=lambda s: (slept.append(s), now.__setitem__(0, now[0] + s)))
        self.assertTrue(b.take("https://a.test/x"))
        now[0] += 0.5
        self.assertTrue(b.take("https://a.test/y"))
        self.assertEqual(slept, [1.5])
        self.assertTrue(b.take("https://b.test/"), "another host is not held back")
        self.assertEqual(slept, [1.5])

    def test_the_cap_counts_live_loads_per_site(self):
        b = sweep.LiveBudget(gap_s=0, cap=2, clock=lambda: 0.0, sleep=lambda s: None)
        self.assertTrue(b.take("https://a.test/"))
        self.assertTrue(b.take("https://a.test/1"))
        self.assertFalse(b.take("https://a.test/2"))
        self.assertEqual(b.skipped, 1)
        b.new_site()
        self.assertTrue(b.take("https://a.test/"))

    def test_reserve_takes_what_the_cap_leaves_without_sleeping(self):
        slept = []
        b = sweep.LiveBudget(gap_s=2.0, cap=6, clock=lambda: 0.0, sleep=slept.append)
        for i in range(4):
            b.take("https://a.test/%d" % i)
        slept.clear()
        self.assertEqual(b.reserve(3), 2)
        self.assertEqual(b.used, 6)
        self.assertEqual(slept, [], "the Chrome script paces its own loads")

    def test_a_live_capture_counts_its_followed_script_navigations(self):
        # R2 6283648005: each followed hop is a live page load of its own.
        with tempfile.TemporaryDirectory() as d:
            stub = Path(d) / "pc"
            stub.write_text("#!/bin/sh\necho '{\"status\": \"ok\", \"script_navigations\": [{}, {}]}'\n")
            stub.chmod(0o755)
            args = argparse.Namespace(bin=str(stub), timeout_ms=1000, max_load=1e9)
            real, sweep.LIVE = sweep.LIVE, sweep.LiveBudget(gap_s=0, cap=6)
            try:
                sweep.capture(args, "https://a.test/", [], d, "t")
                live = sweep.LIVE.used
                sweep.capture(args, "https://a.test/", [], d, "r", proxy="http://127.0.0.1:1")
                replay = sweep.LIVE.used
            finally:
                sweep.LIVE = real
        self.assertEqual(live, 3, "the capture and its two followed hops")
        self.assertEqual(replay, 3, "a replay capture is not live")

    def test_the_gap_counts_from_the_end_of_a_live_load(self):
        # R1 6283951241: the gap was stamped when a load was granted, so a 3 s capture left the next
        # load to the host only 1.69 s after the last one ended. The clock advances during capture.
        now, slept = [1000.0], []
        b = sweep.LiveBudget(gap_s=2.0, cap=6, clock=lambda: now[0],
                             sleep=lambda t: (slept.append(t), now.__setitem__(0, now[0] + t)))

        class Done:
            stdout, stderr, returncode = '{"status": "ok"}\n', "", 0

        def slow_run(cmd, **kw):
            now[0] += 3.0  # the capture's own load takes 3 s
            return Done()

        real_live, real_run = sweep.LIVE, sweep.subprocess.run
        sweep.LIVE, sweep.subprocess.run = b, slow_run
        try:
            args = argparse.Namespace(bin="pc", timeout_ms=1000, max_load=1e9)
            with tempfile.TemporaryDirectory() as d:
                sweep.capture(args, "https://a.test/", [], d, "one")
                now[0] += 0.5
                sweep.capture(args, "https://a.test/next", [], d, "two")
        finally:
            sweep.LIVE, sweep.subprocess.run = real_live, real_run
        self.assertEqual(slept, [1.5], "a full gap after the first load ended")

    def test_a_capped_capture_is_not_run(self):
        b = sweep.LiveBudget(gap_s=0, cap=0)
        real, sweep.LIVE = sweep.LIVE, b
        try:
            args = argparse.Namespace(bin="/nonexistent", timeout_ms=1000, max_load=1e9)
            with tempfile.TemporaryDirectory() as d:
                res, _ = sweep.capture(args, "https://a.test/", [], d, "t")
        finally:
            sweep.LIVE = real
        self.assertEqual(res["status"], "skipped")


class LocalOnlyOutput(unittest.TestCase):
    """R2 6296971239: query strings can carry tokens and the HAR copy cookies."""

    def test_results_json_drops_queries_and_fragments(self):
        results = [{"site": "a", "home": "https://a.test/?sid=1", "hops": [
            {"link": {"href": "https://a.test/p?token=2#f", "text": "keep ? this"},
             "click": {"navigate": "https://a.test/p?token=2", "navigation_requested": "https://a.test/q#frag"},
             "target": "https://a.test/p?token=2",
             "load": {"final_url": "https://b.test/x?y=3", "script_redirects": ["https://b.test/r?z=4"]},
             "chrome": {"url": "https://a.test/c?w=5#g"}}]}]
        with tempfile.TemporaryDirectory() as d:
            sweep.write_results(Path(d), None, results)
            text = (Path(d) / "results.json").read_text()
            got = json.loads(text)["results"][0]
        for needle in ("sid=1", "token=2", "#f", "#frag", "y=3", "z=4", "w=5", "#g"):
            self.assertNotIn(needle, text)
        hop = got["hops"][0]
        self.assertEqual(got["home"], "https://a.test/")
        self.assertEqual(hop["link"]["href"], "https://a.test/p")
        self.assertEqual(hop["link"]["text"], "keep ? this", "only URLs are cut")
        self.assertEqual(hop["load"]["script_redirects"], ["https://b.test/r"])
        self.assertEqual(results[0]["home"], "https://a.test/?sid=1", "the sweep's own record keeps them")

    def test_urls_inside_text_lose_their_query_in_results_and_report(self):
        # R2 6297402096: error messages and console samples quote URLs too, and report.md is shared.
        err = "load failed: https://a.test/p?token=9#f refused (see https://b.test/x?sid=8)"
        results = [{"site": "a", "home": "https://a.test/", "home_source": "live", "home_load_ms": 5,
                    "hops": [{"n": 1, "link": {"href": "https://a.test/p", "text": "p"}, "class": "harness-error",
                              "click": {"status": "error", "error": err},
                              "load": {"status": "error", "error": err, "console_error_sample": [err]}}]}]
        args = argparse.Namespace(bin=str(sweep.REPO / "target" / "release" / "parity-capture"), hops=1,
                                  click_live_ms=1500)
        with tempfile.TemporaryDirectory() as d:
            sweep.write_results(Path(d), None, results)
            sweep.write_report(Path(d), results, args)
            text = (Path(d) / "results.json").read_text()
            md = (Path(d) / "report.md").read_text()
        for out in (text, md):
            for needle in ("token=9", "#f", "sid=8"):
                self.assertNotIn(needle, out)
        self.assertIn("https://a.test/p refused (see https://b.test/x)", text)
        self.assertNotIn(str(Path.home()), md, "no home directory in the shared report")

    def test_the_chrome_side_removes_its_spec_and_answer(self):
        # R2 6297402096: chrome-in.json and chrome-out.json hold full URLs, as chrome.har is removed.
        with tempfile.TemporaryDirectory() as d:
            work = Path(d)
            rec = {"site": "a", "home": "https://a.test/?sid=1",
                   "hops": [{"n": 1, "class": "click-did-nothing", "link": {"href": "https://a.test/p?t=2", "x": 1, "y": 1}}]}

            def fake_node(cmd, **kw):
                Path(cmd[3]).write_text(json.dumps({"hops": [{"n": 1, "navigated": "none"}]}))

            args = argparse.Namespace(chrome_all=False, max_load=1e9)
            real_live, real_run = sweep.LIVE, sweep.subprocess.run
            sweep.LIVE, sweep.subprocess.run = sweep.LiveBudget(gap_s=0, cap=6), fake_node
            try:
                sweep.chrome_side(args, rec, None, work)
            finally:
                sweep.LIVE, sweep.subprocess.run = real_live, real_run
            self.assertEqual(rec["hops"][0]["chrome"], {"n": 1, "navigated": "none"})
            self.assertEqual(sorted(p.name for p in work.iterdir()), [])

    def test_the_out_directory_ignores_itself(self):
        # --out can be anywhere, the repo included: nothing written there is ever committed.
        with tempfile.TemporaryDirectory() as d:
            sweep.write_results(Path(d), None, [])
            self.assertEqual((Path(d) / ".gitignore").read_text().split(), ["*"])

    def test_capture_asks_for_whole_urls_to_follow(self):
        with tempfile.TemporaryDirectory() as d:
            stub, argv = Path(d) / "pc", Path(d) / "argv"
            stub.write_text("#!/bin/sh\necho \"$@\" > %s\necho '{\"status\": \"ok\"}'\n" % argv)
            stub.chmod(0o755)
            args = argparse.Namespace(bin=str(stub), timeout_ms=1000, max_load=1e9)
            sweep.capture(args, "https://a.test/", [], d, "t", proxy="http://127.0.0.1:1")
            self.assertIn("--nav-keep-query", argv.read_text().split())

    def test_closing_the_replay_removes_its_har_copy(self):
        with tempfile.TemporaryDirectory() as d:
            har_gz = Path(d) / "in.har.gz"
            with gzip.open(har_gz, "wt") as f:
                json.dump({"log": {"entries": []}}, f)
            replay = sweep.Replay(har_gz, d)
            self.assertTrue(replay.har.exists())
            replay.close()
            self.assertFalse(replay.har.exists())


class ChromeSideBudget(unittest.TestCase):
    """R2 6283648005: every Chrome click target is a live load (the HAR never holds where a click
    goes), and the home too without a HAR; the script gets the gap in both modes."""

    def run_chrome_side(self, with_har, used_before, last_live=None, now=1000.0):
        sent, slept = {}, []

        def fake_run(cmd, **kw):
            spec = json.loads(Path(cmd[2]).read_text())
            sent.update(spec)
            Path(cmd[3]).write_text(json.dumps({"hops": [{"n": h["n"], "navigated": "none"} for h in spec["hops"]]}))

        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            inputs = d / "inputs"
            (inputs / "s").mkdir(parents=True)
            if with_har:
                with gzip.open(inputs / "s" / "chrome.har.gz", "wt") as f:
                    f.write('{"log": {"entries": []}}')
            rec = {"site": "s", "home": "https://a.test/", "hops": [
                {"n": n, "class": "click-did-nothing", "link": {"href": "https://a.test/%d" % n, "x": 1, "y": 1}}
                for n in (1, 2, 3)]}
            budget = sweep.LiveBudget(gap_s=2.0, cap=6, clock=lambda: now, sleep=slept.append)
            budget.used = used_before
            if last_live is not None:
                budget.last["a.test"] = last_live
            real_live, real_run = sweep.LIVE, sweep.subprocess.run
            sweep.LIVE, sweep.subprocess.run = budget, fake_run
            try:
                sweep.chrome_side(argparse.Namespace(chrome_all=False, max_load=1e9), rec, inputs, d)
            finally:
                sweep.LIVE, sweep.subprocess.run = real_live, real_run
        return sent, budget, slept, rec

    def test_with_a_har_each_click_target_counts_and_is_gapped(self):
        sent, budget, slept, rec = self.run_chrome_side(True, 4)
        self.assertEqual(len(sent["hops"]), 2, "only what the cap leaves")
        self.assertEqual(budget.used, 6)
        self.assertEqual(sent["gap_ms"], 2000)
        self.assertEqual(rec["chrome_live_capped"], 1)
        self.assertEqual(slept, [])

    def test_without_a_har_the_home_counts_too(self):
        sent, budget, slept, _ = self.run_chrome_side(False, 2)
        self.assertEqual(len(sent["hops"]), 2, "two units per hop: home and click target")
        self.assertEqual(budget.used, 6)
        self.assertEqual(sent["gap_ms"], 2000)
        self.assertEqual(slept, [], "no Python-side sleep per hop")

    def test_chromes_first_hop_waits_out_the_last_rustkit_live_load(self):
        # R2 6283725259 follow-up 2: RustKit's last live load to the host was 0.5 s ago.
        for with_har in (True, False):
            _, budget, slept, _ = self.run_chrome_side(with_har, 0, last_live=999.5)
            self.assertEqual(slept, [1.5], "with_har=%s" % with_har)
            self.assertIn("a.test", budget.last)


@unittest.skipUnless(shutil.which("node"), "no node")
class ChromePacing(unittest.TestCase):
    """R2 6283725259 follow-up 1: without a recording, Chrome's click comes a full gap after its
    home load (both live, same host); with one, the home is not live and 500 ms settles it."""

    def pacing(self, spec):
        js = ("import {settleAfterHomeMs} from %s; console.log(settleAfterHomeMs(%s));"
              % (json.dumps((Path(sweep.__file__).with_name("pacing.mjs")).as_uri()), json.dumps(spec)))
        p = subprocess.run(["node", "--input-type=module", "-e", js], capture_output=True, text=True, timeout=30)
        self.assertEqual(p.returncode, 0, p.stderr)
        return int(p.stdout.strip())

    def test_live_home_waits_the_full_gap_before_the_click(self):
        self.assertEqual(self.pacing({"har": None, "gap_ms": 2000}), 2000)

    def test_a_recorded_home_settles_500_ms(self):
        self.assertEqual(self.pacing({"har": "/x.har", "gap_ms": 2000}), 500)
        self.assertEqual(self.pacing({"har": None, "gap_ms": 0}), 500)

    def test_chrome_clicks_uses_it(self):
        src = Path(sweep.__file__).with_name("chrome_clicks.mjs").read_text()
        self.assertIn("settleAfterHomeMs(input)", src)


LANDED = b"""<body style=margin:0><nav><a href="/one" style="display:block;height:40px">one</a>
<a href="/two" style="display:block;height:40px">two</a></nav><p>landed</p></body>"""
# The page's own script submits a GET form on DOMContentLoaded, as a JS interstitial does.
INTERSTITIAL = b"""<body><p>one moment</p><form id=f method=get action="/landed"><input type=hidden name=js value=1></form>
<script>document.addEventListener('DOMContentLoaded', function () { document.getElementById('f').submit(); });</script></body>"""


class Pages(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = self.path.split("?")[0]
        body = {"/": INTERSTITIAL, "/landed": LANDED}.get(path, b"<p>page %s</p>" % path.encode() + b" text" * 40)
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *a):
        pass


def capture_bin():
    env = os.environ.get("PARITY_CAPTURE_BIN")
    if env:
        return env
    for prof in ("release", "parity", "debug"):
        p = sweep.REPO / "target" / prof / "parity-capture"
        if p.exists():
            return str(p)
    return None


@unittest.skipUnless(capture_bin(), "no parity-capture binary built")
class LoopbackSweep(unittest.TestCase):
    def sweep_home(self, redirects):
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            url = "http://127.0.0.1:%d/" % server.server_address[1]
            args = argparse.Namespace(bin=capture_bin(), hops=1, click_live_ms=300, timeout_ms=15000, max_load=1e9,
                                      redirects=redirects, chrome=False, chrome_all=False)
            real, sweep.LIVE = sweep.LIVE, sweep.LiveBudget(gap_s=0.2, cap=6)
            with tempfile.TemporaryDirectory() as out:
                return sweep.sweep_site(args, {"id": "loop", "url": url}, None, Path(out))
        finally:
            sweep.LIVE = real
            server.shutdown()
            server.server_close()

    def test_links_are_discovered_on_the_page_the_home_script_lands_on(self):
        rec = self.sweep_home(3)
        self.assertEqual(rec["home_status"], "ok", rec.get("home_error"))
        self.assertEqual(rec["home_source"], "live")
        self.assertEqual([h["url"].rsplit("/", 1)[1] for h in rec["home_script_navigations"]], ["landed"])
        self.assertEqual(rec["candidates"], 2)
        self.assertEqual(rec["hops"][0]["class"], "ok", rec["hops"][0])

    def test_without_following_the_interstitial_has_no_links(self):
        rec = self.sweep_home(0)
        self.assertEqual(rec.get("outcome"), "no-links")


if __name__ == "__main__":
    unittest.main()
