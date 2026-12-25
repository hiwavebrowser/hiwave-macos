#!/usr/bin/env python3
"""scripts/gate/paths.toml + paths.py: a PR's changed paths decide which checks run (docs/GATES.md, Path-to-stage map).

Pure Python standard library only (script-guards CI lane).
Run: python3 scripts/tests/test_gate_paths.py
"""
import sys
import unittest
import unittest.mock
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts" / "gate"))
import paths  # noqa: E402
import stages  # noqa: E402


def pkg(name, deps=(), tests=(), kinds=("lib",)):
    return {"id": name + " 0.1", "name": name, "dependencies": [{"name": d, "path": "/x/" + d} for d in deps],
            "targets": [{"name": name, "kind": list(kinds)}] + [{"name": t, "kind": ["test"]} for t in tests]}


META = {"workspace_members": ["%s 0.1" % n for n in ("rustkit-layout", "rustkit-engine", "hiwave-app", "parity-capture", "rustkit-viewhost")],
        "packages": [pkg("rustkit-layout", tests=("flex_it",)),
                     pkg("rustkit-engine", deps=("rustkit-layout",), tests=("macos_live_click", "smoke_it")),
                     pkg("parity-capture", deps=("rustkit-engine",), kinds=("bin",)),
                     pkg("hiwave-app", deps=("rustkit-engine",), kinds=("bin",)),
                     pkg("rustkit-viewhost", tests=("macos_key_events",))]}


def plan(*files, metadata=None):
    return paths.plan(list(files), REPO, metadata=metadata)


ENGINE_AREA = ("crates/rustkit-layout/src/flex.rs", "crates/rustkit-css/src/values.rs", "crates/rustkit-html/src/tokenizer.rs",
               "crates/rustkit-dom/src/node.rs", "crates/rustkit-engine/src/lib.rs", "crates/rustkit-engine/src/restyle.rs",
               "crates/rustkit-engine/src/selector_match.rs", "crates/rustkit-cssparser/src/lib.rs")


class PathMap(unittest.TestCase):
    def test_the_map_loads_and_names_only_known_stages(self):
        paths.load()

    def test_docs_and_scripts_are_ci_only(self):
        for f in ("docs/GATES.md", "crates/rustkit-layout/README.md", "scripts/gate/gate.py", ".github/workflows/parity.yml",
                  "third_party/boa_engine/patches/arrow-this.md"):
            p = plan(f)
            self.assertEqual((p["stages"], p["smoke"], p["suites"]), (["ci"], [], []), f)

    def test_engine_layout_html_dom_css_restyle_and_selector_sources_reach_board_campaign_and_wpt(self):
        for f in ENGINE_AREA:
            p = plan(f)
            self.assertTrue({"board", "campaign", "wpt"} <= set(p["tip_gate"]), f)
            self.assertNotIn("(no rule", str(p["why"][f]), f)

    def test_the_generic_crate_rule_is_only_a_fallback(self):
        self.assertEqual(paths.stages_of("crates/rustkit-layout/src/flex.rs", paths.load())[1],
                         ["rendering: engine, layout, style, dom, html, text, paint"])
        self.assertEqual(set(plan("crates/rustkit-a11y/src/lib.rs")["stages"]), set(paths.ALL))

    def test_the_app_rule_is_stages_rw_full_paths_itself(self):
        m = paths.load()
        app = next(r for r in m["rule"] if r.get("match_from"))
        self.assertEqual(app["_prefixes"], stages.RW_FULL_PATHS)
        for f in stages.RW_FULL_PATHS:
            f = f + "x.rs" if f.endswith("/") else f
            self.assertIn("realwindow", plan(f)["smoke"], f)

    def test_a_trench_only_pr_runs_only_the_trench_crates_suite(self):
        self.assertEqual(plan("trench/z/PLAN-z.md")["stages"], ["ci"])
        self.assertEqual(plan("trench/latency/data/run.json")["stages"], ["ci"])
        p = plan("trench/devtools/tools/css_census/src/main.rs", "trench/z/PLAN-z.md")
        self.assertEqual((p["stages"], p["touched"], p["workspace"]), (["ci", "suites"], ["css-census"], False))

    def test_fixtures_are_not_ci_only(self):
        p = plan("fixtures/anim_gate/fade.html")
        self.assertIn("suites", p["smoke"])
        self.assertTrue({"board", "campaign", "wpt"} <= set(p["tip_gate"]))

    def test_manifests_lockfile_and_unmapped_paths_take_every_stage_and_the_whole_workspace(self):
        for f in ("Cargo.lock", "Cargo.toml", "crates/rustkit-http/Cargo.toml", "some/new/place.txt", "rust-toolchain.toml"):
            p = plan(f, metadata=META)
            self.assertEqual(set(p["stages"]) - {"ci"}, set(paths.ALL), f)
            self.assertTrue(p["workspace"], f)
            self.assertEqual({s["crate"] for s in p["suites"]}, {q["name"] for q in META["packages"]}, f)

    def test_0_tests_fails_only_a_crate_whose_own_files_the_diff_changes(self):
        import smoke
        meta = dict(META, workspace_members=META["workspace_members"] + ["hiwave-core 0.1"],
                    packages=META["packages"] + [pkg("hiwave-core")])
        lock = plan("Cargo.lock", metadata=meta)   # the whole workspace, hiwave-core included, edits no crate
        self.assertIn("hiwave-core", {s["crate"] for s in lock["suites"]})
        self.assertFalse(smoke.ran_nothing("hiwave-core", 0, lock))
        dep = plan("crates/rustkit-layout/src/flex.rs", metadata=META)   # a reverse dependency may run 0 too
        self.assertFalse(smoke.ran_nothing("hiwave-app", 0, dep))
        self.assertTrue(smoke.ran_nothing("rustkit-layout", 0, dep))
        own = plan("crates/hiwave-core/src/lib.rs", metadata=meta)
        self.assertEqual(own["edited"], ["hiwave-core"])
        self.assertTrue(smoke.ran_nothing("hiwave-core", 0, own))
        self.assertFalse(smoke.ran_nothing("hiwave-core", 3, own))
        boa = plan("third_party/boa_engine/src/builtins/promise/mod.rs")   # tested through its users
        self.assertTrue({"rustkit-js", "rustkit-bindings"} <= set(boa["edited"]))
        self.assertTrue(smoke.ran_nothing("rustkit-js", 0, boa))
        fx = plan("fixtures/anim_gate/fade.html")
        self.assertTrue({"rustkit-engine", "rustkit-layout"} <= set(fx["edited"]))
        self.assertTrue(smoke.ran_nothing("rustkit-engine", 0, fx))

    def test_a_change_to_a_crate_without_any_test_is_named_before_the_check_runs(self):
        import subprocess
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            r = Path(d)
            def put(name, text):
                (r / name).parent.mkdir(parents=True, exist_ok=True)
                (r / name).write_text(text)
            def commit():
                for c in (["add", "."], ["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "x"]):
                    subprocess.run(["git", "-C", d, *c], check=True)
                return subprocess.run(["git", "-C", d, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
            subprocess.run(["git", "init", "-q", d], check=True)
            for name, rs, toml in (("bare", "#[cfg(test)]\nfn latest() {}", ""), ("unit", "#[test]\nfn a() {}", ""), ("own", "", "[[test]]\nname = 'w'\nharness = false"),
                                   ("wait", "#[tokio::test(start_paused = true)]\nasync fn a() {}", ""), ("many", "proptest! {}", "")):
                put("crates/%s/Cargo.toml" % name, '[package]\nname = "the-%s"\n%s\n' % (name, toml))
                put("crates/%s/src/lib.rs" % name, rs)
            old = commit()
            files = ["crates/%s/src/lib.rs" % n for n in ("bare", "unit", "own", "wait", "many")] + ["Cargo.toml", "docs/a.md"]
            self.assertEqual(paths.testless(r, old, files), ["the-bare"])
            self.assertEqual(paths.testless(r, old, ["crates/bare/src/gone.rs"]), ["the-bare"])   # a file the change deletes
            self.assertEqual(paths.testless(r, old, ["crates/unit/src/lib.rs", "docs/a.md"]), [])
            put("crates/bare/tests/first.rs", "#[test]\nfn a() {}")
            new = commit()
            self.assertEqual(paths.testless(r, new, files), [])   # the change brings the first test
            self.assertEqual(paths.testless(r, old, files), ["the-bare"])   # the commit counts, not the checkout
            self.assertEqual(paths.testless(r, "0" * 40, files), [])   # a git that fails is no warning

    def test_a_file_moved_between_crates_runs_both_crates_suites(self):
        import subprocess
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            repo = Path(d).resolve()
            g = lambda *a: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *a], cwd=repo, check=True, capture_output=True, text=True).stdout.strip()
            g("init", "-q", "-b", "develop")
            for c in ("rustkit-dom", "rustkit-text"):
                (repo / "crates" / c / "src").mkdir(parents=True)
                (repo / "crates" / c / "Cargo.toml").write_text('[package]\nname = "%s"\n' % c)
                (repo / "crates" / c / "src/lib.rs").write_text("// %s\n" % c)
            (repo / "crates/rustkit-dom/src/moved.rs").write_text("".join("line %d\n" % i for i in range(30)))
            g("add", "crates")
            g("commit", "-q", "-m", "base")
            base = g("rev-parse", "HEAD")
            g("mv", "crates/rustkit-dom/src/moved.rs", "crates/rustkit-text/src/moved.rs")
            g("commit", "-q", "-m", "move")
            self.assertTrue(g("diff", "--name-status", "-M", base, "HEAD").startswith("R100"))
            files = paths.changed(repo, base, "HEAD")
            self.assertEqual(files, ["crates/rustkit-dom/src/moved.rs", "crates/rustkit-text/src/moved.rs"])
            names = ("rustkit-dom", "rustkit-text", "rustkit-other")
            meta = {"workspace_members": [n + " 0.1" for n in names],
                    "packages": [{"name": n, "id": n + " 0.1", "dependencies": [], "targets": [{"name": n, "kind": ["lib"]}]} for n in names]}
            self.assertEqual([s["crate"] for s in paths.plan(files, repo, metadata=meta)["suites"]], ["rustkit-dom", "rustkit-text"])

    def test_a_lock_or_a_crates_own_manifest_takes_only_the_crates_it_reaches(self):
        import subprocess
        import tempfile
        meta = {"workspace_members": [n + " 0.1" for n in ("sg-vm", "sg-engine", "rustkit-js", "rustkit-net")],
                "packages": [pkg("sg-vm"), pkg("sg-engine", deps=("sg-vm",)), pkg("rustkit-js"), pkg("rustkit-net")]}
        reg = 'source = "registry+https://github.com/rust-lang/crates.io-index"\n'

        def entry(name, version="0.1.0", deps=(), source=""):
            return '[[package]]\nname = "%s"\nversion = "%s"\n%sdependencies = [%s]\n\n' % (name, version, source, ", ".join('"%s"' % d for d in deps))

        def lock(vm=(), ryu="1.0.3", itoa=("1.0.0",), head="version = 4\n\n"):
            twice = len(itoa) > 1   # cargo then writes the version into every edge
            return head + entry("boa", deps=("ryu-js",)) + "".join(entry("itoa", v, source=reg) for v in itoa) \
                + entry("rustkit-js", deps=("boa",)) + entry("rustkit-net", deps=("itoa 1.0.0" if twice else "itoa",) + (("itoa 2.0.0",) if twice else ())) \
                + entry("ryu-js", ryu, source=reg) + entry("sg-engine", deps=("sg-vm",)) + entry("sg-vm", deps=vm)

        with tempfile.TemporaryDirectory() as d:
            repo = Path(d).resolve()
            g = lambda *a: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *a], cwd=repo, check=True, capture_output=True, text=True).stdout.strip()
            g("init", "-q", "-b", "develop")
            whole = {"sg-vm", "sg-engine", "rustkit-js", "rustkit-net"}
            manifest = lambda name, deps="": '[package]\nname = "%s"\n[dependencies]\n%s' % (name, deps)
            base = {"Cargo.lock": lock(), "Cargo.toml": "[workspace]\n", **{"crates/%s/Cargo.toml" % n: manifest(n) for n in whole}}
            sg = {"sg-vm", "sg-engine"}
            for what, files, want in (
                    ("an edge to a version already locked", {"Cargo.lock": lock(vm=("ryu-js",)), "crates/sg-vm/Cargo.toml": manifest("sg-vm", 'ryu-js = "1.0.3"\n')}, sg),
                    ("a crate's own manifest alone", {"crates/sg-engine/Cargo.toml": manifest("sg-engine", "a = '1'\n")}, {"sg-engine"}),
                    ("another version, used through a crate outside the workspace", {"Cargo.lock": lock(ryu="1.0.4")}, {"rustkit-js"}),
                    ("a second version: the longer edges are no change of their own", {"Cargo.lock": lock(itoa=("1.0.0", "2.0.0"))}, {"rustkit-net"}),
                    ("the lock's format", {"Cargo.lock": lock(head="version = 3\n\n")}, whole),
                    ("a format and an edge", {"Cargo.lock": lock(vm=("ryu-js",), head="version = 3\n\n")}, whole),
                    ("only the text", {"Cargo.lock": "# by hand\n" + lock()}, whole),
                    ("an edge to nothing", {"Cargo.lock": lock(vm=("gone",))}, whole),
                    ("no lock file at all", {"Cargo.lock": None}, whole),
                    ("not a lock file", {"Cargo.lock": "<<<<<<<"}, whole),
                    ("the workspace's own manifest too", {"Cargo.lock": lock(vm=("ryu-js",)), "Cargo.toml": "[workspace]\n[profile.dev]\n"}, whole),
                    ("a new manifest", {"crates/new/Cargo.toml": manifest("new")}, whole),
                    ("a manifest outside the workspace", {"third_party/boa/Cargo.toml": manifest("boa", "a = '1'\n")}, whole)):
                for name, text in {**base, "third_party/boa/Cargo.toml": manifest("boa")}.items():
                    (repo / name).parent.mkdir(parents=True, exist_ok=True)
                    (repo / name).write_text(text)
                g("add", "-A")
                g("commit", "-q", "--allow-empty", "-m", "base")
                old = g("rev-parse", "HEAD")
                for name, text in files.items():
                    (repo / name).parent.mkdir(parents=True, exist_ok=True)
                    (repo / name).write_text(text) if text is not None else (repo / name).unlink()
                g("add", "-A")
                g("commit", "-q", "-m", what)
                p = paths.plan(paths.changed(repo, old, "HEAD"), repo, metadata=meta, revs=paths.span(repo, old, "HEAD"))
                self.assertEqual({s["crate"] for s in p["suites"]}, want, what)
                self.assertEqual(p["workspace"], want == whole, what)
                self.assertEqual(set(p["stages"]) - {"ci"}, set(paths.ALL), what)   # the stages stay all of them
                (repo / "crates/new/Cargo.toml").unlink(missing_ok=True)

    def test_suites_run_the_touched_crate_and_its_workspace_reverse_dependencies(self):
        p = plan("crates/rustkit-layout/src/flex.rs", metadata=META)
        self.assertEqual([s["crate"] for s in p["suites"]], ["hiwave-app", "parity-capture", "rustkit-engine", "rustkit-layout"])

    def test_suites_take_no_test_name_filter_and_include_integration_tests(self):
        p = plan("crates/rustkit-engine/src/flex_gap.rs", metadata=META)
        eng = next(s for s in p["suites"] if s["crate"] == "rustkit-engine")
        self.assertEqual(eng["args"], "test -p rustkit-engine --features headless --lib --test smoke_it")
        self.assertEqual(eng["window_args"], "test -p rustkit-engine --features headless --test macos_live_click")
        app = next(s for s in p["suites"] if s["crate"] == "hiwave-app")
        self.assertEqual(app["args"], "test -p hiwave-app --features rustkit --bins")

    def test_the_js_engine_adds_test262_and_the_js_suites(self):
        self.assertEqual(plan("crates/rustkit-js/src/lib.rs")["tip_gate"], ["js_suites", "test262"])

    def test_the_vendored_js_engine_runs_its_users_suites(self):
        p = plan("third_party/boa_engine/src/builtins/promise/mod.rs")
        self.assertEqual(p["touched"], ["rustkit-bindings", "rustkit-js"])
        self.assertTrue({"test262", "js_suites", "board"} <= set(p["tip_gate"]))

    def test_http_adds_the_replay_pair(self):
        self.assertIn("rs_pair_replay", plan("crates/rustkit-http/src/client.rs")["tip_gate"])


class SmokeHelpers(unittest.TestCase):
    def setUp(self):
        import tempfile
        import smoke
        self.smoke = smoke
        self.tmp = Path(tempfile.mkdtemp(prefix="smoke_"))
        self.posts, self.windows = [], []
        self.real_post = smoke.post
        smoke.post = lambda sha, state, desc, enabled: self.posts.append((state, desc))

    def tearDown(self):
        import shutil
        self.smoke.post = self.real_post
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_a_timed_run_holds_the_window_only_while_its_pid_lives(self):
        import os
        share = self.tmp
        self.assertFalse(self.smoke.timed_holds(share))
        (share / "gate.busy").write_text("periodic-mm since 06:00 pid %d" % os.getpid())
        self.assertTrue(self.smoke.timed_holds(share))
        self.assertFalse(self.smoke.timed_holds(share, me=os.getpid()))
        (share / "gate.busy").write_text("periodic-mm since 06:00 pid 999999")
        self.assertFalse(self.smoke.timed_holds(share))

    def test_the_window_runs_startup_then_the_smoke_set(self):
        self.assertIn("h16_click_nav", self.smoke.rw_smoke_checks())
        self.assertEqual(self.smoke.STARTUP_CHECK, "a2_chrome_boots")

    def test_tests_run_counts_every_test_result_line(self):
        log = self.tmp / "t.log"
        log.write_text("test result: ok. 3 passed; 0 failed; 1 ignored\ntest result: FAILED. 2 passed; 1 failed;\n")
        self.assertEqual(self.smoke.tests_run(log), 6)
        log.write_text("test result: ok. 0 passed; 0 failed; 0 ignored\n")
        self.assertEqual(self.smoke.tests_run(log), 0)

    def test_the_smokes_own_shard_gets_the_local_share(self):
        names = ["m%d::t%d" % (i // 10, i) for i in range(100)]   # ten modules of ten
        parts = self.smoke.partition(names, 3, 0.2)
        self.assertEqual([len(p) for p in parts], [20, 40, 40])
        self.assertEqual(sorted(n for p in parts for n in p), sorted(names))

    def run_window_with(self, assertions, stop=None, app_log="", window_tests=()):
        import json
        a, out = self.window_args(checks=("a2_chrome_boots", "i0a_layout", "h3"))
        st = json.loads((out / "smoke.json").read_text())
        (out / "smoke.json").write_text(json.dumps({**st, "window_tests": list(window_tests)}))
        driver = Path(a.wt) / "tools/real_window/driver.py"
        driver.write_text("import json, sys\nout = sys.argv[sys.argv.index('--out') + 1]\nimport os\nos.makedirs(out)\n"
                          "json.dump(%r, open(os.path.join(out, 'result.json'), 'w'))\n"
                          "open(os.path.join(out, 'h3.app.log'), 'w').write(%r)\nprint(%r)\nsys.exit(1)\n" % (
                              {"tally": {}, "assertions": assertions}, app_log, "  STOP (HID safety): %s" % stop if stop else ""))
        (self.tmp / "t").mkdir(exist_ok=True)   # the build
        share, queue = self.tmp / "share", self.tmp / "q"
        share.mkdir()
        self.fake_machine(share, queue)
        return self.smoke.guarded(self.smoke.window, a)

    DIALOG = ["UserNotificationCenter", 8, 1, 1070, 260, 420, 430]

    def test_only_a_window_the_app_cannot_go_in_front_of_covers_the_test_area(self):
        c = self.smoke.covered
        self.assertEqual(c([["Terminal", 0, 1, 488, 46, 860, 1150], ["Dock", 20, 1, 0, 0, 2560, 1440], ["Window Server", 24, 1, 0, 0, 2560, 30],
                            ["Notification Center", -2147483601, 1, 700, 218, 360, 180], ["Problem Reporter", 3, 1, 2100, 60, 400, 300]]), "")
        self.assertEqual(c([["Terminal", 0, 1, 488, 46, 860, 1150], self.DIALOG]), "UserNotificationCenter")
        self.assertEqual(c([["UserNotificationCenter", 0, 1, 1070, 260, 420, 430]]), "UserNotificationCenter")

    def banner(self, w, h):
        """The window list of 2026-12-23 22:40, front to back: one banner at the top right of a display of w x h points."""
        return [["Window Server", 2147483630, 1, w - 24, 1, 28, 28], ["Window Server", 24, 1, 0, 0, w, 30], ["Notification Center", 23, 1, 0, 0, w, h],
                ["Dock", 20, 1, 0, 0, w, h], ["Google Chrome for Testing", 0, 1, 200, 80, 1280, 832], ["Terminal", 0, 1, 488, 46, 860, 1150],
                ["Notification Center", -2147483601, 1, 8, 218, 360, 180], ["Finder", -2147483603, 1, 0, 0, w, h],
                ["WindowManager", -2147483624, 1, 0, 0, w, h], ["Window Server", -2147483626, 1, 0, 0, w, h]]

    def test_a_banner_beside_the_test_area_does_not_cover_it(self):
        c, wide = self.smoke.covered, self.banner(2560, 1440)
        self.assertEqual(c(wide), "")
        self.assertEqual(c(self.banner(1512, 982)), "Notification Center")   # the column reaches the test area
        self.assertEqual(c([self.DIALOG] + wide), "UserNotificationCenter")
        self.assertEqual(c(wide[:3] + [self.DIALOG] + wide[3:]), "UserNotificationCenter")
        for owner in ("Problem Reporter", "UserNotificationCenter", "Some App"):   # as large as the display, but not a banner's window
            self.assertEqual(c([[owner, 23, 1, 0, 0, 2560, 1440]] + wide), owner)
        self.assertEqual(c([["Notification Center", 23, 1, 700, 200, 900, 600]] + wide), "Notification Center")   # not the display's size
        self.assertEqual(c([w for w in wide if w[0] not in self.smoke.NOT_IN_THE_WAY and w[0] != "Finder"]), "Notification Center")   # display unknown

    def test_hwdrive_does_not_stop_on_the_banners_window_either(self):
        swift = (REPO / "tools/real_window/hwdrive.swift").read_text()
        check = swift[swift.index("func ownerProblem("):]
        self.assertIn("guard layer < 20, alpha > 0,", check[:check.index("\n}\n")])   # the banner's window is on layer 23

    def requeued(self):
        q = self.tmp / "q"
        return [p.name for p in q.glob("*.cmd")] if q.exists() else []

    def test_a_dialog_over_the_test_area_sends_the_window_phase_to_the_back_with_its_build(self):
        self.smoke.COVER_WAIT_S, was = 0, self.smoke.COVER_WAIT_S
        self.addCleanup(setattr, self.smoke, "COVER_WAIT_S", was)
        self.windows = [self.DIALOG]
        a, out = self.window_args()
        build = self.tmp / "build"
        build.mkdir()
        a.remove_after = [str(build)]
        (self.tmp / "share").mkdir()
        self.fake_machine(self.tmp / "share", self.tmp / "q")
        self.assertEqual(self.smoke.guarded(self.smoke.window, a), 0)
        self.assertEqual(self.posts[-1][0], "pending")
        self.assertIn("a window of UserNotificationCenter covers the test area", self.posts[-1][1])
        self.assertEqual(self.requeued(), ["out-w2.cmd"])
        self.assertIn("--remove-after %s" % build, (self.tmp / "q/out-w2.cmd").read_text())
        self.assertTrue(build.exists())
        self.assertFalse((self.tmp / "rw.lock").exists())

    def dialog_job(self, looks):
        """The window phase with a dialog on screen at the looks numbered in `looks`; -> (rc, what it asked, in order)"""
        import sys
        self.smoke.COVER_WAIT_S, was = 0, self.smoke.COVER_WAIT_S
        self.addCleanup(setattr, self.smoke, "COVER_WAIT_S", was)
        a, _ = self.window_args()
        (self.tmp / "share").mkdir()
        self.windows = []
        self.fake_machine(self.tmp / "share", self.tmp / "q")
        asked = []

        def screen():
            asked.append("screen")
            return [self.DIALOG] if asked.count("screen") in looks else []
        self.smoke.screen_windows = screen   # fake_machine puts the real one back
        sys.modules["runner"].hid_idle_s = lambda: asked.append("idle") or 999
        return self.smoke.guarded(self.smoke.window, a), asked

    def last_try(self, seen):
        """Every try is used up; in one of them a window test failed under the dialog, or (seen=False) nothing was seen."""
        import json
        real = self.window_args

        def window_args():
            a, out = real()
            (out / "smoke.json").write_text(json.dumps({**json.loads((out / "smoke.json").read_text()), "covered": self.smoke.COVER_TRIES, "seen": seen}))
            return a, out
        self.window_args = window_args
        self.assertEqual(self.dialog_job({1, 2})[0], 3)
        self.assertEqual((self.posts[-1][0], self.requeued()), ("failure", []))
        return self.posts[-1][1]

    def test_the_last_try_says_that_no_check_failed(self):
        self.assertTrue(self.last_try(False).startswith("held, no check failed: "), self.posts[-1])

    def test_the_last_try_does_not_say_it_when_a_failure_was_seen_under_the_dialog(self):
        self.assertTrue(self.last_try(True).startswith("held: "), self.posts[-1])

    def test_the_screen_is_looked_at_before_the_wait_for_an_idle_machine(self):
        self.assertEqual(self.dialog_job({1, 2}), (0, ["screen"]))
        self.assertEqual(self.requeued(), ["out-w2.cmd"])

    def test_a_dialog_that_comes_up_during_the_wait_is_seen_too(self):
        rc, asked = self.dialog_job({2, 3})
        self.assertEqual((rc, asked[0], asked[-1], asked.count("screen")), (0, "screen", "screen", 2))
        self.assertIn("idle", asked)
        self.assertEqual(self.requeued(), ["out-w2.cmd"])

    def test_a_dialog_that_comes_up_during_the_run_is_not_the_prs_failure_either(self):
        ok = {"check": "a2_chrome_boots", "name": "boots", "status": "PASS"}
        stop = '{"error": "another process\'s window is over the point", "owner_name": "UserNotificationCenter"}'
        self.assertEqual(self.run_window_with([ok], stop=stop), 0)
        self.assertEqual((self.posts[-1][0], self.requeued()), ("pending", ["out-w2.cmd"]))

    def stopped(self, wait_for):
        """The window phase, stopped by SIGTERM's SystemExit at a moment `wait_for` or the run picks"""
        import os
        a, out = self.window_args()
        q = self.tmp / "q"
        q.mkdir(exist_ok=True)
        (self.tmp / "share").mkdir(exist_ok=True)
        self.fake_machine(self.tmp / "share", q)
        real, self.smoke.wait_for = self.smoke.wait_for, wait_for
        self.addCleanup(setattr, self.smoke, "wait_for", real)
        (q / "out-w.cmd").write_text("this job")
        os.utime(q / "out-w.cmd", (1000, 1000))
        build = self.tmp / "build"
        build.mkdir(exist_ok=True)
        a.remove_after, self.last_args = [str(build)], a
        return self.smoke.guarded(self.smoke.window, a), out, build

    def test_a_stop_while_the_window_phase_only_waits_queues_it_again_in_its_place(self):
        import json
        def wait_for(cond, what, until, every=30):
            raise SystemExit("SIGTERM")
        rc, out, build = self.stopped(wait_for)
        self.assertEqual((rc, sorted(self.requeued())), (0, ["out-w.cmd", "out-w2.cmd"]))
        self.assertEqual((self.tmp / "q/out-w2.cmd").stat().st_mtime, 1000)
        self.assertEqual([s for s, _ in self.posts], ["pending"])
        self.assertIn("stopped while it waited", self.posts[0][1])
        self.assertTrue(build.exists())
        self.assertFalse((self.tmp / "rw.lock").exists())
        self.assertEqual(json.loads((out / "smoke.json").read_text())["stopped"], 1)
        (out / "smoke.json").write_text(json.dumps({**json.loads((out / "smoke.json").read_text()), "covered": 1}))   # a dialog after it, then a second stop
        (self.tmp / "q/out-w2.cmd").rename(self.tmp / "q/out-w3.cmd")
        self.assertEqual(self.smoke.guarded(self.smoke.window, self.last_args), 0)
        self.assertEqual(sorted(self.requeued()), ["out-w.cmd", "out-w3.cmd", "out-w4.cmd"])
        self.assertEqual((self.tmp / "q/out-w4.cmd").stat().st_mtime, 1000)

    def test_a_stop_right_after_the_lock_is_taken_leaves_no_lock(self):
        lock, real = self.tmp / "rw.lock", self.smoke.timed_holds
        for error, rc in ((SystemExit("SIGTERM"), 0), (OSError("a bad marker"), 2)):
            def timed_holds(*a, **k):
                if lock.exists():
                    self.seen = True
                    raise error
                return False
            self.seen, self.smoke.timed_holds = False, timed_holds
            self.addCleanup(setattr, self.smoke, "timed_holds", real)
            __import__("shutil").rmtree(self.tmp / "out", ignore_errors=True)
            __import__("shutil").rmtree(self.tmp / "wt", ignore_errors=True)
            got, _, build = self.stopped(lambda *a, **k: None)
            self.assertEqual((self.seen, got, lock.exists()), (True, rc, False))
            self.assertEqual((self.posts[-1][0], build.exists()), ("failure", False) if rc else ("pending", True))
        self.assertEqual(sorted(self.requeued()), ["out-w.cmd", "out-w2.cmd"])

    def test_a_stop_after_the_checks_began_is_a_failure_as_before(self):
        real, self.smoke.run_window = self.smoke.run_window, lambda *a: (_ for _ in ()).throw(SystemExit("SIGTERM"))
        self.addCleanup(setattr, self.smoke, "run_window", real)
        rc, out, build = self.stopped(lambda *a, **k: None)
        self.assertEqual((rc, self.posts[-1][0], self.requeued()), (2, "failure", ["out-w.cmd"]))
        self.assertFalse(build.exists())
        self.assertFalse((self.tmp / "rw.lock").exists())

    def test_a_panic_before_that_dialog_is_a_failure_not_a_wait(self):
        ok = {"check": "a2_chrome_boots", "name": "boots", "status": "PASS"}
        got = self.run_window_with([ok], stop="another process's window is over the point", app_log="thread 'main' panicked at src/main.rs:1:1")
        self.assertEqual((got, self.posts[-1][0], self.requeued()), (1, "failure", []))
        self.assertIn("app panicked", self.posts[-1][1])

    @unittest.skipUnless(sys.platform == "darwin", "the serial runner's machine is a Mac")
    def test_a_requeued_window_job_is_run_by_the_serial_runner(self):
        """Under its old name the new job file was moved to done/ with the old one, and the status said "waiting" for good."""
        import os
        import signal
        import subprocess
        import time
        q = self.tmp / "state/queue"
        (q / "done").mkdir(parents=True)
        gate = Path(self.smoke.__file__).parent
        py = ("import sys; sys.path.insert(0, %r)\nfrom pathlib import Path\nfrom types import SimpleNamespace as N\nimport smoke\n"
              "smoke.queue_window(N(pr=1, wt=%r, post=False, remove_after=[]), Path(%r), 1)\n" % (str(gate), str(self.tmp), str(self.tmp / "smoke1-aaaaaaaa")))
        (self.tmp / "again.py").write_text(py)
        (q / "smoke1-aaaaaaaa-w.cmd").write_text("%s %s\n" % (sys.executable, self.tmp / "again.py"))
        env = {k: v for k, v in os.environ.items() if not k.startswith("GATE_")}
        env.update(HOME=str(self.tmp), GATE_STATE_DIR=str(self.tmp / "state"), GATE_LEGACY_QUEUE_LINK="", GATE_BUSY_DIR=str(self.tmp / "share"))
        p = subprocess.Popen(["bash", str(gate / "aftermath_runner.sh")], env=env, cwd=str(self.tmp), stdin=subprocess.DEVNULL,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            end, second = time.time() + 40, q / "done/smoke1-aaaaaaaa-w2.cmd"
            while time.time() < end and not second.exists():
                time.sleep(0.2)
            self.assertTrue(second.exists(), (q / "runner.log").read_text())
            self.assertIn("EXIT", (q / "done/smoke1-aaaaaaaa-w2.log").read_text())   # it ran (and stopped: it has no smoke.json)
        finally:
            p.send_signal(signal.SIGTERM)
            p.wait(20)

    def test_a_window_check_the_pr_itself_takes_away_fails_unless_its_list_says_so(self):
        import subprocess
        wt = self.tmp / "repo"
        g = lambda *a: subprocess.run(["git", "-c", "user.email=t@example.invalid", "-c", "user.name=t", "-C", str(wt), *a], check=True,
                                      capture_output=True, text=True).stdout.strip()
        for d in ("tools/real_window", "scripts/gate"):
            (wt / d).mkdir(parents=True)
        g("init", "-q")
        def commit(driver, smoke_list):
            (wt / "tools/real_window/driver.py").write_text(driver)
            (wt / "scripts/gate/rw_smoke.txt").write_text(smoke_list)
            g("add", "tools", "scripts")
            g("commit", "-q", "-m", "x")
            return g("rev-parse", "HEAD")
        base = commit('CHECKS = ["h2", "h3"]', "h2  a\nh3  b\n")
        commit('CHECKS = ["h2"]', "h2  a\nh3  b\n")
        self.assertEqual(self.smoke.dropped_checks(wt, base, ["h3", "newer"]), ["h3"])
        commit('CHECKS = ["h2"]', "h2  a\n")   # it retires the check openly
        self.assertEqual(self.smoke.dropped_checks(wt, base, ["h3", "newer"]), [])

    def test_a_failed_check_before_that_dialog_is_still_a_failure(self):
        bad = {"check": "h3", "name": "a click lands", "status": "FAIL"}
        self.assertEqual(self.run_window_with([bad], stop="another process's window is over the point"), 1)
        self.assertEqual(self.requeued(), [])

    def test_a_check_the_prs_older_driver_does_not_have_is_left_out_and_named(self):
        import json
        a, out = self.window_args(checks=("a2_chrome_boots", "w1_post_new_tab"))
        (Path(a.wt) / "tools/real_window/driver.py").write_text(
            "import json, os, sys\nCHECKS = [\"a2_chrome_boots\"]\ngot = sys.argv[sys.argv.index('--checks') + 1].split(',')\n"
            "if set(got) - set(CHECKS):\n    print('unknown checks'); sys.exit(2)\nout = sys.argv[sys.argv.index('--out') + 1]\nos.makedirs(out)\n"
            "json.dump({'tally': {'PASS': 1}, 'assertions': [{'check': c, 'status': 'PASS'} for c in got]}, open(out + '/result.json', 'w'))\n")
        (self.tmp / "share").mkdir()
        self.fake_machine(self.tmp / "share", self.tmp / "q")
        self.assertEqual(self.smoke.guarded(self.smoke.window, a), 0)
        self.assertEqual(self.posts[-1][0], "success")
        self.assertIn("not in this PR's driver: w1_post_new_tab", self.posts[-1][1])

    def test_failures_before_a_hid_stop_are_a_result_not_an_interruption(self):
        boots = {"check": "a2_chrome_boots", "name": "the app fetched the page it was restored on", "status": "FAIL"}
        self.assertEqual(self.run_window_with([boots], stop="pid 7 is not frontmost (frontmost 683)"), 1)
        self.assertIn("real window FAIL a2_chrome_boots; then stopped: pid 7 is not frontmost", self.posts[-1][1])

    def test_a_panic_before_a_hid_stop_is_a_failure(self):
        ok = {"check": "a2_chrome_boots", "name": "boots", "status": "PASS"}
        got = self.run_window_with([ok], stop="pid 7 is not frontmost", app_log="thread 'main' panicked at src/main.rs:1:1")
        self.assertEqual(got, 1)
        self.assertIn("app panicked: h3.app.log; then stopped", self.posts[-1][1])

    def test_a_window_test_that_skips_itself_where_there_is_a_display_is_red(self):
        real = self.smoke.run
        def fake(cmd, log, *a, **k):
            if cmd[0] != "cargo":
                return real(cmd, log, *a, **k)
            Path(log).write_text("     Running tests/macos_w.rs (x/macos_w-1)\nskipped: no display in this session\n")
            return 0, 1.0
        self.smoke.run = fake
        self.addCleanup(setattr, self.smoke, "run", real)
        ok = {"check": "a2_chrome_boots", "name": "boots", "status": "PASS"}
        self.assertEqual(self.run_window_with([ok], window_tests=["test -p x --test macos_w"]), 1)
        self.assertIn("macos_w skipped itself (skipped: no display in this session)", self.posts[-1][1])

    WINDOW = "test -p x --features f --test macos_a --test macos_b"

    def waiting_check(self, tests=(WINDOW,), builds=("macos_a", "macos_b"), prints=""):
        """A check whose window phase waits, its build in <tmp>/t, and a cargo that names the binaries in there: (args of trim, out)."""
        import argparse
        import json
        import os
        a, out = self.window_args(checks=("a2_chrome_boots",))
        wt, target, bin_ = Path(a.wt), self.tmp / "t", self.tmp / "bin"
        pkg = wt / "crates/x"
        for d in (target / "debug/deps", pkg, bin_, out / "bins"):
            d.mkdir(parents=True, exist_ok=True)
        lines = [{"reason": "compiler-artifact", "target": {"name": "x", "kind": ["lib"]}, "executable": None, "profile": {"test": False}, "manifest_path": str(pkg / "Cargo.toml")}]
        for n in builds:
            exe = target / "debug/deps" / (n + "-0123")
            exe.write_text("#!/bin/bash\necho \"%s in $PWD of $CARGO_PKG_NAME\"\n%s\n" % (n, prints))
            exe.chmod(0o755)
            lines.append({**lines[0], "target": {"name": n, "kind": ["test"]}, "executable": str(exe), "profile": {"test": True}})
        (self.tmp / "said").write_text("\n".join(map(json.dumps, lines)))
        (bin_ / "cargo").write_text("#!/bin/bash\necho \"$*\" >> %s\ncat %s\n" % (self.tmp / "cargo.log", self.tmp / "said"))
        (out / "bins/hiwave-th").write_text("app")
        for f in (bin_ / "cargo", out / "bins/hiwave-th"):
            f.chmod(0o755)
        p = unittest.mock.patch.dict(os.environ, {"PATH": "%s:%s" % (bin_, os.environ["PATH"])})
        p.start()
        self.addCleanup(p.stop)
        st = json.loads((out / "smoke.json").read_text())
        (out / "smoke.json").write_text(json.dumps({**st, "window_tests": list(tests), "lane_s": 5}))
        import cleanup
        self.users = []   # who uses the build
        p = unittest.mock.patch.object(cleanup, "in_use", lambda t: self.users[0] if self.users else None)
        p.start()
        self.addCleanup(p.stop)
        os.environ["GATE_QUEUE_DIR"] = str(self.tmp / "q")
        self.addCleanup(os.environ.pop, "GATE_QUEUE_DIR", None)
        (self.tmp / "q").mkdir(exist_ok=True)
        (self.tmp / "q/out-w.cmd").write_text("cd x && python %s window --out %s\n" % (self.smoke.__file__, out))
        return argparse.Namespace(cmd="trim", out=str(out), wt=str(wt), remove_after=[str(target)], target=None), out

    def window_after_trim(self, a):
        import argparse
        (self.tmp / "share").mkdir()
        self.fake_machine(self.tmp / "share", self.tmp / "q")
        (Path(a.wt) / "tools/real_window/driver.py").write_text(
            "import json, os, sys\nout = sys.argv[sys.argv.index('--out') + 1]\nos.makedirs(out)\n"
            "json.dump({'tally': {}, 'assertions': [{'check': 'a2_chrome_boots', 'name': 'boots', 'status': 'PASS'}]}, open(out + '/result.json', 'w'))\n")
        return self.smoke.guarded(self.smoke.window, argparse.Namespace(cmd="window", out=a.out, wt=a.wt, post=False))

    def test_the_window_phase_runs_its_tests_without_the_build(self):
        a, out = self.waiting_check()
        self.assertEqual(self.smoke.trim_waiting(a), 0)
        self.assertFalse((self.tmp / "t").exists())
        self.assertEqual(sorted(p.name for p in (out / "bins").iterdir()), ["hiwave-th", "macos_a-0123", "macos_b-0123", "window-tests-0.sh"])
        self.assertEqual(self.window_after_trim(a), 0, self.posts)
        log = (out / "logs/window-test-0.log").read_text()
        pkg = (Path(a.wt) / "crates/x").resolve()
        for n in ("macos_a", "macos_b"):
            self.assertRegex(log, r"(?m)^     Running tests/%s\.rs \(.*/bins/%s-0123\)\n%s in .*%s of x$" % (n, n, n, "/".join(pkg.parts[-3:])))
        self.assertEqual(self.smoke.tests_run(out / "logs/window-test-0.log"), 2)
        self.assertEqual(len((self.tmp / "cargo.log").read_text().splitlines()), 1)   # the window phase never called it
        self.assertEqual(self.smoke.trim_waiting(a), 1)   # once is enough

    def test_a_window_test_that_fails_skips_itself_or_is_gone_is_red_without_the_build_too(self):
        for prints, lose, said in (("exit 3", None, "error: test failed, to rerun pass `-p x --test macos_a`"), ("echo skipped: no display", None, "skipped: no display"),
                                   ("", "macos_b-0123", "macos_b is gone, not run")):
            with self.subTest(said):
                self.doCleanups()
                self.setUp()
                a, out = self.waiting_check(prints=prints)
                self.assertEqual(self.smoke.trim_waiting(a), 0)
                if lose:
                    (out / "bins" / lose).unlink()
                self.assertEqual(self.window_after_trim(a), 1)
                self.assertEqual(self.posts[-1][0], "failure")
                self.assertIn("macos_a", self.posts[-1][1])
                self.assertIn(said, (out / "logs/window-test-0.log").read_text())

    def test_a_build_stays_when_a_binary_is_missing_or_it_is_not_this_jobs_own(self):
        a, _ = self.waiting_check(builds=("macos_a",))
        self.assertEqual(self.smoke.trim_waiting(a), 1)
        self.assertTrue((self.tmp / "t/debug").exists())
        self.doCleanups()
        self.setUp()
        a, _ = self.waiting_check()
        a.remove_after = ["/somewhere/else"]
        self.assertEqual(self.smoke.trim_waiting(a), 1)
        self.assertTrue((self.tmp / "t/debug").exists())

    def test_a_window_phase_that_waits_already_keeps_its_build(self):
        a, out = self.waiting_check()
        self.users = ["process 7"]
        build = self.tmp / "t/debug"

        def cover(until):   # it has read smoke.json, then waits under a dialog; meanwhile somebody trims its check
            self.assertEqual(self.smoke.trim_waiting(a), 1)
            raise self.smoke.Covered("a window of X covers the test area")
        with unittest.mock.patch.object(self.smoke, "clear_test_area", cover):
            self.assertEqual(self.window_after_trim(a), 0)
        self.assertEqual(self.posts[-1][0], "pending")
        self.assertTrue(build.exists())
        self.users = []   # it gave up; now the build can go, and the next try finds what it needs
        self.assertEqual(self.smoke.trim_waiting(a), 0)
        self.assertFalse(build.exists())
        (self.tmp / "share").rename(self.tmp / "share-1")
        self.assertEqual(self.window_after_trim(a), 0, self.posts)
        self.assertEqual(self.posts[-1][0], "success")

    def test_a_check_whose_tool_copy_is_older_or_that_does_not_wait_is_not_trimmed(self):
        a, _ = self.waiting_check()
        cmd = self.tmp / "q/out-w.cmd"
        (self.tmp / "old").mkdir()
        (self.tmp / "old/smoke.py").write_text("# cargo test\n")
        good = cmd.read_text()
        cmd.write_text("cd x && python %s window --out o\n" % (self.tmp / "old/smoke.py"))
        self.assertEqual(self.smoke.trim_waiting(a), 1)
        cmd.unlink()
        self.assertEqual(self.smoke.trim_waiting(a), 1)
        self.assertTrue((self.tmp / "t/debug").exists())
        (self.tmp / "q/out-w2.cmd.held").write_text(good)   # set aside while it is trimmed
        self.assertEqual(self.smoke.trim_waiting(a), 0)

    def test_what_a_stopped_run_left_of_a_build_is_no_failure(self):
        a, _ = self.waiting_check()
        (self.tmp / "t.gone").mkdir()
        (self.tmp / "t.gone/x").write_text("")
        self.assertEqual(self.smoke.trim_waiting(a), 0)
        self.assertFalse((self.tmp / "t").exists() or (self.tmp / "t.gone").exists())
        with unittest.mock.patch.object(Path, "rename", side_effect=OSError("busy")):
            (self.tmp / "t").mkdir()
            self.smoke.drop_build(self.tmp / "t")   # said, not raised: the lane part is green

    def test_a_check_with_no_window_tests_needs_only_the_app(self):
        a, out = self.waiting_check(tests=())
        self.assertEqual(self.smoke.trim_waiting(a), 0)
        self.assertFalse((self.tmp / "t").exists() or (self.tmp / "cargo.log").exists())
        self.assertTrue((out / "bins/hiwave-th").exists())

    def test_a_build_that_is_gone_is_a_red_and_not_built_again(self):
        import shutil
        a, _ = self.waiting_check()
        shutil.rmtree(self.tmp / "t")
        self.assertEqual(self.window_after_trim(a), 1)
        self.assertIn("window tests not run, their build is gone: macos_a", self.posts[-1][1])
        self.assertFalse((self.tmp / "cargo.log").exists())

    def test_failed_window_tests_are_not_lost_to_a_hid_stop(self):
        ok = {"check": "a2_chrome_boots", "name": "boots", "status": "PASS"}
        real = self.smoke.run
        def fake(cmd, log, *a, **k):
            if cmd[0] != "cargo":
                return real(cmd, log, *a, **k)
            Path(log).write_text("test result: FAILED. 0 passed; 1 failed;\n")
            return 101, 1.0
        self.smoke.run = fake
        self.addCleanup(setattr, self.smoke, "run", real)
        self.assertEqual(self.run_window_with([ok], stop="someone is using this Mac", window_tests=["test -p x --test w"]), 1)
        self.assertIn("window tests w; then stopped", self.posts[-1][1])

    def test_a_hid_stop_with_no_failure_says_why_it_stopped(self):
        late = {"check": "i0a_layout", "name": "laid out within 200 ms", "status": "FAIL", "kind": "timing"}
        ok = {"check": "a2_chrome_boots", "name": "boots", "status": "PASS"}
        self.assertEqual(self.run_window_with([ok, late], stop="someone is using this Mac (HID idle 1.0 s)"), 3)
        self.assertIn("no check failed: real window stopped: someone is using this Mac", self.posts[-1][1])

    def test_a_timing_threshold_fail_is_report_only_in_the_smoke(self):
        ok = lambda c: {"check": c, "name": "%s works" % c, "status": "PASS"}
        done = {"check": "i0a_layout", "name": "resize: the page is laid out at the new size", "status": "PASS"}
        late = {"check": "i0a_layout", "name": "resize: the page is laid out at the new size within 200 ms",
                "status": "FAIL", "detail": "727 ms after the request", "kind": "timing"}
        self.assertEqual(self.run_window_with([ok("a2_chrome_boots"), done, late, ok("h3")]), 0)
        self.assertEqual(self.posts[-1][0], "success")
        self.assertIn("timing report-only: i0a_layout", self.posts[-1][1])

    def test_a_window_thread_hold_is_report_only_in_the_smoke(self):
        hold = {"check": "i0a_layout", "name": "the load and six layouts: the window thread was never held 200 ms or more",
                "status": "FAIL", "detail": "holds (ms): [480]", "kind": "timing"}
        ok = lambda c: {"check": c, "name": "%s works" % c, "status": "PASS"}
        self.assertEqual(self.run_window_with([ok("a2_chrome_boots"), hold, ok("h3")]), 0)
        self.assertIn("timing report-only: i0a_layout", self.posts[-1][1])

    def test_a_window_thread_hang_fails_the_smoke(self):
        ok = lambda c: {"check": c, "name": "%s works" % c, "status": "PASS"}
        hang = {"check": "i0a_layout", "name": "the load and six layouts: the window thread never hung (held 2000 ms or more, or still held)",
                "status": "FAIL", "detail": "holds (ms): [2400]", "kind": None}
        hold = dict(hang, name="the load and six layouts: the window thread was never held 200 ms or more", kind="timing")
        self.assertEqual(self.run_window_with([ok("a2_chrome_boots"), hang, hold, ok("h3")]), 1)
        self.assertIn("real window FAIL i0a_layout", self.posts[-1][1])

    def test_a_non_timing_smoke_fail_still_fails_beside_a_timing_one(self):
        late = {"check": "i0a_layout", "name": "resize: a resize is answered within 200 ms", "status": "FAIL", "kind": "timing"}
        hover = {"check": "h3", "name": "hover restyles the link", "status": "FAIL"}
        self.assertEqual(self.run_window_with([{"check": "a2_chrome_boots", "name": "boots", "status": "PASS"}, late, hover]), 1)
        self.assertEqual(self.posts[-1][0], "failure")
        self.assertIn("real window FAIL h3", self.posts[-1][1])

    def test_an_action_that_never_happened_fails_even_with_ms_in_its_name(self):
        for never in ({"check": "i0a_close", "name": "closing the tab (Cmd+W) is answered", "status": "FAIL",
                       "detail": "no log line in 3 s"},
                      {"check": "i0a_layout", "name": "resize: a resize is answered within 200 ms", "status": "FAIL",
                       "detail": "ack none in 2 s"}):   # an older driver's combined row: no kind, so it gates
            self.posts.clear()
            got = self.run_window_with([{"check": "a2_chrome_boots", "name": "boots", "status": "PASS"}, never])
            self.assertEqual((got, self.posts[-1][0]), (1, "failure"), never)
            self.assertNotIn("report-only", self.posts[-1][1])
            import shutil
            shutil.rmtree(self.tmp / "out")
            shutil.rmtree(self.tmp / "wt")
            shutil.rmtree(self.tmp / "share")

    def test_a_shard_that_ran_the_wrong_count_fails(self):
        import argparse
        out, q = self.tmp / "out", self.tmp / "q"
        (out / "logs").mkdir(parents=True)
        (q / "lanes").mkdir(parents=True)
        (q / "done").mkdir()
        import os
        os.environ["GATE_QUEUE_DIR"] = str(q)
        self.addCleanup(lambda: os.environ.pop("GATE_QUEUE_DIR", None))
        names = ["m::a", "m::b", "m::c"]
        (out / "x-s0.sh").write_text("#!/bin/bash\necho 'test result: ok. 2 passed; 0 failed; 0 ignored'\n")
        h = {"crate": "c", "bad": [], "jobs": [("x-s0", names)], "others": [], "pkg_dir": self.tmp, "queued_at": 0}
        n, bad = self.smoke.finish_sharded(h, self.tmp, out, dict(os.environ), self.smoke.time.time())
        self.assertEqual(n, 2)
        self.assertEqual(bad, ["x-s0 ran 2 of 3 tests"])

    def test_no_lane_shard_is_ever_empty(self):
        names = ["big::%d" % i for i in range(30)] + ["small::a"]   # two module groups, three shards
        parts = self.smoke.partition(names, 3, 0.5)
        self.assertTrue(all(parts[1:]), parts)
        self.assertEqual(sorted(n for p in parts for n in p), sorted(names))

    def test_shards_split_by_module_cover_every_test_once(self):
        names = ["a::x", "a::y", "a::z", "b::x", "b::y", "c::x", "console", "d::console"]
        parts = self.smoke.partition(names, 3, 1 / 3)
        self.assertEqual(sorted(n for p in parts for n in p), sorted(names))   # every test exactly once
        self.assertEqual(sorted(len(p) for p in parts), [2, 3, 3])
        self.assertIn(["a::x", "a::y", "a::z"], parts)   # a module stays together

    def test_shard_scripts_carry_the_cargo_config_env(self):
        self.assertIn("export RUST_MIN_STACK=8388608", self.smoke.cargo_env(REPO))

    def test_a_harnessless_target_counts_as_one_test(self):
        log = self.tmp / "w.log"
        log.write_text("     Running tests/macos_a.rs (x)\n     Running tests/b.rs (y)\ntest result: ok. 2 passed; 0 failed; 0 ignored\n")
        self.assertEqual(self.smoke.tests_run(log), 3)

    def test_a_command_past_its_limit_is_a_deadline(self):
        real = self.smoke.wallclock
        self.smoke.wallclock = lambda t, argv: argv
        try:
            with self.assertRaises(self.smoke.Deadline):
                self.smoke.run(["sleep", "30"], self.tmp / "s.log", self.tmp, {}, 1)
        finally:
            self.smoke.wallclock = real

    def test_any_exception_posts_failure_never_leaves_pending(self):
        import argparse
        a = argparse.Namespace(cmd="lane", post=False)

        def boom(a):
            a.posted_sha = "abc"
            raise RuntimeError("cargo metadata rc 101")
        self.assertEqual(self.smoke.guarded(boom, a), 2)
        self.assertEqual(self.posts[-1][0], "failure")

    def window_args(self, checks=("a2_chrome_boots",)):
        import argparse
        import json
        out, wt = self.tmp / "out", self.tmp / "wt"
        (out / "logs").mkdir(parents=True)
        (wt / "tools/real_window").mkdir(parents=True)
        (wt / "tools/real_window/driver.py").write_text("import sys\n")   # writes no result.json
        (out / "smoke.json").write_text(json.dumps({"pr": 1, "sha": "abc", "run_id": "r1", "start": 0, "window": list(checks),
                                                    "target": str(self.tmp / "t"), "plan": {"tip_gate": []}}))
        return argparse.Namespace(cmd="window", out=str(out), wt=str(wt), post=False), out

    def fake_machine(self, share, queue):
        import os
        import sys
        import types
        lock = self.tmp / "rw.lock"
        store = types.SimpleNamespace(lock=lock, load_max=99, hwdrive_pre=self.tmp / "pre")
        (self.tmp / "pre").write_text('#!/bin/sh\necho \'{"display_asleep": false, "screen_locked": false}\'\n')
        os.chmod(self.tmp / "pre", 0o755)
        sys.modules["store"] = types.SimpleNamespace(Store=lambda: store)
        sys.modules["runner"] = types.SimpleNamespace(hid_idle_s=lambda: 999, load1=lambda: 0.0)
        real = self.smoke.screen_windows
        self.smoke.screen_windows = lambda: self.windows
        self.addCleanup(setattr, self.smoke, "screen_windows", real)
        queue.mkdir(exist_ok=True)
        os.environ.update(GATE_BUSY_DIR=str(share), GATE_QUEUE_DIR=str(queue))
        self.addCleanup(lambda: [sys.modules.pop(m, None) for m in ("store", "runner")])
        self.addCleanup(lambda: [os.environ.pop(k, None) for k in ("GATE_BUSY_DIR", "GATE_QUEUE_DIR")])

    def test_an_older_result_json_is_not_judged_as_this_runs(self):
        import json
        a, out = self.window_args()
        old = out / "rw-r1"
        old.mkdir()
        (old / "result.json").write_text(json.dumps({"tally": {"PASS": 1}, "assertions": [{"check": "a2_chrome_boots", "status": "PASS"}]}))
        share, queue = self.tmp / "share", self.tmp / "q"
        share.mkdir()
        self.fake_machine(share, queue)
        self.assertEqual(self.smoke.guarded(self.smoke.window, a), 1)
        self.assertEqual(self.posts[-1][0], "failure")
        self.assertIn("no result.json", self.posts[-1][1])
        self.assertEqual(sorted(p.name for p in share.iterdir()), [])   # gate.busy / gate.handed released

    def test_the_window_runs_beside_lane_jobs_and_puts_up_no_marker(self):
        import json
        import os
        a, out = self.window_args(checks=("a2_chrome_boots",))
        share, queue = self.tmp / "share", self.tmp / "q"
        share.mkdir()
        (queue / "lanes/running").mkdir(parents=True)
        (queue / "lanes/running/crate-suite.pid").write_text("1 %d" % os.getpid())   # a live lane job
        rows = {"tally": {}, "assertions": [{"check": "a2_chrome_boots", "name": "boots", "status": "PASS"}]}
        (Path(a.wt) / "tools/real_window/driver.py").write_text(
            "import json, os, sys\nout = sys.argv[sys.argv.index('--out') + 1]\nos.makedirs(out)\n"
            "json.dump(%r, open(os.path.join(out, 'result.json'), 'w'))\n"
            "open(%r, 'w').write(json.dumps(sorted(os.listdir(%r))))\n" % (rows, str(self.tmp / "seen"), str(share)))
        self.fake_machine(share, queue)
        self.assertEqual(self.smoke.guarded(self.smoke.window, a), 0)
        self.assertEqual(json.loads((self.tmp / "seen").read_text()), [])   # nothing held while the checks ran

    def test_a_timed_run_that_starts_during_the_wait_goes_first(self):
        import os
        import shutil
        for taker in ("timed", "lock"):
            a, out = self.window_args()
            share, queue = self.tmp / "share", self.tmp / "q"
            share.mkdir()
            self.fake_machine(share, queue)
            real_pre, lock = self.smoke.subprocess.run, self.tmp / "rw.lock"

            def preflight(cmd, *args, **kw):   # the last step before the lock: someone else gets in here
                if "preflight" in cmd:
                    if taker == "timed":
                        (share / "gate.busy").write_text("c2x since now pid %d\n" % os.getppid())
                    else:
                        lock.mkdir()
                return real_pre(cmd, *args, **kw)
            self.smoke.subprocess.run = preflight
            real_sleep = self.smoke.time.sleep
            waited = []

            def sleep(s):
                if s != 30:   # wait_for polls every 30 s; subprocess's own waits sleep too
                    return real_sleep(s)
                waited.append(s)
                (share / "gate.busy").unlink(missing_ok=True)
                if taker == "lock" and len(waited) == 1:
                    lock.rmdir()
            self.smoke.time.sleep = sleep
            try:
                self.smoke.guarded(self.smoke.window, a)
            finally:
                self.smoke.subprocess.run, self.smoke.time.sleep = real_pre, real_sleep
            self.assertTrue(waited, "%s: the window did not wait" % taker)
            self.assertNotIn("FileExists", self.posts[-1][1])
            for d in ("out", "wt", "share"):
                shutil.rmtree(self.tmp / d)

    def test_an_exclusive_window_waits_for_lane_jobs_holding_gate_smoke_then_gives_up(self):
        import os
        os.environ["SMOKE_WINDOW_EXCLUSIVE"] = "1"
        self.addCleanup(os.environ.pop, "SMOKE_WINDOW_EXCLUSIVE", None)
        a, out = self.window_args()
        share, queue = self.tmp / "share", self.tmp / "q"
        share.mkdir()
        (queue / "lanes/running").mkdir(parents=True)
        (queue / "lanes/running/crate-suite.pid").write_text("1 %d" % os.getpid())   # a live lane job
        self.fake_machine(share, queue)
        seen = []
        real_sleep = self.smoke.time.sleep
        self.smoke.time.sleep = lambda s: (seen.append(sorted(p.name for p in share.iterdir())), real_sleep(0.6))
        old = self.smoke.WINDOW_WAIT_S
        self.smoke.WINDOW_WAIT_S = 1
        try:
            self.assertEqual(self.smoke.guarded(self.smoke.window, a), 2)
        finally:
            self.smoke.time.sleep, self.smoke.WINDOW_WAIT_S = real_sleep, old
        self.assertEqual(self.posts[-1][0], "failure")
        self.assertIn("lane jobs running: crate-suite", self.posts[-1][1])
        self.assertEqual(seen[0], ["gate.smoke"])   # its own marker while it waits: never gate.busy / gate.handed
        self.assertEqual(list(share.iterdir()), [])

    def stopped_with_shards(self, shards):
        import argparse
        import os
        q = self.tmp / "q"
        (q / "lanes/running").mkdir(parents=True)
        os.environ["GATE_QUEUE_DIR"] = str(q)
        self.addCleanup(lambda: os.environ.pop("GATE_QUEUE_DIR", None))
        self.smoke.SHARDS.clear()
        self.smoke.SHARDS.update(shards)

        def stopped(a):
            a.posted_sha = "abc"
            raise SystemExit("SIGTERM")
        return q / "lanes", lambda: self.smoke.guarded(stopped, argparse.Namespace(cmd="lane", post=False))

    def test_a_stopped_smoke_takes_its_queued_shards_off_the_lane_queue(self):
        lanes, stop = self.stopped_with_shards({"smoke7-abc-eng-s1": "/t/eng", "smoke7-abc-eng-s2": "/t/eng"})
        for n in ("smoke7-abc-eng-s1", "smoke7-abc-eng-s2", "someone-elses-job"):
            (lanes / (n + ".cmd")).write_text("exit 0\n")
        self.assertEqual(stop(), 2)
        self.assertEqual(sorted(p.name for p in lanes.glob("*.cmd")), ["someone-elses-job.cmd"])
        self.assertEqual(self.posts[-1][0], "failure")

    def test_a_stopped_smoke_kills_its_running_shards_by_recorded_pid_only(self):
        import subprocess
        lanes, stop = self.stopped_with_shards({n: "/t/eng" for n in ("smoke7-abc-eng-s1", "smoke7-abc-eng-s2", "smoke7-abc-eng-s3")})
        run = lanes / "running"
        procs = {}
        for n in ("smoke7-abc-eng-s1", "other-job", "xsmoke7-abc-eng-s3"):   # the shard, another job, one whose name ends with s3
            (run / (n + ".cmd")).write_text("sleep 30\n")
            procs[n] = subprocess.Popen(["bash", str(run / (n + ".cmd"))])
            (run / (n + ".pid")).write_text("1 %d" % procs[n].pid)
        procs["reused"] = subprocess.Popen(["sleep", "30"])   # s2's recorded pid now belongs to another process
        (run / "smoke7-abc-eng-s2.cmd").write_text("sleep 30\n")
        (run / "smoke7-abc-eng-s2.pid").write_text("2 %d" % procs["reused"].pid)
        (run / "smoke7-abc-eng-s3.cmd").write_text("sleep 30\n")   # s3's pid now runs a job whose name ends with its own
        (run / "smoke7-abc-eng-s3.pid").write_text("3 %d" % procs["xsmoke7-abc-eng-s3"].pid)
        self.addCleanup(lambda: [p.kill() for p in procs.values()])
        self.assertEqual(stop(), 2)
        self.assertEqual(procs["smoke7-abc-eng-s1"].wait(timeout=5), -15)
        for n in ("other-job", "xsmoke7-abc-eng-s3", "reused"):   # still alive a second later
            with self.assertRaises(subprocess.TimeoutExpired, msg=n):
                procs[n].wait(timeout=1 if n == "other-job" else 0.1)

    def test_a_second_sigterm_does_not_cut_the_stop_short(self):
        import os
        import signal
        lanes, stop = self.stopped_with_shards({"smoke7-abc-eng-s1": "/t/eng", "smoke7-abc-eng-s2": "/t/eng"})
        for n in ("smoke7-abc-eng-s1", "smoke7-abc-eng-s2"):
            (lanes / (n + ".cmd")).write_text("exit 0\n")
        real = self.smoke.say
        self.smoke.say = lambda m: (os.kill(os.getpid(), signal.SIGTERM), real(m))   # a SIGTERM at every step
        old = signal.signal(signal.SIGTERM, lambda *_: (_ for _ in ()).throw(SystemExit("SIGTERM")))
        try:
            self.assertEqual(stop(), 2)
        finally:
            self.smoke.say = real
            signal.signal(signal.SIGTERM, old)
        self.assertEqual(list(lanes.glob("*.cmd")), [])
        self.assertEqual(self.posts[-1][0], "failure")

    def test_two_smokes_of_one_head_name_their_shards_apart(self):
        out = self.tmp / "smoke7-abcdef12"
        a, b = (self.smoke.shard_name(out, r, "rustkit-engine", 1) for r in ("1111aaaa2222", "3333bbbb4444"))
        self.assertNotEqual(a, b)
        self.assertEqual(a, "smoke7-abcdef12-1111aaaa-rustkit-engine-s1")

    def test_a_shard_whose_checkout_is_gone_or_moved_fails_fast(self):
        import subprocess
        wt, exe = self.tmp / "wt", self.tmp / "bin"
        wt.mkdir()
        exe.write_text("#!/bin/bash\necho ran\n")
        exe.chmod(0o755)
        g = lambda *a: subprocess.run(["git", "-C", str(wt), *a], capture_output=True, text=True, check=True).stdout.strip()
        g("init", "-q")
        g("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "a")
        sha = g("rev-parse", "HEAD")
        script = self.tmp / "s.sh"

        def shard(sha_, exe_):
            script.write_text(self.smoke.shard_preflight("x-s1", wt, sha_, str(exe_)) + "exec %s\n" % exe_)
            return subprocess.run(["bash", str(script)], capture_output=True, text=True)
        self.assertEqual((shard(sha, exe).returncode, shard(sha, exe).stdout), (0, "ran\n"))
        moved = shard("0" * 40, exe)
        self.assertEqual(moved.returncode, 4)
        self.assertIn("smoke shard x-s1: checkout %s is missing or no longer at 00000000; not run" % wt, moved.stdout)
        self.assertEqual(shard(sha, self.tmp / "nobin").returncode, 4)
        import shutil
        shutil.rmtree(wt)
        gone = shard(sha, exe)
        self.assertEqual(gone.returncode, 4)
        self.assertIn("is missing or no longer at", gone.stdout)


class RepairedTests(unittest.TestCase):
    """repaired_tests.txt: a branch cut before a test's repair is not red for that test alone. A real little repository; cargo,
    the shard binary and the machine are stand-ins."""
    NAMES = ("m::slow", "m::sound", "m::other")

    def setUp(self):
        import json
        import os
        import tempfile
        import types
        from unittest import mock
        import smoke
        self.smoke, self.json = smoke, json
        self.tmp = Path(tempfile.mkdtemp(prefix="repaired_")).resolve()
        self.addCleanup(__import__("shutil").rmtree, self.tmp, ignore_errors=True)
        self.src, self.wt, self.out = self.tmp / "src", self.tmp / "wt", self.tmp / "out"
        self.g(None, "init", "-q", "-b", "develop", self.src)
        self.commit("base")
        self.g(self.src, "checkout", "-q", "-b", "old")
        self.old = self.commit("a branch cut before the repair")
        self.g(self.src, "checkout", "-q", "develop")
        self.repair = self.commit("the repair")
        self.g(None, "clone", "-q", self.src, self.wt)
        here = self.tmp / "here"
        here.mkdir()
        self.list = here / "repaired_tests.txt"
        self.listed()
        self.posts, self.ran, self.queued = [], [], []
        plan = {k: [] for k in ("stages", "tip_gate", "touched", "edited")}
        self.plan = {**plan, "workspace": False, "smoke": ["suites", "startup"], "suites": [
            {"crate": "one", "args": "test -p one --lib", "window_args": None}, {"crate": "two", "args": "test -p two --lib", "window_args": None}]}
        for p in (mock.patch.object(smoke, "HERE", here), mock.patch.object(smoke, "metadata", lambda *a: {}),
                  mock.patch.object(smoke.paths, "plan", lambda *a, **k: self.plan), mock.patch.object(smoke, "disk_low", lambda p: ""),
                  mock.patch.object(smoke, "post", lambda sha, state, desc, on: self.posts.append((state, desc))),
                  mock.patch.object(smoke, "run", self.run_), mock.patch.object(smoke, "queue_window", lambda a, out: self.queued.append(1) or 0),
                  mock.patch.dict(os.environ, {"GATE_QUEUE_DIR": str(self.tmp / "q")})):
            p.start()
            self.addCleanup(p.stop)
        app = self.tmp / "target/debug/hiwave"
        app.parent.mkdir(parents=True)
        app.write_text("")
        self.args = types.SimpleNamespace(wt=str(self.wt), out=str(self.out), pr=7, sha=None, post=False, target=self.tmp / "target", lane_only=False)
        self.fails = {}     # suite -> its failing tests, or a whole log
        self.alone = {}     # test -> exit codes of its runs by itself

    def g(self, cwd, *args):
        import subprocess
        return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *map(str, args)], cwd=cwd, check=True,
                              capture_output=True, text=True).stdout.strip()

    def commit(self, what):
        self.g(self.src, "commit", "-q", "--allow-empty", "-m", what)
        return self.g(self.src, "rev-parse", "HEAD")

    def listed(self, commit=None):
        c = commit or self.repair
        self.list.write_text("# crate test commit PR runs\none m::slow %s #11\none m::sound %s #12 3\n" % (c, c))

    @staticmethod
    def log_of(bad, cargo=True, total=3):
        if not bad:
            return "running %d tests\ntest result: ok. %d passed; 0 failed; 0 ignored; 0 measured\n" % (total, total)
        return ("running %d tests\n%s\nfailures:\n\n---- x stdout ----\npanicked\n\nfailures:\n%s\ntest result: FAILED. %d passed; %d failed; 0 ignored; 0 measured\n\n"
                % (total, "".join("test %s ... FAILED\n" % b for b in bad), "".join("    %s\n" % b for b in bad), total - len(bad), len(bad))
                + ("error: test failed, to rerun pass `-p one --lib`\nerror: 1 target failed:\n    `-p one --lib`\n" if cargo else ""))

    def run_(self, cmd, log, cwd, env, timeout_s):
        """cargo, or a shard's script with bash"""
        text = Path(cmd[1]).read_text() if cmd[0] == "bash" else " ".join(cmd)
        self.ran.append(text.splitlines()[-1])
        name = text.split("--exact ", 1)[1].split() if "--exact" in text else []
        if len(name) == 1:
            rc = self.alone[name[0]].pop(0)
            log.write_text(self.log_of(name if rc else [], total=1))
            return rc, 1.0
        bad = self.fails.get("shard" if cmd[0] == "bash" else cmd[cmd.index("-p") + 1], [])
        log.write_text(bad if isinstance(bad, str) else self.log_of(bad, cargo=cmd[0] != "bash"))
        return (101 if bad else 0), 1.0

    def lane(self, head=None):
        self.g(self.src, "update-ref", "refs/pull/7/head", head or self.old)
        rc = self.smoke.lane(self.args)
        return rc, self.posts[-1]

    def alone_runs(self):
        return [r for r in self.ran if "--exact" in r]

    def test_a_repaired_test_that_passes_by_itself_is_green_named_and_the_rest_still_runs(self):
        self.fails, self.alone = {"one": ["m::slow"]}, {"m::slow": [0]}
        rc, (state, desc) = self.lane()
        self.assertEqual((rc, state, self.queued), (0, "pending", [1]))   # on to the window phase
        self.assertIn("; passed alone: slow (#11); real window queued", desc)
        self.assertTrue(self.alone_runs()[0].endswith("cargo test -p one --lib --no-fail-fast -- --exact m::slow"), self.ran)
        self.assertTrue(self.ran[-1].endswith("test -p two --lib --no-fail-fast"), self.ran)   # on to the next suite
        self.assertEqual(self.json.loads((self.out / "smoke.json").read_text())["settled"],
                         [{"crate": "one", "test": "m::slow", "pr": "#11", "runs": 1, "most": 1}])

    def test_one_that_fails_by_itself_too_stays_red(self):
        self.fails, self.alone = {"one": ["m::slow"]}, {"m::slow": [101, 0]}
        rc, (state, desc) = self.lane()
        self.assertEqual((rc, state, self.queued, len(self.alone_runs())), (1, "failure", [], 1))
        self.assertIn("test-one (slow failed by itself too)", desc)

    def test_a_test_that_may_run_three_times_says_how_many_it_took_and_is_red_after_three(self):
        self.fails, self.alone = {"one": ["m::sound"]}, {"m::sound": [101, 0, 0]}
        self.assertIn("passed alone: sound (#12, run 2 of 3)", self.lane()[1][1])
        self.alone = {"m::sound": [101, 101, 101, 0]}
        rc, (state, desc) = self.lane()
        self.assertEqual((rc, state), (1, "failure"))
        self.assertIn("sound failed by itself too, 3 times", desc)

    def test_any_other_failed_test_keeps_the_suite_red_and_nothing_runs_again(self):
        self.fails = {"one": ["m::other", "m::slow"]}
        rc, (state, desc) = self.lane()
        self.assertEqual((rc, state, self.alone_runs()), (1, "failure", []))
        self.assertIn("FAIL test-one (", desc)

    def test_the_same_test_in_another_crate_is_not_listed(self):
        self.fails = {"two": ["m::slow"]}
        self.assertEqual((self.lane()[0], self.alone_runs()), (1, []))

    def test_a_branch_that_contains_the_repair_gets_no_second_run(self):
        self.g(self.src, "checkout", "-q", "old")
        self.g(self.src, "-c", "user.name=t", "-c", "user.email=t@example.com", "merge", "-q", "--no-edit", "develop")
        self.fails = {"one": ["m::slow"]}
        self.assertEqual((self.lane(self.g(self.src, "rev-parse", "HEAD"))[0], self.alone_runs()), (1, []))

    def test_a_repair_that_is_not_on_develop_yet_counts_for_nothing(self):
        self.g(self.src, "checkout", "-q", "-b", "later", "develop")
        for commit in (self.commit("not merged"), "0" * 40):
            self.listed(commit)
            self.fails = {"one": ["m::slow"]}
            self.assertEqual((self.lane()[0], self.alone_runs()), (1, []))

    def test_a_failure_the_list_of_tests_does_not_explain_stays_red(self):
        slow = self.log_of(["m::slow"])
        for text in ("error: could not compile `one`\n",
                     "running 3 tests\ntest m::slow ... FAILED\nerror: test failed\n\nCaused by:\n  process didn't exit successfully (signal: 11, SIGSEGV)\n",
                     slow.replace("1 target failed:", "2 targets failed:"),   # another target failed without a result
                     slow.split("error: 1 target")[0],                         # cut off before the last targets ran
                     slow.replace("; 1 failed", "; 2 failed")):
            self.fails = {"one": text}
            self.assertEqual((self.lane()[0], self.alone_runs()), (1, []), text)

    def test_a_shard_is_settled_with_its_own_binary_and_only_when_it_ran_every_test(self):
        (self.out / "logs").mkdir(parents=True)
        (self.tmp / "q/lanes").mkdir(parents=True)
        self.g(self.wt, "fetch", "-q", "origin", "old")
        (self.out / "x-s0.sh").write_text("exec lib --exact %s" % " ".join(self.NAMES))
        h = {"crate": "one", "bad": [], "jobs": [("x-s0", list(self.NAMES))], "others": [], "pkg_dir": self.tmp, "queued_at": 0,
             "script": lambda name, what, tests: "exec lib --exact %s" % " ".join(tests)}

        def finish():
            r = self.smoke.Repaired(self.wt, self.old, self.out)
            return self.smoke.finish_sharded(h, self.wt, self.out, {}, self.smoke.time.time(), r), [s["test"] for s in r.settled]
        self.fails, self.alone = {"shard": ["m::slow", "m::sound"]}, {"m::slow": [0], "m::sound": [0]}
        self.assertEqual(finish(), ((3, []), ["m::slow", "m::sound"]))
        self.assertEqual(self.alone_runs()[1:], ["exec lib --exact m::slow", "exec lib --exact m::sound"])
        self.fails = {"shard": self.log_of(["m::slow"], cargo=False, total=2)}
        self.assertEqual(finish(), ((2, ["x-s0 rc 101"]), []))

    # the waiter's line of heads before #2369 (smoke.HELD_UP); since then no test fails waiting
    GUARD = "GPU test guard: waited 120s for `%s` to finish with the GPU; that test is hung or kept a GPU engine alive while waiting on a helper thread"

    def shard_log(self, slow, held, other=(), slow_failed=True, guard=None, total=60):
        """A shard's log as libtest writes it (#2123, 2026-12-23): `held` gave up waiting for `slow`."""
        said = {**{h: "thread '%s' (46511) panicked at crates/e/src/tests/test_gpu.rs:66:13:\n%s\n" % (h, (guard or self.GUARD) % slow) for h in held},
                **{o: "thread '%s' (46512) panicked at crates/e/src/x.rs:9:5:\nassertion failed\n" % o for o in (*other, *([slow] if slow_failed else []))}}
        return ("running %d tests\ntest %s has been running for over 60 seconds\n" % (total, slow)
                + "".join("test %s ... FAILED\n" % t for t in said) + "\nfailures:\n\n"
                + "".join("---- %s stdout ----\n\n%s\n" % i for i in said.items()) + "\nfailures:\n" + "".join("    %s\n" % t for t in said)
                + "\ntest result: FAILED. %d passed; %d failed; 0 ignored; 0 measured; 9 filtered out\n" % (total - len(said), len(said)))

    def shard(self, text, alone, total=60):
        """(bad, settled) for one shard with this log"""
        (self.out / "logs").mkdir(parents=True, exist_ok=True)
        (self.tmp / "q/lanes").mkdir(parents=True, exist_ok=True)
        self.g(self.wt, "fetch", "-q", "origin", "old")
        (self.out / "x-s0.sh").write_text("exec lib --exact a b")
        self.fails, self.alone, self.ran = {"shard": text}, alone, []
        h = {"crate": "one", "bad": [], "jobs": [("x-s0", ["t"] * total)], "others": [], "pkg_dir": self.tmp, "queued_at": 0,
             "script": lambda name, what, tests: "exec lib --exact %s" % " ".join(tests)}
        r = self.smoke.Repaired(self.wt, self.old, self.out)
        return self.smoke.finish_sharded(h, self.wt, self.out, {}, self.smoke.time.time(), r)[1], r.settled

    def test_tests_held_up_by_a_listed_one_run_by_themselves_and_only_their_number_is_said(self):
        held = ["w::a", "w::b", "w::c"]
        for failed in (True, False):   # the slow one failed, or passed late
            bad, settled = self.shard(self.shard_log("m::slow", held, slow_failed=failed), {t: [0] for t in ("m::slow", *held)})
            self.assertEqual(bad, [])
            self.assertEqual([r.split()[-1] for r in self.ran[1:]], (["m::slow"] if failed else []) + held)
            self.assertEqual(self.smoke.settled_note(settled), "; passed alone: %s3 held up by slow" % ("slow (#11), " if failed else ""))

    def test_a_held_up_test_that_fails_by_itself_is_red(self):
        bad, settled = self.shard(self.shard_log("m::slow", ["w::a", "w::b"]), {"m::slow": [0], "w::a": [0], "w::b": [101, 0]})
        self.assertEqual((bad, settled), (["x-s0 rc 101 (b failed by itself too)"], []))

    def test_nothing_else_in_that_shard_is_settled(self):
        guard = self.GUARD
        for text in (self.shard_log("m::slow", ["w::a"], other=["w::other"]),                           # one more, with its own failure
                     self.shard_log("m::unlisted", ["w::a"], slow_failed=False),                        # held up by a test nobody listed
                     self.shard_log("m::slow", ["w::a"], guard=guard + " or so"),                       # not exactly the guard's line
                     self.shard_log("m::slow", ["w::a"]).replace(
                         "helper thread\n", "helper thread\nthread 'w::a' (1) panicked at x.rs:1:1:\nmore\n"),   # it says more than that
                     self.shard_log("m::slow", ["w::a"], slow_failed=False).replace("test m::slow has been running for over 60 seconds\n", "")):
            bad, settled = self.shard(text, {})
            self.assertEqual((bad, settled, self.ran[1:]), (["x-s0 rc 101"], [], []), text)

    def test_more_held_up_tests_than_one_slow_test_explains_stay_red(self):
        held = ["w::t%d" % i for i in range(41)]
        bad, settled = self.shard(self.shard_log("m::slow", held), {})
        self.assertEqual((bad, settled, self.ran[1:]), (["x-s0 rc 101 (41 tests held up, more than 40)"], [], []))
        self.assertEqual(self.shard(self.shard_log("m::slow", held[:40]), {t: [0] for t in ("m::slow", *held)})[0], [])

    def test_the_status_keeps_its_numbers_in_githubs_140_characters(self):
        s = [{"test": "m::" + "a_long_name_" * 7, "pr": "#2244", "runs": 1, "most": 1}, {"test": "m::" + "b_long_name_" * 7, "pr": "#2272", "runs": 3, "most": 3}]
        for k in (1, 2):
            text = "5012 tests + startup + RW smoke green in 45m10s" + self.smoke.settled_note(s[-k:])
            self.assertLessEqual(len(text), 140, text)
            self.assertIn("(#2272, run 3 of 3)", text)
        held = [{"test": "w::a", "held_up_by": "m::" + "a_long_name_" * 7}] * 17
        text = "5012 tests + startup + RW smoke green in 45m10s" + self.smoke.settled_note(s + held)
        self.assertLessEqual(len(text), 140, text)
        self.assertIn("17 held up by a_long_name", text)
        text = "5012 tests + startup + RW smoke green in 45m10s" + self.smoke.settled_note(s[:1] * 4 + s[1:])
        self.assertLessEqual(len(text), 140, text)
        self.assertIn("(#2272, run 3 of 3)", text)

    def test_a_test_program_without_libtest_is_read_too(self):
        """rustkit-media's media_host prints no list of its failures; the end of a run of 2026-12-23, now with --no-fail-fast."""
        lib = "     Running unittests src/lib.rs (target/debug/deps/m-1)\ntest a::b ... ok\n\ntest result: ok. 67 passed; 0 failed; 0 ignored; 0 measured\n\n"
        own = ("     Running tests/media_host.rs (target/debug/deps/media_host-1)\ntest a_seek ... ok\n\nthread 'engine' panicked at media_host.rs:280:9:\npaused\n"
               "test the_pause ... FAILED\ntest the_end ... ok\n\ntest result: FAILED. 8 passed; 1 failed\nerror: test failed, to rerun pass `-p one --test media_host`\n")
        end = "error: 1 target failed:\n    `-p one --test media_host`\n"
        f = self.smoke.failed_tests
        self.assertEqual(f(lib + own + lib + end, True), ["the_pause"])
        self.assertEqual(f(lib + own.replace("1 failed\n", "1 failed; 0 ignored\n") + lib + end, True), ["the_pause"])   # its line since #2276
        self.assertEqual(f(lib + own.replace("; 1 failed", "; 2 failed") + end, True), [])   # a failure it does not name
        self.assertEqual(f(lib + own + lib, True), [])                                       # cargo's last word is missing
        self.assertEqual(f(lib + own + end.replace("1 target", "2 targets"), True), [])      # another target crashed
        self.assertEqual(f(self.log_of(["m::slow"]).split("error: 1")[0] + own + end.replace("1 target", "2 targets"), True), ["m::slow", "the_pause"])
        self.list.write_text("one the_pause %s #11 3\n" % self.repair)
        self.fails, self.alone = {"one": lib + own + end}, {"the_pause": [101, 0]}
        rc, (state, desc) = self.lane()
        self.assertEqual((rc, len(self.alone_runs())), (0, 2), desc)

    def test_the_list_itself_can_be_read(self):
        import re
        rows = [l.split() for l in (REPO / "scripts/gate/repaired_tests.txt").read_text().splitlines() if l.strip() and not l.startswith("#")]
        for r in rows:
            self.assertTrue((REPO / "crates" / r[0]).is_dir(), r)
            self.assertRegex(" ".join(r[1:]), r"^\w+(::\w+)* [0-9a-f]{40} #\d+( [23])?$")
        self.assertEqual(len({tuple(r[:2]) for r in rows}), len(rows))

    def hung_line(self, test="m::stuck"):
        """The line the engine's GPU guard writes for a holder past its limit, from its format string in tests/test_gpu.rs."""
        import re
        src = re.sub(r"\\\n\s*", "", (REPO / "crates/rustkit-engine/src/tests/test_gpu.rs").read_text())
        said = re.findall(r'"(GPU test guard: `\{name\}` has held the GPU for [^"]*)"', src)
        self.assertEqual(len(said), 1, "the guard's line in test_gpu.rs")
        return said[0].replace("{name}", test).replace("{:.1}", "612.3", 1).replace("{:.1}", "600.0")

    def test_the_guards_line_is_still_the_one_the_engine_writes(self):
        self.assertEqual(self.smoke.hung_on_gpu("x\n%s\ny\n" % self.hung_line()), ["m::stuck"])

    def hung_log(self, cargo=False):
        """A shard's log when the guard ends the run (#2369): one listed test failed first, then a holder hung."""
        log = ("running 60 tests\ntest m::slow ... FAILED\ntest m::stuck has been running for over 60 seconds\n%s\n" % self.hung_line())
        return ("     Running unittests src/lib.rs (target/debug/deps/e-1)\n" + log + "error: test failed, to rerun pass `-p one --lib`\n"
                "\nCaused by:\n  process didn't exit successfully: `e-1` (exit status: 101)\nerror: 1 target failed:\n    `-p one --lib`\n") if cargo else log

    def test_a_hung_gpu_is_red_and_named_and_nothing_runs_again(self):
        bad, settled = self.shard(self.hung_log(), {"m::slow": [0], "m::stuck": [0]})
        self.assertEqual((bad, settled, self.ran[1:]), (["x-s0 rc 101 (stuck held the GPU past its limit; the run ended)"], [], []))

    def test_a_hung_gpu_explains_no_failure_so_no_rerun_can_pass_it(self):
        """flaky.rerun, the tip's reruns and the smoke's own read the failures through these: none is a list to run again."""
        import parse
        for cargo in (False, True):
            self.assertEqual(self.smoke.failed_tests(self.hung_log(cargo), cargo), [], cargo)
            self.assertTrue(parse.cut_short(self.hung_log(cargo)), cargo)
        self.assertFalse(self.smoke.may_be_settled({("one", "m::slow"): ("#1", 1)}, "one", [], {}))


class TipReportWorkflow(unittest.TestCase):
    def test_a_develop_tip_report_is_never_cancelled_by_a_newer_tip(self):
        text = (REPO / ".github/workflows/parity.yml").read_text()
        conc = text[text.index("\nconcurrency:"):text.index("\nenv:")]
        self.assertIn("'develop-tip'", conc)   # one group: GitHub keeps only the newest pending tip
        self.assertIn("cancel-in-progress: ${{ github.event_name == 'pull_request' }}", conc)


if __name__ == "__main__":
    unittest.main()
