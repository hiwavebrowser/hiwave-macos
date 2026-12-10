#!/usr/bin/env python3
"""Tests for tools/nav_sweep/sweep.py: classification and the home's script navigation (no
browser), and one loopback sweep with parity-capture when a binary is built
(PARITY_CAPTURE_BIN, else target/release, target/parity or target/debug; skipped without one).

  python3 tools/nav_sweep/test_sweep.py
"""
import argparse
import http.server
import os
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
            with tempfile.TemporaryDirectory() as out:
                return sweep.sweep_site(args, {"id": "loop", "url": url}, None, Path(out))
        finally:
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
