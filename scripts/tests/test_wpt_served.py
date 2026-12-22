import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import wpt_served


class Pages(unittest.TestCase):
    def test_the_pages_wptserve_generates(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            harness = "<script src=/resources/testharness.js></script>"
            for name, text in {
                "d/a.any.js": "test(() => {});",
                "d/b.any.js": "// META: title=b\n// META: global=window,worker\n",
                "d/c.window.js": "", "d/w.worker.js": "", "d/e.html": harness, "d/ref.html": "<p>",
                "d/f.tentative.any.js": "", "d/resources/g.html": harness, "d/h.py": "",
            }.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text)
            self.assertEqual(list(wpt_served.pages(root, "d")), [
                "d/a.any.html", "d/a.any.worker.html",
                "d/b.any.html", "d/b.any.worker.html", "d/b.any.sharedworker.html",
                "d/c.window.html", "d/e.html", "d/w.worker.html",
            ])
            self.assertEqual(list(wpt_served.pages(root, "d/e.html")), ["d/e.html"])


if __name__ == "__main__":
    unittest.main()
