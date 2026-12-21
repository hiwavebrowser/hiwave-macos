#!/usr/bin/env python3
"""scripts/gate/paths.toml + paths.py (review/gate redesign, 2026-12-21): a PR's changed paths decide which checks
can be affected. docs, scripts and tests take CI only; layout and css add board, campaign and WPT; the JS engine
test262 and the JS suites; app and UI startup and the real window; http the replay pair. A path no rule names takes
every stage. The pre-merge smoke (smoke.py) runs the suites, startup and real-window part.

Pure Python standard library only (script-guards CI lane).
Run: python3 scripts/tests/test_gate_paths.py
"""
import sys
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts" / "gate"))
import paths  # noqa: E402


def plan(*files):
    return paths.plan(list(files), REPO)


class PathMap(unittest.TestCase):
    def test_the_map_loads_and_names_only_known_stages(self):
        paths.load()

    def test_docs_scripts_and_tests_are_ci_only(self):
        for f in ("docs/GATES.md", "crates/rustkit-layout/README.md", "scripts/gate/gate.py", ".github/workflows/parity.yml",
                  "fixtures/anim_gate/fade.html"):
            p = plan(f)
            self.assertEqual((p["stages"], p["smoke"], p["suites"]), (["ci"], [], []), f)

    def test_a_crate_test_file_runs_only_that_crates_suite(self):
        p = plan("crates/rustkit-engine/src/tests/flex_gap_tests.rs")
        self.assertEqual(p["smoke"], ["suites"])
        self.assertEqual(p["suites"], [{"crate": "rustkit-engine", "args": "test -p rustkit-engine --features headless --lib",
                                        "filters": ["flex_gap_tests"]}])

    def test_layout_source_adds_board_campaign_and_wpt_for_the_tip_gate(self):
        p = plan("crates/rustkit-layout/src/flex.rs")
        self.assertEqual(p["smoke"], ["suites", "startup"])
        self.assertEqual(p["tip_gate"], ["board", "campaign", "wpt"])
        self.assertEqual([s["crate"] for s in p["suites"]], ["rustkit-layout"])

    def test_js_engine_adds_test262_and_the_js_suites(self):
        self.assertEqual(plan("crates/rustkit-js/src/lib.rs")["tip_gate"], ["js_suites", "test262"])

    def test_the_vendored_js_engine_runs_its_users_suites(self):
        p = plan("third_party/boa_engine/src/builtins/promise/mod.rs", "third_party/boa_engine/patches/interrupt.md",
                 "crates/rustkit-js/tests/vm_interrupt_promises.rs")
        self.assertEqual([s["crate"] for s in p["suites"]], ["rustkit-bindings", "rustkit-js"])
        self.assertEqual(p["smoke"], ["suites", "startup"])
        self.assertEqual(p["tip_gate"], ["js_suites", "test262"])

    def test_app_and_ui_add_the_real_window(self):
        self.assertEqual(plan("crates/hiwave-app/src/ui/chrome.html")["smoke"], ["suites", "startup", "realwindow"])

    def test_http_adds_the_replay_pair(self):
        self.assertIn("rs_pair_replay", plan("crates/rustkit-http/src/client.rs")["tip_gate"])

    def test_an_engine_lib_rs_change_runs_the_whole_engine_suite(self):
        p = plan("crates/rustkit-engine/src/lib.rs", "crates/rustkit-engine/src/tests/a_tests.rs")
        self.assertEqual(p["suites"][0]["filters"], [])

    def test_an_unmapped_path_or_the_workspace_manifest_takes_every_stage(self):
        for f in ("some/new/place.txt", "Cargo.lock"):
            self.assertEqual(set(plan(f)["stages"]) - {"ci"}, set(paths.ALL), f)



class SmokeHelpers(unittest.TestCase):
    def test_a_timed_run_holds_the_window_only_while_its_pid_lives(self):
        import os
        import tempfile
        import smoke
        with tempfile.TemporaryDirectory() as t:
            share = Path(t)
            self.assertFalse(smoke.timed_holds(share))
            (share / "gate.busy").write_text("periodic-mm since 06:00 pid %d" % os.getpid())
            self.assertTrue(smoke.timed_holds(share))
            (share / "gate.busy").write_text("periodic-mm since 06:00 pid 999999")
            self.assertFalse(smoke.timed_holds(share))

    def test_the_window_runs_startup_then_the_smoke_set(self):
        import smoke
        self.assertIn("h16_click_nav", smoke.rw_smoke_checks())
        self.assertEqual(smoke.STARTUP_CHECK, "a2_chrome_boots")


if __name__ == "__main__":
    unittest.main()
