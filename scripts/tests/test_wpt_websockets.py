#!/usr/bin/env python3
"""wpt_websockets.py --summary fails on a loss nobody has explained. Run: python3 scripts/tests/test_wpt_websockets.py"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).parents[1] / "wpt_websockets.py"


def row(page, **subtests):
    return {"test": page, "status": "OK", "subtests": [{"name": n, "status": s} for n, s in subtests.items()]}


class Summary(unittest.TestCase):
    CHROME = [row("a.html", one="PASS", two="PASS"), row("b.html", three="PASS", four="FAIL")]

    def summary(self, reference, result, known=None):
        with tempfile.TemporaryDirectory() as folder:
            args = []
            for name, rows in (("reference", reference), ("result", result)):
                path = Path(folder, name)
                path.write_text("".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8")
                args.append(str(path))
            if known is not None:
                Path(folder, "known").write_text(json.dumps(known), encoding="utf-8")
                args += ["--known", str(Path(folder, "known"))]
            done = subprocess.run([sys.executable, str(SCRIPT), "--summary", *args], capture_output=True, encoding="utf-8")
            return done.returncode, done.stdout + done.stderr

    def test_what_chrome_fails_is_not_a_loss(self):
        self.assertEqual(self.summary(self.CHROME, self.CHROME)[0], 0)

    def test_a_failed_subtest_and_an_absent_page_are_losses(self):
        failed = [row("a.html", one="PASS", two="FAIL"), self.CHROME[1]]
        for result in (failed, self.CHROME[:1], []):
            self.assertEqual(self.summary(self.CHROME, result)[0], 1)

    def test_a_reason_covers_the_subtests_it_names_only(self):
        lost = [row("a.html", one="FAIL", two="FAIL"), self.CHROME[1]]
        self.assertEqual(self.summary(self.CHROME, lost, {"a.html": {"reason": "r"}})[0], 0)
        code, said = self.summary(self.CHROME, lost, {"a.html": {"reason": "r", "subtests": ["one"]}})
        self.assertEqual(code, 1)
        self.assertIn("1 of 3 lost without a reason", said)
        self.assertNotEqual(self.summary(self.CHROME, lost, {"a.html": {"reason": ""}})[0], 0)

    def test_the_servers_port_in_a_name_is_no_loss(self):
        at = lambda port, status: [row("a.html", **{f'new WebSocket("ftp://127.0.0.1:{port}/")': status})]
        self.assertEqual(self.summary(at(1, "PASS"), at(2, "PASS"))[0], 0)
        self.assertEqual(self.summary(at(1, "PASS"), at(2, "FAIL"))[0], 1)

    def test_an_empty_reference_proves_nothing(self):
        self.assertEqual(self.summary([], self.CHROME)[0], 1)


if __name__ == "__main__":
    unittest.main()
