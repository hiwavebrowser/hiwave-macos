#!/usr/bin/env python3
"""scripts/package: the macOS app bundle (build_app.sh, bundle.py) is assembled the way an installed app needs.

The build itself (cargo, sips, iconutil, codesign, hdiutil) runs on a Mac: build_app.sh ends with
`bundle.py check`, and launch_check.py starts the bundle outside the checkout. These tests cover what
decides the bundle without a build: the version, Info.plist, the icon, the check, and that the build
script never enables test hooks or names a signing identity.

Pure Python standard library (script-guards CI lane). Run: python3 scripts/tests/test_package_app.py
"""
import os
import plistlib
import re
import struct
import sys
import tempfile
import unittest
from unittest import mock
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts" / "package"))
import bundle  # noqa: E402

BUILD_SH = (REPO / "scripts/package/build_app.sh").read_text()


def typed_versions(html):
    """The version numbers a page has typed into it, anywhere but in an SVG path's data ("9.504.5" is two coordinates)."""
    text = re.sub(r"""(<path\b[^>]*?\sd=)("[^"]*"|'[^']*')""", r"\1", html)
    return re.findall(r"\bv?\d+\.\d+\.\d+\b", text)


class Version(unittest.TestCase):
    def test_the_newest_release_in_a_changelog(self):
        text = "# Changelog\n\n## [Unreleased]\n\nstuff\n\n## [V1.7.0] - 2026-12-12\n\n## [V1.6.0] - 2026-11-21\n"
        self.assertEqual(bundle.changelog_release(text), "1.7.0")
        with self.assertRaises(SystemExit):
            bundle.changelog_release("## [Unreleased]\n")

    def test_the_cargo_version_is_the_newest_release(self):
        # One version everywhere: Info.plist, the DMG name, the User-Agent and the About page all
        # read the workspace's Cargo version; the release promotion bumps it with CHANGELOG.md.
        self.assertEqual(bundle.version(), bundle.changelog_release((REPO / "CHANGELOG.md").read_text()))

    def test_the_app_and_the_identity_take_the_workspace_version(self):
        for crate in ("hiwave-app", "rustkit-common"):
            self.assertRegex((REPO / "crates" / crate / "Cargo.toml").read_text(), r"(?m)^version\.workspace = true$", crate)
        ident = (REPO / "crates/rustkit-common/src/identity.rs").read_text()
        self.assertIn('pub const HIWAVE_VERSION: &str = env!("CARGO_PKG_VERSION");', ident)
        self.assertNotIn("HIWAVE_VERSION", BUILD_SH.replace("bundle.py\" version", ""), "no second version knob")
        self.assertIn('DMG="$OUT/HiWave-$VERSION-arm64.dmg"', BUILD_SH)

    def test_no_shipped_ui_page_names_a_version_of_its_own(self):
        # Every page the app embeds (include_str! of ui/*.html) shows the version through the
        # `{{HIWAVE_VERSION}}` badge the app fills in, never a number typed into the page.
        src = "\n".join(p.read_text() for p in (REPO / "crates/hiwave-app/src").rglob("*.rs"))
        pages = sorted(set(re.findall(r'include_str!\("ui/([^"]+\.html)"\)', src)))
        self.assertIn("settings.html", pages)
        for page in pages:
            text = (REPO / "crates/hiwave-app/src/ui" / page).read_text()
            self.assertEqual(typed_versions(text), [], page)
        self.assertIn("{{HIWAVE_VERSION}}", (REPO / "crates/hiwave-app/src/ui/settings.html").read_text())

    def test_a_version_typed_into_a_page_is_found_beside_path_data(self):
        icon = '<svg><path class="i"\n d="M0 9.504.5C5 1.003.07 1 2z" fill="none"/></svg>'
        self.assertEqual(typed_versions(icon), [])
        for planted in ("<b>HiWave 1.7.0</b>", '<i title="v1.7.0"></i>', "<script>var v = '1.7.0';</script>",
                        '<path data-v="1.7.0" d="M0 0"/>'):
            self.assertEqual([v.lstrip("v") for v in typed_versions(icon + planted + icon)], ["1.7.0"], planted)
        page = (REPO / "crates/hiwave-app/src/ui/about.html").read_text()
        self.assertEqual(typed_versions(page.replace("</body>", "<p>Version 1.7.0</p></body>")), ["1.7.0"])

    def test_an_untracked_file_refuses_the_build(self):
        # R2: SOURCE names the commit, so a file the commit lacks (untracked, not ignored) could be
        # built in unseen. The check runs before any build step.
        import subprocess
        with tempfile.TemporaryDirectory() as t:
            repo = Path(t)
            (repo / "scripts/package").mkdir(parents=True)
            (repo / "scripts/package/build_app.sh").write_text(BUILD_SH)
            (repo / ".gitignore").write_text("target/\n")
            git = lambda *a: subprocess.run(["git", "-C", t, *a], check=True, capture_output=True)
            git("init", "-q")
            git("add", ".")
            git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "t")
            (repo / "target").mkdir()
            (repo / "target/ignored").write_text("x")
            (repo / "stray.rs").write_text("x")
            r = subprocess.run(["bash", str(repo / "scripts/package/build_app.sh")], capture_output=True, text=True,
                               env={**os.environ, "CARGO_TARGET_DIR": str(repo / "target")})
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn("uncommitted changes", r.stderr)

    def test_an_interrupted_build_cleans_up(self):
        # R2: an interrupt (Ctrl-C, a lane deadline's SIGTERM) must not leave the DMG mounted or the
        # staging folders behind.
        self.assertRegex(BUILD_SH, r"(?m)^trap cleanup EXIT$")
        self.assertRegex(BUILD_SH, r"(?m)^trap 'exit 130' INT$")
        self.assertRegex(BUILD_SH, r"(?m)^trap 'exit 143' TERM$")
        body = BUILD_SH[BUILD_SH.index("cleanup() {"):]
        body = body[:body.index("\n}\n")]
        for part in ('hdiutil detach', '"$STAGE"', '"$ICONSET"', '"$MNT"', '"$DMG_PARTIAL"'):
            self.assertIn(part, body)

    def test_a_packaged_build_names_its_commit(self):
        # The About page shows it (crates/hiwave-app/src/about_version.rs); the User-Agent does not.
        self.assertIn("export HIWAVE_BUILD_COMMIT", BUILD_SH)


class Plist(unittest.TestCase):
    def test_a_web_browser_plist(self):
        pl = plistlib.loads(plistlib.dumps(bundle.info_plist("1.7.0", "4242")))
        self.assertEqual((pl["CFBundleShortVersionString"], pl["CFBundleVersion"]), ("1.7.0", "4242"))
        self.assertEqual((pl["CFBundleExecutable"], pl["CFBundlePackageType"], pl["CFBundleName"]), ("hiwave", "APPL", "HiWave"))
        self.assertRegex(pl["CFBundleIdentifier"], r"^[a-z0-9]+(\.[a-z0-9-]+)+$")
        self.assertEqual(sorted(pl["CFBundleURLTypes"][0]["CFBundleURLSchemes"]), ["http", "https"])
        self.assertIn("public.html", pl["CFBundleDocumentTypes"][0]["LSItemContentTypes"])
        self.assertEqual(pl["CFBundleIconFile"], "HiWave")

    def test_no_launch_environment(self):
        # LaunchServices applies LSEnvironment only to its own launches; threads that run script
        # size their stacks in code instead.
        self.assertNotIn("LSEnvironment", bundle.info_plist("1.0.0", "1"))


class Icon(unittest.TestCase):
    def test_the_placeholder_icon_is_a_square_rgba_png(self):
        png = bundle.icon_png(64)
        self.assertEqual(png[:8], b"\x89PNG\r\n\x1a\n")
        w, h, depth, colour = struct.unpack(">IIBB", png[16:26])
        self.assertEqual((w, h, depth, colour), (64, 64, 8, 6))


class Check(unittest.TestCase):
    def make(self, t, exe=b"\xcf\xfa\xed\xfe binary", ver="1.7.0"):
        app = Path(t) / "HiWave.app"
        c = app / "Contents"
        (c / "MacOS").mkdir(parents=True)
        (c / "Resources" / "LICENSES").mkdir(parents=True)
        (c / "MacOS" / "hiwave").write_bytes(exe)
        os.chmod(c / "MacOS" / "hiwave", 0o755)
        (c / "Resources" / "HiWave.icns").write_bytes(b"icns")
        for f in bundle.LICENCE_FILES:
            (c / "Resources" / f).write_text("x")
        (c / "Resources" / "LICENSES" / "MPL-2.0.txt").write_text("x")
        (c / "Resources" / "SOURCE").write_text(bundle.source_text(ver, "ab" * 20))
        (c / "Info.plist").write_bytes(plistlib.dumps(bundle.info_plist(ver, "12")))
        return app

    def test_a_complete_bundle_passes(self):
        with tempfile.TemporaryDirectory() as t:
            self.assertEqual(bundle.check(self.make(t), "1.7.0"), [])

    def test_a_binary_with_test_hooks_fails(self):
        with tempfile.TemporaryDirectory() as t:
            bad = bundle.check(self.make(t, exe=b"xx" + bundle.PROBE_MARKER + b"yy"), "1.7.0")
            self.assertEqual(len(bad), 1)
            self.assertIn("test-hooks", bad[0])

    def test_a_wrong_version_or_a_missing_licence_fails(self):
        with tempfile.TemporaryDirectory() as t:
            app = self.make(t, ver="1.6.0")
            (app / "Contents/Resources/THIRD_PARTY_NOTICES.md").unlink()
            bad = bundle.check(app, "1.7.0")
            self.assertTrue(any("CFBundleShortVersionString" in b for b in bad), bad)
            self.assertTrue(any("THIRD_PARTY_NOTICES.md" in b for b in bad), bad)

    def test_the_bundle_names_its_source_and_commit(self):
        with tempfile.TemporaryDirectory() as t:
            app = self.make(t)
            src = (app / "Contents/Resources/SOURCE").read_text()
            self.assertIn(bundle.SOURCE_URL, src)
            self.assertIn("ab" * 20, src)
            (app / "Contents/Resources/SOURCE").write_text("somewhere")
            self.assertTrue(any("SOURCE" in b for b in bundle.check(app, "1.7.0")))

    def test_the_marker_is_the_panel_probe_test_hooks_compiles_in(self):
        src = (REPO / "crates/hiwave-app/src/main.rs").read_text()
        at = src.index(bundle.PROBE_MARKER.decode())
        self.assertIn("const PANEL_PROBE", src[max(0, at - 600):at])
        self.assertIn('#[cfg(any(debug_assertions, feature = "test-hooks"))]\nconst PANEL_PROBE', src)

    def test_every_shipped_licence_exists(self):
        for f in bundle.LICENCE_FILES + bundle.LICENCE_DIRS:
            self.assertTrue((REPO / f).exists(), f)
            self.assertIn(f, BUILD_SH)


def load_launch_check():
    import importlib.util
    spec = importlib.util.spec_from_file_location("launch_check", REPO / "scripts/package/launch_check.py")
    lc = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(lc)
    return lc


class LaunchProfile(unittest.TestCase):
    def test_the_launch_profile_names_every_user_setting(self):
        lc = load_launch_check()
        src = (REPO / "crates/hiwave-app/src/state.rs").read_text()
        body = src[src.index("pub struct UserSettings {"):]
        body = body[:body.index("\n}\n")]
        fields = re.findall(r"^\s*pub (\w+):", body, re.M)
        self.assertEqual(sorted(lc.SETTINGS), sorted(fields))   # a missing field moves the file aside
        self.assertIs(lc.SETTINGS["persist_cookies"], False)


    def test_a_sigterm_stops_the_app_and_frees_the_lock(self):
        # A serial-runner stop or deadline is a SIGTERM: the job must not leave the real-window lock.
        import signal
        import subprocess
        import time
        with tempfile.TemporaryDirectory() as t:
            lock, pidf = Path(t) / "realwindow.lock", Path(t) / "app.pid"
            child = subprocess.Popen([sys.executable, "-c", (
                "import sys, subprocess, time; sys.path.insert(0, %r); import launch_check as lc\n"
                "from pathlib import Path\n"
                "with lc.holding(Path(%r)):\n"
                "    p = lc.start([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
                "    Path(%r).write_text(str(p.pid))\n"
                "    time.sleep(60)\n") % (str(REPO / "scripts/package"), str(lock), str(pidf))])
            end = time.time() + 20
            while not pidf.exists() and time.time() < end:
                time.sleep(0.05)
            self.assertTrue(lock.is_dir(), "the lock is held while the app runs")
            app_pid = int(pidf.read_text())
            child.send_signal(signal.SIGTERM)
            child.wait(10)
            self.assertFalse(lock.exists(), "the lock was released")
            time.sleep(0.2)
            with self.assertRaises(ProcessLookupError):
                os.kill(app_pid, 0)

    def test_a_sigterm_as_the_lock_is_taken_still_frees_it(self):
        # R2: the SIGTERM handler goes in before the lock. A signal that lands just after the mkdir
        # must still release the lock, not kill the job with the lock left behind.
        import signal
        import subprocess
        with tempfile.TemporaryDirectory() as t:
            lock = Path(t) / "realwindow.lock"
            child = subprocess.run([sys.executable, "-c", (
                "import os, signal, sys; sys.path.insert(0, %r); import launch_check as lc\n"
                "from pathlib import Path\n"
                "class P(type(Path())):\n"
                "    def mkdir(self, *a, **k):\n"
                "        super().mkdir(*a, **k)\n"
                "        os.kill(os.getpid(), signal.SIGTERM)\n"
                "with lc.holding(P(%r)):\n"
                "    pass\n") % (str(REPO / "scripts/package"), str(lock))], capture_output=True, timeout=30)
            self.assertFalse(lock.exists(), "the lock was released")
            self.assertEqual(child.returncode, 128 + signal.SIGTERM, child.stderr)

    def test_the_launched_copy_has_its_own_bundle_id(self):
        # macOS keeps preferences and saved window state per bundle id in the real user's Library,
        # whatever HOME says: the check must not share an installed HiWave's.
        lc = load_launch_check()
        self.assertNotEqual(lc.TEST_BUNDLE_ID, bundle.BUNDLE_ID)
        with tempfile.TemporaryDirectory() as t:
            app = Check().make(t)
            lc.retag(app, sign=False)
            pl = plistlib.loads((app / "Contents/Info.plist").read_bytes())
            self.assertEqual(pl["CFBundleIdentifier"], lc.TEST_BUNDLE_ID)
            for p in lc.bundle_state_paths(Path(t)):
                self.assertIn(lc.TEST_BUNDLE_ID, p.name)


class PersonalData(unittest.TestCase):
    def test_a_planted_user_name_is_found_anywhere_in_a_bundle_or_a_dmg(self):
        import getpass
        user = getpass.getuser()
        with tempfile.TemporaryDirectory() as t:
            app = Check().make(t)
            terms = bundle.personal_terms([])
            self.assertIn(user, terms)
            self.assertEqual(bundle.scan([app], terms), [])
            (app / "Contents/Resources/LICENSES/MPL-2.0.txt").write_text("built by %s" % user.upper())
            hits = bundle.scan([app], terms)
            self.assertEqual(len(hits), 1, hits)
            self.assertIn("MPL-2.0.txt", hits[0])
            dmg = Path(t) / "x.dmg"
            dmg.write_bytes(b"\0" * 100 + user.encode() + b"\0")
            self.assertEqual(len(bundle.scan([dmg], terms)), 1)

    def test_terms_cover_host_and_the_physical_path_of_a_linked_dir(self):
        with tempfile.TemporaryDirectory() as t:
            real = Path(t) / "real-checkout"
            real.mkdir()
            link = Path(t) / "linked"
            link.symlink_to(real)
            terms = bundle.personal_terms([str(link)])
            self.assertIn(str(link), terms)
            self.assertIn(str(real.resolve()), terms)
            self.assertIn(str(Path.home()), terms)
        with mock.patch("socket.gethostname", return_value="someones-laptop.example"):
            terms = bundle.personal_terms([])
            self.assertIn("someones-laptop.example", terms)
            self.assertIn("someones-laptop", terms)

    def test_a_host_nobody_named_is_no_term_but_its_full_name_is(self):
        with mock.patch("socket.gethostname", return_value="Mac.example"):
            terms = bundle.personal_terms([])
        self.assertIn("Mac.example", terms)
        self.assertNotIn("Mac", terms)

    def test_the_build_remaps_and_scans_every_build_path(self):
        self.assertIn('REPO=$(cd "$(dirname "$0")/../.." && pwd -P)', BUILD_SH)
        for name in ("REPO", "LREPO", "TARGET_DIR", "CARGO_HOME_DIR", "HOME_P"):
            self.assertIn("$%s=" % name, BUILD_SH, name)
        self.assertIn('bundle.py" scan "$APP"', BUILD_SH)
        self.assertIn('bundle.py" scan "$DMG" "$MNT"', BUILD_SH)


class BuildScript(unittest.TestCase):
    def test_the_release_build_has_no_test_hooks_and_no_extra_features(self):
        builds = [l for l in BUILD_SH.splitlines() if "cargo build" in l and not l.lstrip().startswith("#")]
        self.assertEqual(len(builds), 1, builds)
        self.assertIn("--release", builds[0])
        self.assertNotIn("test-hooks", builds[0])
        self.assertNotIn("--features", builds[0])
        self.assertNotIn("--all-features", builds[0])

    def test_no_signing_identity_or_team_id_is_in_the_repo(self):
        for name in ("build_app.sh", "bundle.py", "launch_check.py"):
            text = (REPO / "scripts/package" / name).read_text()
            self.assertNotRegex(text, r"Developer ID Application: [^\"$.]", name)
            # a team id: 10 capitals and digits, both present
            self.assertNotRegex(text, r"\b(?=[A-Z0-9]*\d)(?=[A-Z0-9]*[A-Z])[A-Z0-9]{10}\b", name)
            self.assertNotIn("--team-id", text, name)
            for line in text.splitlines():
                if "--sign" in line:
                    self.assertRegex(line, r'--sign"?,? "?(-|\$HIWAVE_SIGN_IDENTITY)("|\s)', line)

    def test_the_third_party_notices_are_current(self):
        self.assertIn("scripts/third_party_notices.py --check", BUILD_SH)

    def test_the_jit_entitlement_is_noted(self):
        self.assertIn("com.apple.security.cs.allow-jit", BUILD_SH)

    def test_the_default_signature_is_ad_hoc(self):
        self.assertIn('codesign --force --sign - "$APP"', BUILD_SH)


if __name__ == "__main__":
    unittest.main()
