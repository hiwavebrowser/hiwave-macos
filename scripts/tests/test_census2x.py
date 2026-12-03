"""
test_census2x.py: the Census2x page set and run.py's census2x result (docs/design/CENSUS2X_BENCH.md).

What it holds:
- The same seed gives the same bytes: two generations of the page set (node, generate.js) have the
  same page-set sha and the same file shas. The output is not committed, so this is what makes a
  page-set sha in a result mean the same pages everywhere.
- The 2x pages carry the census targets: 1,550 inline svg, 512 <use>, 31,614 elements.
- Load mode and script mode hold the same content: the load page's markup, parsed back, is the
  generator's node list (tag, parent and attributes, node by node), and the script page carries the
  same checks, which its own gen phase must meet in the browser.
- The result's flat summary block: its contract keys, the score (100 x geomean of Chrome / ours over
  the 2x pages ok in both), broken pages left out and listed, NOISY and SUPERLINEAR flags, HANG from
  a lost run, and --chrome-ref refusing another page set.

Run as `python3 scripts/tests/test_census2x.py`. CI's script-guards job runs every
scripts/tests/test_*.py (it sets up node, which the generator needs).
"""

import html.parser
import importlib.util
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
PAGES = ROOT / "tests" / "stress" / "census2x"
STRESS = ROOT / "tools" / "stress"
NODE = shutil.which("node") or "/opt/homebrew/bin/node"


def load_c2x():
    if str(STRESS) not in sys.path:
        sys.path.insert(0, str(STRESS))
    spec = importlib.util.spec_from_file_location("census2x_under_test", STRESS / "census2x.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def generate(out):
    r = subprocess.run([NODE, str(PAGES / "generate.js"), "--out", str(out)], capture_output=True, text=True, timeout=300)
    if r.returncode != 0:
        raise AssertionError("generate.js failed: %s" % r.stderr[-800:])
    return json.loads((out / "manifest.json").read_text())


def node_list(page, n):
    """The generator's nodes for a page, from node."""
    t = json.loads((PAGES / "targets.json").read_text())
    depth = t["fixed"]["depth"]["census_max"] * t["factor"] if t["fixed"]["depth"]["census_max"] \
        else t["fixed"]["depth"]["placeholder"]
    cfg = {"page": page, "seed": str(t["seed"]), "n": n, "depth": depth, "classes": t["zipf_classes"],
           "cols": t["fixed"]["grid_columns"]["value"]}
    js = "var g=require(%s);process.stdout.write(JSON.stringify(g.generate(%s).nodes));" % (
        json.dumps(str(PAGES / "gen.js")), json.dumps(cfg))
    r = subprocess.run([NODE, "-e", js], capture_output=True, text=True, timeout=120)
    if r.returncode != 0:
        raise AssertionError(r.stderr[-800:])
    return json.loads(r.stdout)


class Tree(html.parser.HTMLParser):
    """The elements under #c2x-root, as [parent index, tag, attrs] in document order."""

    VOID = {"path", "use"}

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.nodes, self.stack, self.inside = [], [], False

    def handle_starttag(self, tag, attrs):
        if not self.inside:
            if ("id", "c2x-root") in attrs:
                self.inside, self.stack = True, [-1]
            return
        self.nodes.append([self.stack[-1], tag, [x for kv in attrs for x in kv]])
        self.stack.append(len(self.nodes) - 1)

    def handle_startendtag(self, tag, attrs):
        if self.inside:
            self.nodes.append([self.stack[-1], tag, [x for kv in attrs for x in kv]])

    def handle_endtag(self, tag):
        if not self.inside:
            return
        if len(self.stack) == 1:
            self.inside = False
            return
        self.stack.pop()


class SameSeedSameBytes(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = pathlib.Path(tempfile.mkdtemp())
        cls.a = generate(cls.tmp / "a")
        cls.b = generate(cls.tmp / "b")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def test_two_generations_are_identical(self):
        self.assertEqual(self.a["page_set"], self.b["page_set"])
        self.assertEqual(self.a["files"], self.b["files"])
        for f in self.a["files"]:
            self.assertEqual((self.tmp / "a" / f).read_bytes(), (self.tmp / "b" / f).read_bytes(), f)

    def test_the_2x_pages_carry_the_census_targets(self):
        by = {p["file"]: p for p in self.a["pages"]}
        for mode in ("load", "script"):
            self.assertEqual(by["svg-inline-%s-2x.html" % mode]["svg"], 1550)
            self.assertEqual(by["svg-use-%s-2x.html" % mode]["use"], 512)
            self.assertEqual(by["elements-%s-2x.html" % mode]["elements"], 31614)

    def test_every_page_mode_and_scale_is_there(self):
        names = {p["file"] for p in self.a["pages"]}
        for page in ("svg-inline", "svg-use", "elements"):
            for mode in ("load", "script"):
                for scale in ("0.5", "1", "2", "4"):
                    self.assertIn("%s-%s-%sx.html" % (page, mode, scale), names)

    def test_load_markup_parses_back_to_the_generators_nodes(self):
        for page, n in (("svg-inline", 775), ("svg-use", 256), ("elements", 15807)):
            want = [[x[0], x[1], x[2]] for x in node_list(page, n)]
            tree = Tree()
            tree.feed((self.tmp / "a" / ("%s-load-1x.html" % page)).read_text())
            self.assertEqual(len(tree.nodes), len(want), page)
            # html.parser lower-cases tag names (viewBox stays in the attribute list as written)
            got = [[p, t, [a.lower() if i % 2 == 0 else a for i, a in enumerate(at)]] for p, t, at in tree.nodes]
            want = [[p, t.lower(), [a.lower() if i % 2 == 0 else a for i, a in enumerate(at)]] for p, t, at in want]
            self.assertEqual(got, want, page)

    def test_script_and_load_pages_carry_the_same_checks(self):
        for page in ("svg-inline", "svg-use", "elements"):
            cfgs = []
            for mode in ("load", "script"):
                text = (self.tmp / "a" / ("%s-%s-2x.html" % (page, mode))).read_text()
                start = text.index("C2X.config(") + len("C2X.config(")
                cfgs.append(json.loads(text[start:text.index(");</script>", start)]))
            self.assertEqual(cfgs[0]["checks"], cfgs[1]["checks"], page)
            self.assertEqual(cfgs[0]["n"], cfgs[1]["n"], page)


def record(total, phases=None, status="ok", flags=(), n=1550):
    return {"status": status, "total_ms": total if status == "ok" else None, "n": n, "flags": list(flags),
            "phases": phases or [{"name": "layout", "ms": total, "status": status}],
            "breaks": [] if status == "ok" else [{"kind": status, "phase": "layout", "detail": "sentinel"}]}


def progress(runs, span_ms=10.0, cost=1.5):
    """Posts as the page makes them: the clock check's calibration right before the span (an empty
    span whose server gap is what a pair of posts costs), the posts around the span (server gap =
    span + cost), then the run's record."""
    out = []
    for k, rec in runs.items():
        base = 1000.0 * k
        out.append({"event": "c2x-edge", "run": k, "span": "cal.layout", "edge": "start", "t_ms": base})
        out.append({"event": "c2x-edge", "run": k, "span": "cal.layout", "edge": "end", "ms": 0.0, "t_ms": base + cost})
        out.append({"event": "c2x-edge", "run": k, "span": "layout", "edge": "start", "t_ms": base + 11})
        out.append({"event": "c2x-edge", "run": k, "span": "layout", "edge": "end", "ms": span_ms,
                    "t_ms": base + 11 + span_ms + cost})
        if rec is not None:
            out.append({"event": "c2x-run", "run": k, "record": rec, "pt": 110.0, "t_ms": 1000.0 * k + 20})
    return out


META = {"engine": "hiwave-headless", "label": "t", "build": "b" * 40, "page_set": "p" * 64, "mode": "quick",
        "machine": "arm64, 1 cpus", "started": "2026-12-03T00:00:00+00:00"}


class Summary(unittest.TestCase):
    def setUp(self):
        self.c2x = load_c2x()
        self.files = ["svg-inline-load-1x", "svg-inline-load-2x", "elements-load-2x"]

    def build(self, runs, lost=None, ref=None):
        return self.c2x.build_result(self.files, 3, progress(runs), lost or {}, dict(META), ref, "chrome.json")

    def test_contract_keys_come_first_and_score_is_a_geomean(self):
        runs = {0: record(50), 1: record(40), 2: record(42),
                3: record(200), 4: record(100), 5: record(100),
                6: record(900), 7: record(400), 8: record(400)}
        ref = {"engine": "chrome", "totals": {"svg-inline-load-2x": 25.0, "elements-load-2x": 400.0}, "status": {}}
        s, d = self.build(runs, ref=ref)
        for key in ("score", "score_basis", "totals", "cold", "status", "broken", "flags", "engine", "label", "build",
                    "page_set", "mode", "machine", "started"):
            self.assertIn(key, s)
        self.assertEqual(s["totals"]["svg-inline-load-2x"], 100)   # median of iterations 2..3
        self.assertEqual(s["cold"]["svg-inline-load-2x"], 200)
        # Chrome/ours: 0.25 and 1.0 -> geomean 0.5 -> 50
        self.assertEqual(s["score"], 50.0)
        self.assertEqual(s["broken"], [])
        # 2x / 1x = 100 / 41 > 2.2
        self.assertTrue(any(f.startswith("SUPERLINEAR") for f in s["flags"]["svg-inline-load-2x"]))

    def test_a_break_is_left_out_of_the_score_and_listed(self):
        runs = {0: record(40), 1: record(40), 2: record(40),
                3: record(80), 4: record(None, status="BREAK"), 5: record(80),
                6: record(400), 7: record(400), 8: record(400)}
        ref = {"engine": "chrome", "totals": {"svg-inline-load-2x": 25.0, "elements-load-2x": 400.0}, "status": {}}
        s, _ = self.build(runs, ref=ref)
        self.assertEqual(s["status"]["svg-inline-load-2x"], "BREAK")
        self.assertIsNone(s["totals"]["svg-inline-load-2x"])
        self.assertEqual(s["broken"], ["svg-inline-load-2x"])
        self.assertEqual(s["score"], 100.0)  # elements alone: 400 / 400

    def test_a_lost_run_is_a_hang_in_its_phase(self):
        runs = {0: record(40), 1: record(40), 2: record(40), 3: record(80), 4: None, 5: None,
                6: record(400), 7: record(400), 8: record(400)}
        lost = {4: {"kind": "HANG", "phase": "layout", "detail": "HANG in layout"}}
        s, d = self.build(runs, lost=lost)
        self.assertEqual(s["status"]["svg-inline-load-2x"], "HANG")
        self.assertIn("svg-inline-load-2x", s["broken"])
        self.assertIsNone(s["score"])  # no --chrome-ref

    def test_noisy_spread(self):
        runs = {0: record(40), 1: record(40), 2: record(40), 3: record(80), 4: record(70), 5: record(90),
                6: record(400), 7: record(400), 8: record(401)}
        s, _ = self.build(runs)
        self.assertIn("NOISY", s["flags"]["svg-inline-load-2x"])
        self.assertNotIn("elements-load-2x", s["flags"])

    def test_clock_suspect_voids_the_score(self):
        runs = {k: record(40) for k in range(9)}
        ref = {"engine": "chrome", "totals": {"svg-inline-load-2x": 40.0, "elements-load-2x": 40.0}, "status": {}}
        s, _ = self.c2x.build_result(self.files, 3, progress(runs), {}, dict(META), ref, "chrome.json")
        self.assertEqual(s["score"], 100.0)
        self.assertIsNone(s["score_void"])
        posts = progress(runs)
        posts[3]["ms"] = 13.0  # the page read 13 ms over a span the server saw take 10: over 2 ms off
        s, d = self.c2x.build_result(self.files, 3, posts, {}, dict(META), ref, "chrome.json")
        self.assertEqual(s["status"]["svg-inline-load-1x"], "CLOCK SUSPECT")
        self.assertIsNone(s["score"])
        self.assertIn("svg-inline-load-1x", s["score_void"])

    def test_post_cost_is_the_mean_of_before_and_after(self):
        # attach fills the document: a pair of posts cost 1 ms before it and 5 ms after it. The span's
        # own posts cost the mean (start post as before, end post as after): 3 ms over 30 ms of work.
        events = [{"event": "c2x-edge", "span": "cal.attach", "edge": "start", "t_ms": 0.0},
                  {"event": "c2x-edge", "span": "cal.attach", "edge": "end", "ms": 0.0, "t_ms": 1.0},
                  {"event": "c2x-edge", "span": "attach", "edge": "start", "t_ms": 2.0},
                  {"event": "c2x-edge", "span": "attach", "edge": "end", "ms": 30.0, "t_ms": 35.0},
                  {"event": "c2x-edge", "span": "cal2.attach", "edge": "start", "t_ms": 36.0},
                  {"event": "c2x-edge", "span": "cal2.attach", "edge": "end", "ms": 0.0, "t_ms": 41.0}]
        c = self.c2x.clock_check(events)
        self.assertEqual(c["spans"], 1)
        self.assertEqual(c["worst"]["harness_ms"], 30.0)
        self.assertEqual(c["suspect"], [])

    def test_a_post_sent_twice_counts_once(self):
        # The POST arrived but the page saw it fail; the GET fallback sent it again 9 ms later. The
        # span began after the second copy returned, so the start keeps the last copy.
        e = lambda **k: dict(event="c2x-edge", copy="a", **k)
        events = [e(span="cal.style", edge="start", seq=0, t_ms=0.0),
                  e(span="cal.style", edge="end", seq=1, ms=0.0, t_ms=1.0),
                  e(span="style", edge="start", seq=2, t_ms=2.0),
                  e(span="style", edge="start", seq=2, fallback="status 0", t_ms=11.0),
                  e(span="style", edge="end", seq=3, ms=20.0, t_ms=32.0),
                  e(span="cal2.style", edge="start", seq=4, t_ms=33.0),
                  e(span="cal2.style", edge="end", seq=5, ms=0.0, t_ms=34.0)]
        c = self.c2x.clock_check(events)
        self.assertEqual(c["suspect"], [])
        self.assertEqual(c["fallbacks"], ["style:start status 0"])

    def test_clock_within_the_floor_passes(self):
        runs = {k: record(40) for k in range(9)}
        posts = progress(runs)
        posts[3]["ms"] = 11.5  # 1.5 ms off a 10 ms span: inside the 2 ms floor
        s, _ = self.c2x.build_result(self.files, 3, posts, {}, dict(META))
        self.assertEqual(s["status"]["svg-inline-load-1x"], "ok")

    def test_chrome_ref_from_another_page_set_is_refused(self):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, True)
        ref = tmp / "chrome.json"
        ref.write_text(json.dumps({"summary": {"engine": "chrome", "page_set": "q" * 64, "totals": {}}}))
        with self.assertRaises(self.c2x.RefusedRef):
            self.c2x.load_chrome_ref(ref, "p" * 64)
        ref.write_text(json.dumps({"summary": {"engine": "chrome", "page_set": "p" * 64, "totals": {}}}))
        self.assertEqual(self.c2x.load_chrome_ref(ref, "p" * 64)["engine"], "chrome")


class LaunchPlan(unittest.TestCase):
    """census2x.Launches: HiWave allows a page 500 script requests (frames share them), so one
    engine launch takes a few runs; a hang goes on from the next run; a broken script page is
    retried at half its size, one launch each."""

    def setUp(self):
        self.c2x = load_c2x()

    def rec_posts(self, run, status="ok", n=1550, edge_only=False):
        posts = [{"event": "c2x-edge", "run": run, "span": "style", "edge": "start", "t_ms": 1.0}]
        if not edge_only:
            posts.append({"event": "c2x-run", "run": run, "record": {"status": status, "n": n}, "t_ms": 2.0})
        return posts

    def test_launches_split_a_page_file_and_stay_within_it(self):
        L = self.c2x.Launches(["a-load-1x", "b-script-2x"], 10, "full")
        ranges = [(L.current["a"], L.current["b"])] + [(q["a"], q["b"]) for q in L.queue]
        self.assertEqual(ranges, [(0, 3), (3, 6), (6, 9), (9, 10), (10, 13), (13, 16), (16, 19), (19, 20)])
        self.assertIn("from=0&to=3", L.path())

    def test_a_hang_is_named_and_the_launch_goes_on_from_the_next_run(self):
        L = self.c2x.Launches(["a-load-1x"], 3, "quick")
        progress = self.rec_posts(0) + self.rec_posts(1, edge_only=True)
        self.assertTrue(L.after("hung", progress))
        self.assertEqual(L.lost[1]["kind"], "HANG")
        self.assertEqual(L.lost[1]["phase"], "style")
        self.assertEqual((L.current["a"], L.current["b"]), (2, 3))
        self.assertFalse(L.after("ok", progress + self.rec_posts(2)))
        self.assertTrue(L.complete)

    def test_a_broken_script_page_is_retried_at_half_size(self):
        L = self.c2x.Launches(["s-script-2x"], 3, "quick")
        progress = self.rec_posts(0, status="BREAK", n=1550) + self.rec_posts(1, "BREAK") + self.rec_posts(2, "BREAK")
        self.assertTrue(L.after("ok", progress))
        self.assertEqual(L.current["n"], 775)
        self.assertIn("&n=775&retry_of=0", L.path())
        run = L.current["run"]
        self.assertTrue(L.after("ok", progress + self.rec_posts(run, "BREAK", n=775)))
        self.assertEqual(L.current["n"], 387)
        self.assertFalse(L.after("ok", progress + self.rec_posts(L.current["run"], "ok", n=387)))

    def test_a_page_that_keeps_hanging_is_left_and_the_next_page_runs(self):
        L = self.c2x.Launches(["a-load-1x", "b-load-1x"], 3, "quick")
        self.assertTrue(L.after("hung", self.rec_posts(0, edge_only=True)))       # run 0 lost; 1-2 next
        self.assertEqual((L.current["a"], L.current["b"]), (1, 3))
        self.assertTrue(L.after("hung", self.rec_posts(1, edge_only=True)))       # second loss: a is left
        self.assertEqual((L.current["a"], L.current["b"]), (3, 6))
        self.assertIn("a-load-1x", L.abandoned)
        self.assertFalse(L.after("ok", sum((self.rec_posts(r) for r in (3, 4, 5)), [])))
        self.assertTrue(L.complete)

    def test_load_pages_are_not_retried(self):
        L = self.c2x.Launches(["s-load-2x"], 3, "quick")
        progress = self.rec_posts(0, status="BREAK") + self.rec_posts(1, "BREAK") + self.rec_posts(2, "BREAK")
        self.assertFalse(L.after("ok", progress))


if __name__ == "__main__":
    unittest.main()
