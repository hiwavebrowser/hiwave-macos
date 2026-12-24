"""tools/replay/local_copy.py: a recorded page as a local site, with nothing fetched from outside."""
import sys
import threading
import unittest
import urllib.error
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "replay"))
import local_copy  # noqa: E402


def entry(url, kind, text, status=200, headers=()):
    return {"request": {"method": "GET", "url": url}, "time": 0,
            "response": {"status": status, "statusText": "", "headers": [{"name": k, "value": v} for k, v in headers],
                         "content": {"mimeType": kind, "text": text}}}


HAR = {"log": {"entries": [
    entry("https://a.example/old", "text/html", "", 302, [("Location", "https://a.example/wiki/Page")]),
    entry("https://a.example/wiki/Page", "text/html", '<link href="//img.example/s.css" integrity="sha256-x">'
          '<img src="https://img.example/p.png"><a href="https://a.example/wiki/Two">two</a>'
          '<a href="https://a.example">home</a><a href="https://other.example/x">out</a><script>u="https:\\/\\/img.example\\/d.json"</script>',
          headers=[("Set-Cookie", "id=secret"), ("Content-Security-Policy", "default-src https:")]),
    entry("https://img.example/s.css", "text/css", "a{background:url(/bg.png)} b{background:url(//a.example/c.png)}"),
    entry("https://img.example/bg.png", "image/png", "picture"),
]}}


class LocalCopy(unittest.TestCase):
    def setUp(self):
        self.log = Path(self.id().replace(".", "_") + ".misses")
        self.addCleanup(self.log.unlink, missing_ok=True)
        self.server = local_copy.Server(HAR, miss_log=self.log)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.root = "http://127.0.0.1:%d" % self.server.server_address[1]

    def get(self, path):
        with urllib.request.urlopen(self.root + path) as r:
            return r.read().decode(), r.headers

    def test_the_page_is_the_first_document_answered_200(self):
        self.assertEqual(self.server.url, self.root + "/wiki/Page")

    def test_recorded_hosts_are_rewritten_and_others_are_not(self):
        body, _ = self.get("/wiki/Page")
        self.assertIn('href="/_h/img.example/s.css"', body)
        self.assertIn('src="/_h/img.example/p.png"', body)
        self.assertIn('href="/wiki/Two"', body)
        self.assertIn('href="/">home', body)
        self.assertIn('"\\/_h\\/img.example\\/d.json"', body)
        self.assertIn('href="https://other.example/x"', body)
        self.assertNotIn("integrity", body)

    def test_no_cookie_and_our_policy_only(self):
        _, headers = self.get("/wiki/Page")
        self.assertIsNone(headers["Set-Cookie"])
        self.assertEqual(headers.get_all("Content-Security-Policy"), [local_copy.POLICY])

    def test_a_style_sheet_of_another_host_keeps_its_own_root(self):
        body, _ = self.get("/_h/img.example/s.css")
        self.assertIn("url(/_h/img.example/bg.png)", body)
        self.assertIn("url(/c.png)", body)
        self.assertEqual(self.get("/_h/img.example/bg.png")[0], "picture")

    def test_a_redirect_stays_here(self):
        self.assertIn("two</a>", self.get("/old")[0])

    def test_what_was_not_recorded_is_a_404_and_is_written_down(self):
        with self.assertRaises(urllib.error.HTTPError) as e:
            self.get("/_h/img.example/none.png")
        self.assertEqual(e.exception.code, 404)
        e.exception.close()
        self.assertEqual(self.log.read_text(), "MISS GET https://img.example/none.png\n")


if __name__ == "__main__":
    unittest.main()
