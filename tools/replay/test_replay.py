#!/usr/bin/env python3
"""Tests for the replay server, the trace diff, and the Chrome trace helpers.

Run: python3 tools/replay/test_replay.py; CI runs it from script guards (scripts/tests/test_replay_tools.py)."""

import json
import os
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from diff_trace import first_divergence  # noqa: E402
from normalize import normalize_url  # noqa: E402
from server import COMPARED_HEADERS, HarArchive, serve  # noqa: E402

HAR = HERE / "fixtures" / "synthetic.har"
SECRET = "secret-cookie-value"


def request(port, url, headers=None):
    opener = urllib.request.Request(url, headers=headers or {}, method="GET")
    with urllib.request.urlopen(opener, timeout=5) as response:
        return response.status, dict(response.headers), response.read()


class NormalizeTests(unittest.TestCase):
    def test_sorts_query_and_drops_fragment_and_default_port(self):
        self.assertEqual(
            normalize_url("HTTPS://Example.TEST:443/search?b=2&a=1#frag"),
            "https://example.test/search?a=1&b=2",
        )
        self.assertEqual(normalize_url("http://example.test:8080/a"), "http://example.test:8080/a")
        self.assertEqual(normalize_url("https://example.test/a/"), "https://example.test/a/")

    def test_drops_the_next_js_rsc_cache_buster(self):
        # Next.js adds `_rsc=<hash>` to an RSC fetch. The hash changes between runs and
        # browsers, so without this a replayed RSC payload (yahoo's 312 KB article) never
        # matches its recorded entry and is answered 404 (YAHOO-REACT-RENDER).
        self.assertEqual(
            normalize_url("https://example.test/news/a.html?_rsc=1x2y3&p=1"),
            normalize_url("https://example.test/news/a.html?p=1&_rsc=zz9"),
        )
        # The marker stays, valueless, so an RSC fetch never shares a key with the document.
        self.assertEqual(normalize_url("https://example.test/a?_rsc=abc"), "https://example.test/a?_rsc=")

    def test_drops_the_youtube_client_playback_nonce(self):
        # YouTube's player names each playback with a random `cpn`, new every load, in its
        # googlevideo segment requests: a replay of a /watch recording asks with another.
        a = "https://rr4---sn-x.googlevideo.com/videoplayback?cpn=En38dkme&rn=1&expire=9"
        b = "https://rr4---sn-x.googlevideo.com/videoplayback?rn=1&cpn=ShZwB9YG&expire=9"
        self.assertEqual(normalize_url(a), normalize_url(b))
        self.assertNotEqual(normalize_url(a), normalize_url(a.replace("rn=1", "rn=2")))
        # Elsewhere a `cpn` is kept.
        self.assertNotEqual(
            normalize_url("https://example.test/v?cpn=1"), normalize_url("https://example.test/v?cpn=2")
        )
        self.assertNotEqual(normalize_url("https://example.test/a?_rsc=abc"), normalize_url("https://example.test/a"))
        self.assertEqual(normalize_url("https://example.test/a?rsc=1&x_rsc=2"), "https://example.test/a?rsc=1&x_rsc=2")


class RunBusterTests(unittest.TestCase):
    """REPLAY-CACHE-BUSTERS: first-party query keys whose value changes on every run of the same recording with
    the same binary (two replays per board site, #1959's request log, 2026-12-16). Each is scoped to its host
    and path: the same key name elsewhere keeps its value."""

    def test_the_per_run_beacon_keys_lose_their_values_on_their_host_and_path_only(self):
        for url, key in (("https://www.instagram.com/ajax/bz?__a=1&__s=abc%3Adef%3Aghi", "__s"),
                         ("https://www.bing.com/fd/ls/l?IG=1F&Type=Event&DATA=%7B%22a%22%3A1%7D", "DATA"),
                         ("https://www.google.com/gen_204?s=web&t=aft&rt=wsrt.123,aft.456&ei=E1", "rt"),
                         ("https://www.google.com/gen_204?s=web&t=aft&rt=wsrt.123,aft.456&ei=E1", "t"),
                         ("https://www.google.com/gen_204?s=web&zx=1765900000000&ei=E1", "zx")):
            other = url.replace("%s=" % key, "%s=x9" % key, 1)
            self.assertEqual(normalize_url(url), normalize_url(other), url)
            from urllib.parse import parse_qsl, urlparse
            self.assertEqual(dict(parse_qsl(urlparse(normalize_url(url)).query, keep_blank_values=True))[key], "", url)
            # The same key on another path or host keeps its value.
            for elsewhere in (url.replace("/ajax/bz", "/ajax/qm").replace("/fd/ls/l", "/fd/ls/x").replace("/gen_204", "/complete/search"),
                              url.replace("www.", "m.")):
                self.assertNotEqual(normalize_url(elsewhere), normalize_url(elsewhere.replace("%s=" % key, "%s=x9" % key, 1)), elsewhere)
        # The other keys on a beacon keep their values: `ei` and `s` still tell google's beacons apart.
        a = "https://www.google.com/gen_204?s=web&t=aft&rt=1&ei=E1"
        self.assertNotEqual(normalize_url(a), normalize_url(a.replace("ei=E1", "ei=E2")))

    def test_the_server_answers_a_beacon_whose_buster_changed(self):
        har = Path(tempfile.mkdtemp()) / "beacon.har"
        entries = [_har_entry("https://www.bing.com/fd/ls/l?IG=1F&DATA=recorded", "first"),
                   _har_entry("https://www.bing.com/fd/ls/l?IG=1F&DATA=recorded2", "second"),
                   _har_entry("https://www.bing.com/fd/ls/x?DATA=recorded", "other")]
        har.write_text(json.dumps({"log": {"entries": entries}}), encoding="utf-8")
        miss = har.parent / "miss.log"
        server = serve(har, time_scale=0, tls=False, miss_log=miss)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        port = server.server_address[1]
        try:
            def get(original):
                from urllib.parse import urlparse
                parsed = urlparse(original)
                sent = {"X-Original-Url": original, "Host": parsed.netloc}
                return request(port, "http://127.0.0.1:%d%s?%s" % (port, parsed.path, parsed.query), sent)[2].decode()
            # A new run's values: the nth beacon still gets the nth recorded answer.
            self.assertEqual(get("https://www.bing.com/fd/ls/l?DATA=run2a&IG=1F"), "first")
            self.assertEqual(get("https://www.bing.com/fd/ls/l?IG=1F&DATA=run2b"), "second")
            # Another path keeps DATA's value: a changed one is a miss, as before.
            with self.assertRaises(urllib.error.HTTPError):
                get("https://www.bing.com/fd/ls/x?DATA=run2")
            self.assertEqual(get("https://www.bing.com/fd/ls/x?DATA=recorded"), "other")
        finally:
            server.shutdown()
            server.server_close()


class ServerTests(unittest.TestCase):
    def setUp(self):
        self.miss = Path(tempfile.mkdtemp()) / "miss.log"
        self.server = serve(HAR, miss_log=self.miss, time_scale=1.0, tls=True)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.port = self.server.server_address[1]

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()

    def hiwave(self, original, headers=None):
        from urllib.parse import urlparse
        parsed = urlparse(original)
        path = parsed.path or "/"
        if parsed.query:
            path = f"{path}?{parsed.query}"
        url = f"http://127.0.0.1:{self.port}{path}"
        sent = {"X-Original-Url": original, "Host": parsed.netloc}
        if headers:
            sent.update(headers)
        return request(self.port, url, sent)

    def test_the_request_log_keeps_method_url_and_compared_headers_only(self):
        """#1959 R2 (6369870684): one JSON line per request, hit or miss: method, normalised URL, and only the
        compared headers (COMPARED_HEADERS). Cookies, dates, the proxy's own headers are never written."""
        log = Path(tempfile.mkdtemp()) / "requests.jsonl"
        self.server.request_log = log
        self.hiwave("https://example.test/search?b=2&a=1", {"Accept": "text/html", "Cookie": "c=" + SECRET,
                                                            "Sec-Fetch-Dest": "document", "If-None-Match": "x"})
        with self.assertRaises(urllib.error.HTTPError):
            self.hiwave("https://example.test/missing.png", {"Accept": "image/webp"})
        lines = [json.loads(l) for l in log.read_text().splitlines()]
        self.assertEqual([(l["method"], l["url"]) for l in lines],
                         [("GET", "https://example.test/search?a=1&b=2"), ("GET", "https://example.test/missing.png")])
        # urllib adds its own Accept-Encoding and User-Agent; both are compared headers, so they are kept.
        self.assertEqual({k: lines[0]["headers"].get(k) for k in ("accept", "sec-fetch-dest")},
                         {"accept": "text/html", "sec-fetch-dest": "document"})
        self.assertEqual(lines[1]["headers"]["accept"], "image/webp")
        self.assertEqual(set(lines[0]["headers"]) - set(COMPARED_HEADERS), set())
        self.assertNotIn("cookie", lines[0]["headers"])
        self.assertNotIn("if-none-match", lines[0]["headers"])
        self.assertNotIn(SECRET, log.read_text())
        self.assertNotIn("x-original-url", log.read_text())

    def post(self, original, body, headers):
        from urllib.parse import urlparse
        u = urlparse(original)
        req = urllib.request.Request("http://127.0.0.1:%d%s" % (self.port, u.path or "/"), data=body, method="POST",
                                     headers={"X-Original-Url": original, "Host": u.netloc, **headers})
        try:
            urllib.request.urlopen(req, timeout=5).read()
        except urllib.error.HTTPError:
            pass

    def test_the_request_log_hashes_bodies_with_the_multipart_boundary_normalised(self):
        """#1959 R2 (6370181499): a body-only change (same URL, same headers) shows as a different body_sha256;
        a multipart boundary, random per request, does not, in the body or in Content-Type."""
        log = Path(tempfile.mkdtemp()) / "requests.jsonl"
        self.server.request_log = log
        form = lambda b, v: (("--%s\r\nContent-Disposition: form-data; name=\"q\"\r\n\r\n%s\r\n--%s--\r\n" % (b, v, b)).encode(),
                             {"Content-Type": "multipart/form-data; boundary=" + b})
        self.post("https://example.test/f", *form("AaB03x", "one"))
        self.post("https://example.test/f", *form("ZZ99yy", "one"))
        self.post("https://example.test/f", *form("AaB03x", "two"))
        self.post("https://example.test/j", b'{"a":1}', {"Content-Type": "application/json"})
        self.post("https://example.test/j", b'{"a":2}', {"Content-Type": "application/json"})
        lines = [json.loads(l) for l in log.read_text().splitlines()]
        sha = [l["body_sha256"] for l in lines]
        self.assertEqual(sha[0], sha[1], "only the boundary differs")
        self.assertNotEqual(sha[0], sha[2], "the field value differs")
        self.assertNotEqual(sha[3], sha[4], "a body-only change")
        self.assertEqual(lines[0]["headers"]["content-type"], lines[1]["headers"]["content-type"])
        self.assertNotIn("one", log.read_text(), "bodies are hashed, never written")
        get = self.hiwave("https://example.test/")
        self.assertNotIn("body_sha256", json.loads(log.read_text().splitlines()[-1]))

    def test_a_chunked_request_body_is_hashed_too(self):
        """R2 nit: a body sent with Transfer-Encoding: chunked (no Content-Length) is read and hashed."""
        import http.client
        log = Path(tempfile.mkdtemp()) / "requests.jsonl"
        self.server.request_log = log
        sums = []
        for body in ([b'{"a":', b'1}'], [b'{"a":1}'], [b'{"a":2}']):
            conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
            conn.request("POST", "/j", body=iter(body), encode_chunked=True,
                         headers={"X-Original-Url": "https://example.test/j", "Host": "example.test",
                                  "Content-Type": "application/json", "Transfer-Encoding": "chunked"})
            conn.getresponse().read()
            conn.close()
            sums.append(json.loads(log.read_text().splitlines()[-1])["body_sha256"])
        import hashlib
        self.assertEqual(sums[0], hashlib.sha256(b'{"a":1}').hexdigest(), "the chunks, joined")
        self.assertEqual(sums[0], sums[1])
        self.assertNotEqual(sums[1], sums[2])

    def test_the_request_log_keeps_more_compared_headers_the_raw_url_and_other_header_names(self):
        """#1959 R2 should-fixes: sec-ch-* as a prefix; sec-gpc, dnt, cache-control, pragma, priority, rsc,
        next-router-*, next-url compared; other non-secret headers by name only; the raw URL beside the
        normalised one; secrets and the proxy's own headers neither by value nor by name."""
        log = Path(tempfile.mkdtemp()) / "requests.jsonl"
        self.server.request_log = log
        sent = {"Sec-CH-UA-Arch": "arm", "Sec-GPC": "1", "DNT": "1", "Cache-Control": "no-cache", "Pragma": "no-cache",
                "Priority": "u=1", "RSC": "1", "Next-Router-State-Tree": "t", "Next-Url": "/n", "X-Custom": "v1",
                "Cookie": "c=" + SECRET, "Authorization": "Bearer " + SECRET}
        self.hiwave("https://example.test/search?b=2&a=1", sent)
        line = json.loads(log.read_text().splitlines()[-1])
        self.assertEqual(line["url"], "https://example.test/search?a=1&b=2")
        self.assertEqual(line["raw_url"], "https://example.test/search?b=2&a=1")
        for name in ("sec-ch-ua-arch", "sec-gpc", "dnt", "cache-control", "pragma", "priority", "rsc",
                     "next-router-state-tree", "next-url"):
            self.assertIn(name, line["headers"], name)
        self.assertIn("x-custom", line["other_headers"])
        self.assertNotIn("v1", log.read_text())
        for name in ("cookie", "authorization", "x-original-url", "host"):
            self.assertNotIn(name, line["other_headers"] + list(line["headers"]), name)
        self.assertNotIn(SECRET, log.read_text())

    def test_headers_query_nth_and_miss_log(self):
        status, headers, body = self.hiwave("https://example.test/")
        self.assertEqual(status, 200)
        self.assertIn(b"app.js", body)
        self.assertEqual(headers["X-Replay"], "page")
        self.assertEqual(int(headers["Content-Length"]), len(body))
        self.assertNotIn("Transfer-Encoding", headers)

        status, _, body = self.hiwave("https://example.test/search?a=1&b=2")
        self.assertEqual(body, b"found")

        status, headers, body = self.hiwave("https://example.test/app.js")
        self.assertEqual(body, b"window.__replay=1;")
        self.assertEqual(headers["Set-Cookie"], "synthetic=1")

        self.assertEqual(self.hiwave("https://example.test/nth")[2], b"first")
        self.assertEqual(self.hiwave("https://example.test/nth")[2], b"second")
        self.assertEqual(self.hiwave("https://example.test/nth")[2], b"second")

        with self.assertRaises(urllib.error.HTTPError) as caught:
            self.hiwave("https://example.test/missing", {"Cookie": SECRET})
        self.assertEqual(caught.exception.code, 404)
        logged = self.miss.read_text(encoding="utf-8")
        self.assertIn("MISS GET https://example.test/missing", logged)
        self.assertNotIn(SECRET, logged)

    def test_a_generate_204_probe_is_answered_without_a_har_entry(self):
        # Connectivity probes carry a random query that never matches the HAR;
        # the server must answer 204 and log SHIM204 instead of MISS/404.
        status, headers, body = self.hiwave(
            "https://example.test/generate_204?g=1"
        )
        self.assertEqual(status, 204)
        self.assertEqual(body, b"")
        self.assertEqual(int(headers["Content-Length"]), 0)
        logged = self.miss.read_text(encoding="utf-8")
        self.assertIn("SHIM204 GET https://example.test/generate_204?g=1", logged)
        self.assertNotIn("MISS GET https://example.test/generate_204", logged)

    def test_time_scale_zero_skips_the_recorded_wait(self):
        self.server.time_scale = 0
        started = time.monotonic()
        body = self.hiwave("https://example.test/slow")[2]
        self.assertEqual(body, b"slow")
        self.assertLess(time.monotonic() - started, 0.05)

    def test_time_scale_honours_recorded_time(self):
        self.server.time_scale = 1
        started = time.monotonic()
        self.hiwave("https://example.test/slow")
        self.assertGreaterEqual(time.monotonic() - started, 0.06)

    def test_connect_serves_the_same_entry(self):
        if self.server.tls is None:
            self.skipTest("openssl certificate was not created")
        sock = socket.create_connection(("127.0.0.1", self.port), timeout=5)
        sock.sendall(b"CONNECT example.test:443 HTTP/1.1\r\nHost: example.test:443\r\n\r\n")
        head = b""
        while b"\r\n\r\n" not in head:
            head += sock.recv(1024)
        self.assertIn(b"200", head.split(b"\r\n", 1)[0])
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        tls.check_hostname = False
        tls.verify_mode = ssl.CERT_NONE
        wrapped = tls.wrap_socket(sock, server_hostname="example.test")
        wrapped.sendall(b"GET /app.js HTTP/1.1\r\nHost: example.test\r\nConnection: close\r\n\r\n")
        data = b""
        while True:
            chunk = wrapped.recv(4096)
            if not chunk:
                break
            data += chunk
        self.assertIn(b"200", data.split(b"\r\n", 1)[0])
        self.assertIn(b"window.__replay=1;", data)
        wrapped.close()


class Base64EncodingTests(unittest.TestCase):
    """HAR bodies are stored decoded whether or not content.encoding is base64;
    Content-Encoding must not be forwarded either way (cd2c8077)."""

    def setUp(self):
        import base64

        plain = b"decoded-bytes"
        har = {
            "log": {
                "version": "1.2",
                "creator": {"name": "replay-test", "version": "0"},
                "entries": [
                    {
                        "startedDateTime": "2026-01-01T00:00:00.000Z",
                        "time": 0,
                        "request": {
                            "method": "GET",
                            "url": "https://example.test/bin",
                            "httpVersion": "HTTP/1.1",
                            "headers": [],
                            "queryString": [],
                            "cookies": [],
                            "headersSize": -1,
                            "bodySize": 0,
                        },
                        "response": {
                            "status": 200,
                            "statusText": "OK",
                            "httpVersion": "HTTP/1.1",
                            "headers": [
                                {"name": "Content-Type", "value": "application/octet-stream"},
                                {"name": "Content-Encoding", "value": "gzip"},
                                {"name": "X-Replay", "value": "b64"},
                            ],
                            "cookies": [],
                            "content": {
                                "mimeType": "application/octet-stream",
                                "encoding": "base64",
                                "text": base64.b64encode(plain).decode("ascii"),
                                "size": len(plain),
                            },
                            "redirectURL": "",
                            "headersSize": -1,
                            "bodySize": len(plain),
                        },
                        "cache": {},
                        "timings": {"send": 0, "wait": 0, "receive": 0},
                    }
                ],
            }
        }
        self.tmp = Path(tempfile.mkdtemp())
        self.har_path = self.tmp / "b64.har"
        self.har_path.write_text(json.dumps(har), encoding="utf-8")
        self.miss = self.tmp / "miss.log"
        self.server = serve(self.har_path, miss_log=self.miss, time_scale=0, tls=False)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.port = self.server.server_address[1]

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()

    def test_base64_bodies_drop_content_encoding_like_plain_ones(self):
        opener = urllib.request.Request(
            f"http://127.0.0.1:{self.port}/bin",
            headers={"X-Original-Url": "https://example.test/bin"},
            method="GET",
        )
        with urllib.request.urlopen(opener, timeout=5) as response:
            headers = dict(response.headers)
            body = response.read()
        self.assertEqual(body, b"decoded-bytes")
        self.assertEqual(headers.get("X-Replay"), "b64")
        # Case-insensitive: urllib may normalise the name.
        lowered = {k.lower(): v for k, v in headers.items()}
        self.assertNotIn("content-encoding", lowered)


class DiffTests(unittest.TestCase):
    def trace(self, **overrides):
        base = {
            "browser": "hiwave",
            "url": "https://example.test/",
            "ready_state": [
                {"state": "loading", "t_ms": 0},
                {"state": "interactive", "t_ms": 5},
                {"state": "complete", "t_ms": 9},
            ],
            "dcl_ms": 5,
            "load_ms": 9,
            "scripts": [
                {"url": "https://example.test/app.js?b=1&a=2", "order": 0, "event": "execute", "t_ms": 1},
                {"url": "inline#2", "order": 1, "event": "execute", "t_ms": 2},
            ],
            "console": [{"level": "error", "text": "synthetic-error", "t_ms": 3}],
            "mutations": [{"t_ms": 4, "type": "add", "nodes": 61, "target": "body"}],
            "max_js_stack": 4,
        }
        base.update(overrides)
        return base

    def test_ignores_timing_query_order_and_a_lone_load(self):
        left = self.trace()
        right = self.trace(
            browser="chrome",
            scripts=[
                {"url": "https://Example.TEST/app.js?a=2&b=1", "order": 0, "event": "execute", "t_ms": 40},
                {"url": "https://Example.TEST/app.js?a=2&b=1", "order": 0, "event": "load", "t_ms": 41},
                {"url": "inline#2", "order": 1, "event": "execute", "t_ms": 50},
            ],
            max_js_stack=6,
        )
        self.assertIsNone(first_divergence(left, right))

    def test_reports_the_first_script_error(self):
        right = self.trace(
            scripts=[
                {"url": "https://example.test/app.js?b=1&a=2", "order": 0, "event": "error", "t_ms": 1},
            ]
        )
        found = first_divergence(self.trace(), right)
        self.assertIn("scripts[0]", found)
        self.assertIn("execute", found)
        self.assertIn("error", found)

    def test_reports_a_mutation_after_scripts_agree(self):
        right = self.trace(mutations=[])
        found = first_divergence(self.trace(), right)
        self.assertIn("mutations[0]", found)

    def test_render_compares_paint_and_ignores_the_box_rect(self):
        painted = {
            "t_ms": 1,
            "when": "quiet",
            "display_list_items_in_main": 4,
            "main": {
                "tag": "main",
                "id": "main-content",
                "class": "",
                "custom_element": "uncustomized",
                "hidden": False,
                "shadow": None,
                "style": {"display": "block", "visibility": "visible", "opacity": 1, "content-visibility": "visible", "position": "static", "height": "10px", "overflow": "visible"},
                "box": {"x": 0, "y": 0, "width": 10, "height": 10},
                "in_display_list": True,
                "skip": None,
                "children": [{
                    "tag": "shreddit-post",
                    "id": "",
                    "class": "post",
                    "custom_element": "defined",
                    "hidden": False,
                    "shadow": None,
                    "style": {"display": "block", "visibility": "visible", "opacity": 1, "content-visibility": "visible", "position": "static", "height": "10px", "overflow": "visible"},
                    "box": {"x": 1, "y": 2, "width": 3, "height": 4},
                    "in_display_list": True,
                    "skip": None,
                    "children": [],
                }],
            },
        }
        other = json.loads(json.dumps(painted))
        other["main"]["children"][0]["custom_element"] = "custom"
        other["main"]["children"][0]["box"] = {"x": 9, "y": 9, "width": 9, "height": 9}
        other["t_ms"] = 99
        self.assertIsNone(first_divergence(self.trace(render=painted), self.trace(render=other)))
        hidden = json.loads(json.dumps(painted))
        hidden["main"]["children"][0]["in_display_list"] = False
        hidden["main"]["children"][0]["skip"] = "display:none"
        hidden["main"]["children"][0]["style"]["display"] = "none"
        found = first_divergence(self.trace(render=painted), self.trace(render=hidden))
        self.assertIn("render.main.children[0].display", found)

    def test_reports_a_wildly_different_stack_last(self):
        right = self.trace(max_js_stack=400)
        found = first_divergence(self.trace(), right)
        self.assertIn("max_js_stack", found)

    def test_cli_names_chrome_and_hiwave(self):
        with tempfile.TemporaryDirectory() as tmp:
            chrome = Path(tmp) / "chrome.json"
            hiwave = Path(tmp) / "hiwave.json"
            chrome.write_text(json.dumps(self.trace(browser="chrome", mutations=[])), encoding="utf-8")
            hiwave.write_text(json.dumps(self.trace()), encoding="utf-8")
            result = subprocess.run(
                [
                    sys.executable,
                    str(HERE / "diff_trace.py"),
                    "--chrome",
                    str(chrome),
                    "--hiwave",
                    str(hiwave),
                ],
                check=False,
                capture_output=True,
                text=True,
            )
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("chrome:", result.stdout)
        self.assertIn("hiwave:", result.stdout)
        self.assertNotIn("secret-cookie-value", result.stdout)


def _har_entry(url, body, time_ms=0):
    return {
        "time": time_ms,
        "request": {"method": "GET", "url": url, "headers": []},
        "response": {
            "status": 200,
            "statusText": "OK",
            "headers": [{"name": "Content-Type", "value": "application/javascript"}],
            "content": {"mimeType": "application/javascript", "text": body},
        },
    }


def _sml(chunk_id):
    return f'SML.dm("{chunk_id}",[],()=>{{}});'


class RscTests(unittest.TestCase):
    """Next.js RSC fetches share a key once `_rsc` is valueless; the live request's headers pick."""

    DOC = "https://example.test/news/a.html"
    HTML = "<!doctype html><title>doc</title>"
    PREFETCH = "P" * 40
    FULL = "F" * 4000

    SEGMENT = {"RSC": "1", "Next-Router-Segment-Prefetch": "/_tree"}

    def setUp(self):
        self.server = None
        # As recorded: the document, then the prefetch, then the full payload.
        self.start([
            _har_entry(self.DOC, self.HTML),
            _har_entry(self.DOC + "?_rsc=p1", self.PREFETCH),
            _har_entry(self.DOC + "?_rsc=f2", self.FULL),
        ])

    def start(self, entries):
        self.tearDown()
        har = Path(tempfile.mkdtemp()) / "rsc.har"
        har.write_text(json.dumps({"log": {"entries": entries}}), encoding="utf-8")
        self.miss = har.parent / "miss.log"
        self.server = serve(har, time_scale=0, tls=False, miss_log=self.miss)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.port = self.server.server_address[1]

    def tearDown(self):
        if self.server is not None:
            self.server.shutdown()
            self.server.server_close()
            self.server = None

    def get(self, original, headers=None):
        from urllib.parse import urlparse
        parsed = urlparse(original)
        path = parsed.path + (f"?{parsed.query}" if parsed.query else "")
        sent = {"X-Original-Url": original, "Host": parsed.netloc}
        sent.update(headers or {})
        return request(self.port, f"http://127.0.0.1:{self.port}{path}", sent)[2].decode()

    def test_a_reload_after_an_rsc_fetch_still_gets_the_document(self):
        self.assertEqual(self.get(self.DOC), self.HTML)
        self.assertNotEqual(self.get(self.DOC + "?_rsc=zz", {"RSC": "1"}), self.HTML)
        self.assertEqual(self.get(self.DOC), self.HTML)

    def test_a_navigation_fetch_issued_first_gets_the_full_payload(self):
        self.assertEqual(self.get(self.DOC + "?_rsc=n1", {"RSC": "1"}), self.FULL)
        self.assertEqual(self.get(self.DOC + "?_rsc=p9", {"RSC": "1", "Next-Router-Prefetch": "1"}), self.PREFETCH)

    def test_a_prefetch_then_a_navigation_get_their_own_payloads(self):
        self.assertEqual(self.get(self.DOC + "?_rsc=p9", {"RSC": "1", "Next-Router-Prefetch": "1"}), self.PREFETCH)
        self.assertEqual(self.get(self.DOC + "?_rsc=n1", {"RSC": "1"}), self.FULL)

    def test_a_size_pick_is_not_written_to_the_miss_log(self):
        # scripts/realsite_har.py counts every miss-log line as a miss; a pick is not one.
        self.assertEqual(self.get(self.DOC + "?_rsc=n1", {"RSC": "1"}), self.FULL)
        self.assertEqual(self.miss.read_text(encoding="utf-8") if self.miss.exists() else "", "")

    def test_segment_prefetches_in_recorded_order_get_their_own_entries(self):
        # Segment prefetches of one URL differ only in a header the recording may not keep, so
        # recorded order decides, not size.
        self.start([_har_entry(self.DOC + "?_rsc=s1", "S" * 10), _har_entry(self.DOC + "?_rsc=s2", "T" * 90)])
        self.assertEqual(self.get(self.DOC + "?_rsc=x", self.SEGMENT), "S" * 10)
        self.assertEqual(self.get(self.DOC + "?_rsc=y", self.SEGMENT), "T" * 90)

    def test_equal_sizes_fall_back_to_recorded_order(self):
        self.start([_har_entry(self.DOC + "?_rsc=a", "A" * 50), _har_entry(self.DOC + "?_rsc=b", "B" * 50)])
        self.assertEqual(self.get(self.DOC + "?_rsc=x", {"RSC": "1"}), "A" * 50)
        self.assertEqual(self.get(self.DOC + "?_rsc=y", {"RSC": "1"}), "B" * 50)

    def test_three_segment_entries_are_all_served(self):
        bodies = ["1" * 30, "2" * 10, "3" * 20]
        self.start([_har_entry(self.DOC + f"?_rsc={i}", body) for i, body in enumerate(bodies)])
        self.assertEqual([self.get(self.DOC + f"?_rsc=q{i}", self.SEGMENT) for i in range(3)], bodies)

    def test_without_next_headers_the_recorded_order_decides(self):
        self.assertEqual(self.get(self.DOC + "?_rsc=a"), self.PREFETCH)
        self.assertEqual(self.get(self.DOC + "?_rsc=b"), self.FULL)


class ConcatTests(unittest.TestCase):
    def archive(self, entries):
        return HarArchive({"log": {"entries": entries}})

    def test_splits_recorded_registrations_into_the_requested_order(self):
        # Two recorded concat responses. A later request asks for a different
        # mix and order. The bodies are SML.dm registrations split on the
        # marker Reddit inserts between chunks.
        recorded = self.archive([
            _har_entry(
                "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=aaa,bbb",
                _sml("aaa") + "\n/* @sml-chunk */\n" + _sml("bbb"),
            ),
            _har_entry(
                "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=ccc",
                _sml("ccc"),
            ),
        ])
        entry, notes = recorded.take(
            "GET",
            "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=ccc,aaa",
        )
        text = entry["response"]["content"]["text"]
        self.assertLess(text.index('SML.dm("ccc"'), text.index('SML.dm("aaa"'))
        self.assertNotIn('SML.dm("bbb"', text)
        self.assertEqual(notes, ["CONCAT split chunks=2"])
        self.assertNotIn(SECRET, "\n".join(notes))

    def test_cover_uses_the_smallest_set_when_the_body_will_not_split(self):
        # No module-factory boundary: each recorded body stays whole.
        recorded = self.archive([
            _har_entry(
                "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=aaa,bbb",
                "whole-ab",
            ),
            _har_entry(
                "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=aaa",
                "only-a",
            ),
            _har_entry(
                "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=bbb",
                "only-b",
            ),
        ])
        entry, notes = recorded.take(
            "GET",
            "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=bbb,aaa",
        )
        self.assertEqual(entry["response"]["content"]["text"], "whole-ab")
        self.assertEqual(notes, ["CONCAT cover bodies=1"])

    def test_assembled_time_is_the_max_source_time(self):
        recorded = self.archive([
            _har_entry(
                "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=aaa",
                _sml("aaa"),
                time_ms=100,
            ),
            _har_entry(
                "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=bbb",
                _sml("bbb"),
                time_ms=4000,
            ),
        ])
        entry, _notes = recorded.take(
            "GET",
            "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=aaa,bbb",
        )
        self.assertEqual(entry["time"], 4000)

    def test_logs_a_chunk_the_har_does_not_have(self):
        recorded = self.archive([
            _har_entry(
                "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=aaa",
                _sml("aaa"),
            ),
        ])
        entry, notes = recorded.take(
            "GET",
            "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=aaa,zzz",
        )
        self.assertIn('SML.dm("aaa"', entry["response"]["content"]["text"])
        self.assertIn("CONCAT cover bodies=1", notes)
        self.assertIn("CONCAT missing zzz", notes)
        self.assertNotIn(SECRET, "\n".join(notes))

    def test_an_exact_concat_url_stays_on_the_recorded_body(self):
        recorded = self.archive([
            _har_entry(
                "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=aaa,bbb",
                "recorded-as-is",
            ),
        ])
        entry, notes = recorded.take(
            "GET",
            "https://www.redditstatic.com/js/concat?prefix=en-US/&chunks=aaa,bbb",
        )
        self.assertEqual(entry["response"]["content"]["text"], "recorded-as-is")
        self.assertEqual(notes, [])


class ChromeHelperTests(unittest.TestCase):
    def test_node_self_test(self):
        result = subprocess.run(
            ["node", str(HERE / "chrome_trace.mjs"), "--self-test"],
            check=False,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("ok", result.stdout)

    def test_what_counts_as_leaving_the_machine(self):
        result = stay_offline_check()
        self.assertEqual(result.returncode, 0, result.stderr)


def stay_offline_check(*args):
    script = HERE.parent / "parity_oracle" / "stay_offline_check.mjs"
    env = {**os.environ, "CHROME_PATH": "/usr/bin/google-chrome-stable"}
    return subprocess.run(["node", str(script), *args], check=False, capture_output=True, text=True, timeout=60, env=env)


@unittest.skipUnless(os.path.exists("/usr/bin/google-chrome-stable"), "chrome not installed")
class ChromeReplayTests(unittest.TestCase):
    def test_a_replayed_page_that_opens_webrtc_stays_offline(self):
        result = stay_offline_check("--browser")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_chrome_trace_of_the_synthetic_har(self):
        server = serve(HAR, time_scale=0, tls=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        port = server.server_address[1]
        try:
            with tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp) / "chrome.json"
                result = subprocess.run(
                    [
                        "node",
                        str(HERE / "chrome_trace.mjs"),
                        "--replay",
                        f"http://127.0.0.1:{port}",
                        "--url",
                        "https://example.test/",
                        "--out",
                        str(out),
                    ],
                    check=False,
                    capture_output=True,
                    text=True,
                    timeout=60,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                trace = json.loads(out.read_text(encoding="utf-8"))
        finally:
            server.shutdown()
            server.server_close()
        self.assertEqual(trace["browser"], "chrome")
        states = [item["state"] for item in trace["ready_state"]]
        self.assertEqual(states, ["loading", "interactive", "complete"])
        events = [(item["url"], item["event"]) for item in trace["scripts"]]
        self.assertEqual(
            events,
            [
                ("https://example.test/app.js", "execute"),
                ("https://example.test/app.js", "load"),
                ("inline#2", "execute"),
            ],
        )
        self.assertTrue(any("synthetic-error" in item["text"] for item in trace["console"]))
        self.assertTrue(any(item["type"] == "add" and item["target"] == "BODY" and item["nodes"] > 50 for item in trace["mutations"]))
        self.assertIsInstance(trace["parser"], list)
        self.assertIsNone(trace["render"]["main"])
        self.assertNotIn(SECRET, json.dumps(trace))


if __name__ == "__main__":
    unittest.main()
