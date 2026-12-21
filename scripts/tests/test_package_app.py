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
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts" / "package"))
import bundle  # noqa: E402

BUILD_SH = (REPO / "scripts/package/build_app.sh").read_text()


class Version(unittest.TestCase):
    def setUp(self):
        self.keep = os.environ.pop("HIWAVE_VERSION", None)

    def tearDown(self):
        if self.keep is not None:
            os.environ["HIWAVE_VERSION"] = self.keep

    def test_the_newest_release_in_the_changelog(self):
        text = "# Changelog\n\n## [Unreleased]\n\nstuff\n\n## [V1.7.0] - 2026-12-12\n\n## [V1.6.0] - 2026-11-21\n"
        self.assertEqual(bundle.version(text), "1.7.0")
        self.assertRegex(bundle.version(), r"^\d+\.\d+\.\d+$")   # the real CHANGELOG.md has one

    def test_an_override_wins_and_no_release_is_an_error(self):
        os.environ["HIWAVE_VERSION"] = "2.0.0"
        try:
            self.assertEqual(bundle.version("## [Unreleased]\n"), "2.0.0")
        finally:
            del os.environ["HIWAVE_VERSION"]
        with self.assertRaises(SystemExit):
            bundle.version("## [Unreleased]\n")


class Plist(unittest.TestCase):
    def test_a_web_browser_plist(self):
        pl = plistlib.loads(plistlib.dumps(bundle.info_plist("1.7.0", "4242")))
        self.assertEqual((pl["CFBundleShortVersionString"], pl["CFBundleVersion"]), ("1.7.0", "4242"))
        self.assertEqual((pl["CFBundleExecutable"], pl["CFBundlePackageType"], pl["CFBundleName"]), ("hiwave", "APPL", "HiWave"))
        self.assertRegex(pl["CFBundleIdentifier"], r"^[a-z0-9]+(\.[a-z0-9-]+)+$")
        self.assertEqual(sorted(pl["CFBundleURLTypes"][0]["CFBundleURLSchemes"]), ["http", "https"])
        self.assertIn("public.html", pl["CFBundleDocumentTypes"][0]["LSItemContentTypes"])
        self.assertEqual(pl["CFBundleIconFile"], "HiWave")

    def test_an_app_opened_from_finder_gets_the_stack_cargo_gives_dev_runs(self):
        cfg = (REPO / ".cargo/config.toml").read_text()
        want = re.search(r'^RUST_MIN_STACK\s*=\s*"(\d+)"', cfg, re.M).group(1)
        self.assertEqual(bundle.info_plist("1.0.0", "1")["LSEnvironment"], {"RUST_MIN_STACK": want})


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

    def test_the_marker_is_the_panel_probe_test_hooks_compiles_in(self):
        src = (REPO / "crates/hiwave-app/src/main.rs").read_text()
        at = src.index(bundle.PROBE_MARKER.decode())
        self.assertIn("const PANEL_PROBE", src[max(0, at - 600):at])
        self.assertIn('#[cfg(any(debug_assertions, feature = "test-hooks"))]\nconst PANEL_PROBE', src)

    def test_every_shipped_licence_exists(self):
        for f in bundle.LICENCE_FILES + bundle.LICENCE_DIRS:
            self.assertTrue((REPO / f).exists(), f)
            self.assertIn(f, BUILD_SH)


class LaunchProfile(unittest.TestCase):
    def test_the_launch_profile_names_every_user_setting(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location("launch_check", REPO / "scripts/package/launch_check.py")
        lc = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(lc)
        src = (REPO / "crates/hiwave-app/src/state.rs").read_text()
        body = src[src.index("pub struct UserSettings {"):]
        body = body[:body.index("\n}\n")]
        fields = re.findall(r"^\s*pub (\w+):", body, re.M)
        self.assertEqual(sorted(lc.SETTINGS), sorted(fields))   # a missing field moves the file aside
        self.assertIs(lc.SETTINGS["persist_cookies"], False)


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
                    self.assertRegex(line, r'--sign (-|"\$HIWAVE_SIGN_IDENTITY")', line)

    def test_the_binary_carries_no_build_paths(self):
        self.assertIn('--remap-path-prefix=$REPO=/hiwave', BUILD_SH)
        self.assertIn('--remap-path-prefix=$CARGO_HOME_DIR=/cargo', BUILD_SH)
        self.assertIn('grep -qF -e "$REPO/" -e "$HOME/"', BUILD_SH)

    def test_the_default_signature_is_ad_hoc(self):
        self.assertIn('codesign --force --sign - "$APP"', BUILD_SH)


if __name__ == "__main__":
    unittest.main()
