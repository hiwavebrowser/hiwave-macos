#!/usr/bin/env python3
"""NAV-FOLLOW-HOME-SCRIPT-NAV: the real-site board's RustKit captures follow the page's own script
navigations, as the app does. reddit's home is a JS interstitial whose script submits a GET form on
DOMContentLoaded; a capture that stops at the first document scores (and archives) the interstitial,
not the page a user lands on. Running the page's own script is ordinary browsing: the capture only
loads the URL the script asked for.

  python3 scripts/tests/test_realsite_follow_script_nav.py
"""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO / "scripts"))
sys.path.insert(0, str(HERE))

import realsite_board  # noqa: E402
from test_realsite_app_budget import score  # noqa: E402

APP_SOURCE = REPO / "crates" / "hiwave-app" / "src" / "webview_rustkit.rs"


class FollowScriptNav(unittest.TestCase):
    def test_every_rustkit_capture_follows_script_navigation(self):
        _, captures = score(133, 15000)  # the primary capture and the app-budget arm
        self.assertEqual(len(captures), 2)
        for cmd in captures:
            self.assertIn("--follow-script-navigation", cmd)
            self.assertEqual(cmd[cmd.index("--follow-script-navigation") + 1], "3")

    def test_the_flag_is_checked_against_the_binary(self):
        self.assertIn("--follow-script-navigation", realsite_board.capture_flags(False))
        self.assertIn("--follow-script-navigation", realsite_board.capture_flags(True))

    def test_the_app_follows_script_navigation(self):
        # Why the board follows: the app's content engine does. If the app stops, the board must too.
        self.assertIn(".follows_script_navigation(true)", APP_SOURCE.read_text())


if __name__ == "__main__":
    unittest.main()
