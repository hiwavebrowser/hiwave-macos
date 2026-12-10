#!/usr/bin/env python3
"""Unit tests for tools/nav_sweep/sweep.py's classification (no browser).

  python3 tools/nav_sweep/test_sweep.py
"""
import sys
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


if __name__ == "__main__":
    unittest.main()
