#!/usr/bin/env python3
"""The real-window judges that read pictures: agree.judge (the picture belongs to the address), pictures.compare (what is
wrong beside Chrome's picture) and pictures.flashes. Planted damage must be named; the same picture must be silent.

The picture tests need Pillow and numpy and are skipped without them. Run: python3 scripts/tests/test_real_window_pictures.py
"""
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "real_window"))
import agree  # noqa: E402
import pictures  # noqa: E402
import tour  # noqa: E402

try:
    import numpy  # noqa: F401
    from PIL import Image, ImageDraw
except ImportError:
    Image = None


def rows(*r):
    return [{"t": t / 1000, "page": p, "addr": a} for t, p, a in r]


class Agreement(unittest.TestCase):
    OLD = rows((0, "alpha", "alpha"), (60, "alpha", "bravo"), (900, "alpha", "bravo"), (960, "bravo", "bravo"))

    def test_the_old_page_under_the_new_address_fails_and_is_said_plainly(self):
        out = agree.judge(self.OLD, typed=False)
        self.assertIs(out["ok"], False)
        self.assertEqual(out["says"], "for 900 ms the window showed the page ALPHA under the address of BRAVO")

    def test_a_typed_address_over_the_old_page_is_measured_not_failed(self):
        out = agree.judge(self.OLD, typed=True)
        self.assertIs(out["ok"], True)
        self.assertEqual(out["mismatch_ms"], 900)

    def test_the_limit_is_chromes_own_hold_plus_slack_and_nothing_where_chrome_holds_nothing(self):
        chrome = {"slow_css/go": 2079, "link/go": 0}
        self.assertEqual(agree.limit_for("slow_css/go", chrome), 2379)
        self.assertEqual((agree.limit_for("link/go", chrome), agree.limit_for("new", chrome)), (150, 150))

    def test_a_blank_page_is_neither_page(self):
        out = agree.judge(rows((0, "alpha", "alpha"), (60, "blank", "bravo"), (500, "bravo", "bravo")), typed=False)
        self.assertEqual((out["ok"], out["mismatch_ms"], out["blank_ms"]), (True, 0, 440))

    def test_an_address_that_could_not_be_read_is_not_a_pass(self):
        self.assertIsNone(agree.judge(rows((0, "alpha", ""), (60, "bravo", ""), (90, "bravo", "bravo")), typed=False)["ok"])
        self.assertIsNone(agree.judge([], typed=False)["ok"])

    def test_the_address_is_the_small_text_not_the_pages_own_name(self):
        line = {"t": "127.0.0.1:5000/bravo.html?to=http://127.0.0.1:5000/alpha.html", "x": 1, "y": 90, "w": 300, "h": 12}
        big = {"t": "alpha.html", "x": 1, "y": 10, "w": 300, "h": 80}
        self.assertEqual(agree.address_in([big, line]), "bravo")
        self.assertEqual(agree.address_in([{"t": "127.0.0.1:5/a|pha.html|", "x": 1, "y": 9, "w": 9, "h": 12}]), "alpha")


class NeverLive(unittest.TestCase):
    def test_an_app_that_ignores_the_recording_is_refused_before_it_starts(self):
        with tempfile.TemporaryDirectory() as d:
            for body, env in ((b"no hooks here", {"HIWAVE_REPLAY_PROXY": "http://127.0.0.1:1"}), (b"HIWAVE_REPLAY_PROXY", {})):
                binary = Path(d) / "hiwave"
                binary.write_bytes(body)
                app = agree.OfflineApp(binary, Path(d), Path(d) / "log", env)
                with self.assertRaises(SystemExit):
                    app.start()
                self.assertIsNone(app.proc)

    @unittest.skipUnless(sys.platform == "darwin", "sandbox-exec is macOS's")
    def test_a_finished_app_on_a_local_site_starts_and_reaches_this_machine_only(self):
        import socket
        here = socket.create_server(("127.0.0.1", 0))
        self.addCleanup(here.close)
        with tempfile.TemporaryDirectory() as d:
            app = Path(d) / "app"
            app.write_text("#!%s\nimport socket\nfor a in (('127.0.0.1', %d), ('192.0.2.1', 9)):\n    try:\n        "
                           "socket.create_connection(a, 3); print('reached', a[0], flush=True)\n    except OSError as e:\n        "
                           "print(type(e).__name__, a[0], flush=True)\n" % (sys.executable, here.getsockname()[1]))
            app.chmod(0o755)
            run = agree.OfflineApp(app, Path(d), Path(d) / "log", {"OFFLINE": "1"}).start()
            run.proc.wait(20)
            run.log.close()
            self.assertEqual((Path(d) / "log").read_text().splitlines(), ["reached 127.0.0.1", "PermissionError 192.0.2.1"])


@unittest.skipIf(Image is None, "Pillow or numpy is not installed")
class Compare(unittest.TestCase):
    W, H = 800, 600

    def page(self, dx=0, dy=0, text=True, photo=True, ink=(20, 20, 20), stretch=1.0, bar=(30, 90, 200)):
        """A page drawn here, with the words a reader would find on it."""
        img, words = Image.new("RGB", (self.W, self.H), "white"), []
        d = ImageDraw.Draw(img)
        d.rectangle((0, 0, self.W, 80), fill=bar)
        if photo:
            for i in range(0, 240, 8):
                d.rectangle((520 + dx, 200 + i + dy, 760 + dx, 204 + i + dy), fill=(i, 120, 255 - i))
        for n in range(8):
            line = "sentence number %s about gardens" % ("one two three four five six seven eight".split()[n])
            x, y, w = 40 + dx, 120 + 50 * n + dy, 7 * len(line) * stretch
            if text:
                for i, ch in enumerate(line):
                    if ch != " ":
                        d.rectangle((x + i * w / len(line), y, x + i * w / len(line) + 3, y + 12), fill=ink)
                words.append({"t": line, "x": x, "y": y, "w": w, "h": 13, "c": 1})
        return img, words

    def found(self, **damage):
        (o, ow), (c, cw) = self.page(**damage), self.page()
        r = pictures.compare(o, c, ow, cw)
        self.assertEqual(len(pictures.worse(r, None)), len([k for k in pictures.MARGIN if r[k] > pictures.MARGIN[k]]))
        return {k for k in pictures.MARGIN if r[k] > pictures.MARGIN[k]}, r

    def test_the_same_page_is_silent(self):
        self.assertEqual(self.found()[0], set())

    def test_a_page_of_another_size_fails_and_does_not_stop_the_run(self):
        """A cut-off page: 28 px missing at the right is one column of squares less, which numpy refused to compare."""
        img, words = self.page()
        for size in ((772, 600), (828, 640)):
            other = Image.new("RGB", size, "white")
            other.paste(img, (0, 0))
            r = pictures.compare(other, img, words, words)
            why = pictures.worse(r, {m: 100.0 for m in pictures.MARGIN})
            self.assertEqual(why, ["the page is %dx%d here and 800x600 in Chrome" % size], "no accepted number excuses it")
            with tempfile.TemporaryDirectory() as d:
                pictures.diff_picture(other, img, r["marks"], Path(d) / "diff.png")

    def test_each_kind_of_damage_is_named(self):
        for damage, kind in (({"dx": 40, "dy": 14}, "moved"), ({"text": False}, "missing"), ({"photo": False}, "empty"),
                             ({"ink": (225, 225, 225)}, "faint"), ({"stretch": 1.2}, "resized"), ({"bar": (200, 90, 30)}, "colour")):
            kinds, r = self.found(**damage)
            self.assertIn(kind, kinds, damage)
            self.assertIn(kind, r["says"], damage)

    def test_a_caret_is_standing_still_and_a_scroll_is_not(self):
        a, _ = self.page()
        caret, _ = self.page()
        ImageDraw.Draw(caret).rectangle((300, 300, 302, 316), fill=(0, 0, 0))
        self.assertTrue(pictures.same(a, caret))
        self.assertFalse(pictures.same(a, self.page(dy=20)[0]))

    def test_only_worse_than_accepted_fails(self):
        _, r = self.found(photo=False)
        self.assertEqual(pictures.worse(r, {k: r[k] for k in pictures.MARGIN}), [])


class Known(unittest.TestCase):
    def run_of(self, **v):
        return dict({m: 0.0 for m in pictures.MARGIN}, says={}, **{}) | v

    def test_learning_takes_the_worst_run_and_how_far_they_lie_apart(self):
        got = tour.learn([{"a/rest": self.run_of(missing=20.0)}, {"a/rest": self.run_of(missing=26.0)}])["a/rest"]
        self.assertEqual((got["accepted"]["missing"], got["spread"]["missing"]), (26.0, 6.0))

    def test_a_known_difference_passes_only_with_a_reason_and_an_owner_and_a_new_one_fails(self):
        known = {"accepted": self.run_of(missing=26.0), "spread": {"missing": 6.0}}
        known["accepted"].pop("says")
        self.assertTrue(tour.verdict("a/rest", self.run_of(missing=26.0), known))
        known.update(why="the picture is not drawn", owner="site defects")
        self.assertEqual(tour.verdict("a/rest", self.run_of(missing=30.0), known), [])
        self.assertTrue(tour.verdict("a/rest", self.run_of(missing=45.0), known))
        self.assertTrue(tour.verdict("a/rest", self.run_of(missing=26.0, empty=20.0), known))

    def test_an_app_that_never_showed_a_page_fails_every_step(self):
        with tempfile.TemporaryDirectory() as d:
            ours, chrome = Path(d) / "ours", Path(d) / "chrome"
            ours.mkdir()
            chrome.mkdir()
            (chrome / "tour.json").write_text('{"mail/rest": {"done": true, "picture": "x.png", "words": []}}')
            self.assertEqual(tour.measure(ours, chrome, ["mail"]), {"mail/rest": None})
            self.assertTrue(tour.verdict("mail/rest", None, None))

    def test_a_step_ours_cannot_do_fails_until_it_is_known(self):
        self.assertTrue(tour.verdict("a/menu", None, None))
        self.assertEqual(tour.verdict("a/menu", None, {"done": False, "why": "no zoom", "owner": "zoom"}), [])


    def test_what_the_older_app_shows_too_is_not_new_and_anything_worse_still_fails(self):
        at = lambda **v: {m: 0.0 for m in pictures.MARGIN} | {"says": {}, "dead": False} | v
        known = tour.with_old({"a/rest": {"accepted": {"missing": 2.0}}}, {"a/rest": at(moved=30.0), "a/typed": None})
        self.assertEqual(tour.verdict("a/rest", at(moved=31.0, missing=2.0), known["a/rest"]), [])
        self.assertTrue(tour.verdict("a/rest", at(moved=60.0), known["a/rest"]))
        self.assertTrue(tour.verdict("a/rest", at(faint=50.0), known["a/rest"]))
        self.assertEqual(tour.verdict("a/typed", None, known["a/typed"]), [])
        self.assertTrue(tour.verdict("a/typed", None, None))


class Flash(unittest.TestCase):
    def test_a_step_that_changes_only_chromes_page_is_named(self):
        """Typing on google.com: "weather" showed in Chrome, nothing in ours, and one missing word is under the margin."""
        import tour
        from PIL import Image, ImageDraw
        before = Image.new("RGB", (400, 300), (255, 255, 255))
        after = before.copy()
        ImageDraw.Draw(after).rectangle((50, 50, 90, 60), fill=(0, 0, 0))
        self.assertTrue(tour.nothing_happened((before, before), (before, after)))
        self.assertFalse(tour.nothing_happened((before, after), (before, after)))
        self.assertFalse(tour.nothing_happened((before, before), (before, before)), "Chrome did nothing either")
        now = {m: 0.0 for m in pictures.MARGIN} | {"says": {}, "dead": True}
        self.assertIn("nothing happened", tour.verdict("google/typed", now, None)[0])
        self.assertEqual(tour.verdict("google/typed", now, {"dead": True, "why": "autofocus", "owner": "x"}), [])
        self.assertIn("no owner", tour.verdict("google/typed", now, {"dead": True})[0])

    def test_a_long_turn_and_the_end_of_loading_are_read_from_our_log(self):
        import tour
        line = "WARN rustkit_engine::wgate: Content thread hold entry=load ms=%d build_ms=14458.5"
        self.assertTrue(tour.HOLD.search(line % 28620))
        self.assertTrue(tour.HOLD.search(line % 50))
        self.assertFalse(tour.HOLD.search(line % 12))
        self.assertTrue(tour.LOADED.search("rustkit_core: Navigation finished navigation_id=NavigationId(2) elapsed_ms=28620"))

    def test_a_blank_between_two_drawn_pictures_is_a_flash_and_a_page_that_ends_empty_is_not(self):
        self.assertEqual(pictures.flashes([0.4, 0.45, 0.99, 0.42, 0.4]), [2])
        self.assertEqual(pictures.flashes([0.4, 0.6, 0.8, 0.95, 0.97]), [])
        self.assertEqual(pictures.flashes([0.4, 0.45, 0.93, 0.42, 0.4]), [], "an empty section between its two border lines")


if __name__ == "__main__":
    unittest.main()
