"""scripts/node_deps.py installs the Chrome tools' Node packages from the lockfile without the network.

The package here is a small one packed on the spot, so the test needs npm but no network and no filled cache.
Run by CI's script-guards job (python3 and pytest) and the gate's scripts stage.
Run: python3 scripts/tests/test_node_deps.py
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT / "scripts" / "gate"))
import node_deps  # noqa: E402
import stages  # noqa: E402

URL = "https://registry.npmjs.org/demo/-/demo-1.0.0.tgz"


@unittest.skipUnless(shutil.which("npm"), "npm is not installed")
class OfflineInstall(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.repo = self.tmp / "repo"
        self.oracle = self.repo / node_deps.ORACLE
        self.oracle.mkdir(parents=True)
        env = mock.patch.dict(os.environ, {"npm_config_cache": str(self.tmp / "cache")})
        env.start()
        self.addCleanup(env.stop)

        src = self.tmp / "demo"
        src.mkdir()
        (src / "package.json").write_text(json.dumps({"name": "demo", "version": "1.0.0"}))
        packed = json.loads(self.npm("pack", "--json", cwd=src))
        packed = packed[0] if isinstance(packed, list) else packed["demo"]
        self.lock(packed["integrity"])

    def npm(self, *args, cwd):
        return subprocess.run(["npm", *args], cwd=cwd, capture_output=True, text=True, check=True).stdout

    def lock(self, integrity):
        deps = {"demo": "1.0.0"}
        (self.oracle / "package.json").write_text(json.dumps({"name": "t", "version": "1.0.0", "dependencies": deps}))
        packages = {
            "": {"name": "t", "version": "1.0.0", "dependencies": deps},
            "node_modules/demo": {"version": "1.0.0", "resolved": URL, "integrity": integrity},
        }
        (self.oracle / "package-lock.json").write_text(
            json.dumps({"name": "t", "version": "1.0.0", "lockfileVersion": 3, "requires": True, "packages": packages}))

    def test_a_filled_cache_installs_without_the_network(self):
        # `npm pack` in setUp put the package in the cache, under the integrity the lockfile names.
        self.assertEqual(node_deps.missing(self.repo), ["demo 1.0.0"])
        self.assertEqual(node_deps.install(self.repo), "")
        self.assertEqual(node_deps.missing(self.repo), [])

    def test_an_empty_cache_stops_and_names_the_fix(self):
        with mock.patch.dict(os.environ, {"npm_config_cache": str(self.tmp / "empty")}):
            why = node_deps.install(self.repo)
        self.assertIn("node_deps.py fill", why)
        self.assertEqual(node_deps.missing(self.repo), ["demo 1.0.0"])

    def test_packages_in_place_are_not_installed_again(self):
        self.put("1.0.0")
        with mock.patch.object(node_deps, "npm_ci", side_effect=AssertionError("npm ran")):
            self.assertEqual(node_deps.install(self.repo), "")

    def test_another_version_counts_as_missing(self):
        self.put("0.9.0")
        self.assertEqual(node_deps.missing(self.repo), ["demo 1.0.0"])

    def put(self, version):
        d = self.oracle / "node_modules/demo"
        d.mkdir(parents=True)
        (d / "package.json").write_text(json.dumps({"version": version}))


class Repo(unittest.TestCase):
    def test_every_required_package_in_the_lockfile_is_installed_or_named(self):
        for name in node_deps.missing(ROOT):
            self.assertRegex(name, r"^(playwright|playwright-core|pixelmatch|pngjs) \d")

    def test_the_gate_installs_before_it_starts_and_after_the_merges(self):
        for fn in (stages.preflight, stages.stage_merge):
            self.assertIn("install", fn.__code__.co_names, fn.__name__)


if __name__ == "__main__":
    unittest.main()
