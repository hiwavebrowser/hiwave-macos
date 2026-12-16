"""REPLAY-FIRST (#1934): a live-site mover is settled on offline replay before it is judged. Fakes stand in
for the live HAR capture and the replays (recheck.record_har, recheck.replay_capture), so no binary or
network is touched. Run by CI's script-guards job (python3 and pytest) and the gate's pscripts stage.
"""

import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "gate"))
import recheck  # noqa: E402
import rs_pair  # noqa: E402
import stages  # noqa: E402

MOVER = "%-12s within A 0.00%%  within B 0.00%%  across 3.10%% 3.20%% 3.10%% 3.00%%  failed: 0\n"
STILL = "%-12s within A 0.00%%  within B 0.00%%  across 0.00%% 0.00%% 0.00%% 0.00%%  failed: 0\n"


def fakes(frames=None, har=True, cut=None, status=None, misses=None):
    """record/replay fakes, keyed by a binary's name or its folder's (the A/B's arms are both called
    parity-capture): `frames` its replay frame hash, `cut` a settle cut, `status` replay.json's status,
    `misses` the requests its replay asked for that the HAR lacked."""
    calls = {"record": 0, "replay": 0}

    def key(binary, table):
        return next((k for k in (Path(binary).name, Path(binary).parent.name) if k in (table or {})), "")

    def record(binary, url, hdir, wt):
        calls["record"] += 1
        return (Path(hdir) / "rustkit.har.gz", "HAR recorded") if har else (None, "no HAR (blocked)")

    def replay(binary, h, out, wt, server):
        calls["replay"] += 1
        return {"frame": (frames or {}).get(key(binary, frames), "f00d"), "ppm": Path(out) / "rustkit.ppm",
                "cut": (cut or {}).get(key(binary, cut)), "status": (status or {}).get(key(binary, status), "ok"),
                "misses": set((misses or {}).get(key(binary, misses), ()))}
    return record, replay, calls


SAME_DOCS = lambda a, b: ""  # noqa: E731


def go(anchor=lambda ppm: True, docs=SAME_DOCS, **kw):
    record, replay, calls = fakes(**kw)
    kind, line = recheck.run("walmart", "https://example.test/", [("base", Path("base")), ("head", Path("head"))],
                             Path("/nonexistent/har"), Path("/nonexistent/out"), Path("/nonexistent/wt"), Path("server.py"),
                             record=record, replay=replay, anchor=anchor, docs=docs)
    return kind, line, calls


def test_four_identical_replays_are_a_live_variant():
    kind, line, calls = go()
    assert kind == recheck.LIVE_VARIANT and "byte-identical" in line
    assert calls == {"record": 2, "replay": 4}


def test_replays_that_differ_are_judged():
    kind, line, _ = go(frames={"base": "aaaa", "head": "bbbb"})
    assert kind == recheck.DIFFER and "frames differ" in line


def test_no_har_is_no_verdict_and_nothing_is_replayed():
    kind, line, calls = go(har=False)
    assert kind == recheck.NO_VERDICT and "no HAR" in line and calls["replay"] == 0


def test_a_cut_replay_is_no_verdict_even_with_equal_frames():
    kind, line, _ = go(cut={"base": "settle cut short at 100 virtual ms"})
    assert kind == recheck.NO_VERDICT and "NOT COMPARABLE" in line


def test_a_recheck_that_breaks_is_no_verdict():
    def record(*a):
        raise OSError("disk full")
    kind, line = recheck.run("walmart", "https://example.test/", [("base", Path("b")), ("head", Path("h"))], Path("/x"),
                             Path("/x"), Path("/x"), Path("s"), record=record)
    assert kind == recheck.NO_VERDICT and "OSError" in line


# ---- R2 on #1934: the three paths that laundered a real change into "live variant"

def test_a_replay_that_was_blocked_or_failed_is_no_verdict():
    for bad in ("blocked", "error"):
        kind, line, _ = go(status={"head": bad})
        assert kind == recheck.NO_VERDICT and "replay status" in line and bad in line, line


def test_identical_frames_that_are_not_the_page_judged_are_no_verdict():
    # A recording of a consent or challenge page replays identically in both arms: the anchor catches it.
    kind, line, _ = go(anchor=lambda ppm: False)
    assert kind == recheck.NO_VERDICT and "not the page judged" in line


def test_a_candidate_with_misses_base_lacks_is_not_a_live_variant():
    kind, line, _ = go(misses={"base": ["/img.png"], "head": ["/img.png", "/app.br.js"]})
    assert kind == recheck.NO_VERDICT and "requests base did not" in line
    # Misses both arms share are the HAR's own gaps (media), not a change.
    assert go(misses={"base": ["/img.png"], "head": ["/img.png"]})[0] == recheck.LIVE_VARIANT


def test_a_candidate_served_a_different_document_live_is_no_verdict():
    kind, line, calls = go(docs=lambda a, b: "HTML size 1000 vs 2000 bytes")
    assert kind == recheck.NO_VERDICT and "served a different document" in line and calls["replay"] == 0


def test_same_document_compares_status_url_size_and_scripts():
    doc = {"status": 200, "url": "https://s.test/", "size": 1000, "scripts": {"a", "b", "c", "d", "e"}}
    assert recheck.same_document(doc, dict(doc)) == ""
    assert "status" in recheck.same_document(doc, dict(doc, status=403))
    assert "URL" in recheck.same_document(doc, dict(doc, url="https://s.test/consent"))
    assert "size" in recheck.same_document(doc, dict(doc, size=1200))
    assert recheck.same_document(doc, dict(doc, size=1050)) == ""
    assert "scripts" in recheck.same_document(doc, dict(doc, scripts={"a", "x", "y", "z", "w"}))
    assert "no HTML" in recheck.same_document(None, doc)



def _har(path, ae="gzip, deflate", entries=(), html="<p>x</p>"):
    """A minimal recording: the main document `html` (requested with accept-encoding `ae`) and `entries`, each
    (url, mimeType, status, size[, body])."""
    import gzip
    import json
    hdr = [{"name": "accept", "value": "text/html"}, {"name": "accept-encoding", "value": ae},
           {"name": "user-agent", "value": "HiWave/1"}]
    doc = {"request": {"method": "GET", "url": "https://s.test/", "headers": hdr},
           "response": {"status": 200, "headers": [], "content": {"mimeType": "text/html", "size": len(html), "text": html}}}
    rest = [{"request": {"method": "GET", "url": e[0], "headers": []},
             "response": {"status": e[2], "headers": [],
                          "content": {"mimeType": e[1], "size": e[3], "text": e[4] if len(e) > 4 else "x" * e[3]}}}
            for e in entries]
    with gzip.open(path, "wt") as f:
        json.dump({"log": {"entries": [doc] + rest}}, f)
    return path


SUBS = [("https://s.test/a.css", "text/css", 200, 10), ("https://s.test/a.js", "text/javascript", 200, 10),
        ("https://s.test/b.js", "application/javascript", 200, 10)]
REPO = Path(__file__).resolve().parents[2]


def test_a_candidate_that_lost_or_emptied_a_stylesheet_or_script_is_no_verdict():
    with tempfile.TemporaryDirectory() as d:
        doc = lambda name, subs, **kw: recheck.document(_har(Path(d) / name, entries=subs, **kw), REPO)  # noqa: E731
        base = doc("base.har.gz", SUBS)
        assert recheck.same_document(base, doc("same.har.gz", SUBS)) == ""
        assert "a.css" in recheck.same_document(base, doc("nocss.har.gz", SUBS[1:]))
        assert "a.css" in recheck.same_document(base, doc("empty.har.gz", [SUBS[0][:3] + (0,)] + SUBS[1:]))
        assert "a.js" in recheck.same_document(base, doc("err.har.gz", [SUBS[0], SUBS[1][:2] + (500, 10), SUBS[2]]))
        # One script of twenty is not tolerated (the 80% share rule alone let it through).
        many = [("https://s.test/s%d.js" % i, "text/javascript", 200, 10) for i in range(20)]
        assert "s7.js" in recheck.same_document(doc("m.har.gz", many), doc("m19.har.gz", many[:7] + many[8:]))
        # What base did not get with a 2xx is not asked of the candidate.
        c404 = SUBS + [("https://s.test/c.js", "text/javascript", 404, 0)]
        assert recheck.same_document(doc("b404.har.gz", c404), doc("c404.har.gz", c404)) == ""


def test_a_candidate_whose_stylesheet_script_or_font_bytes_differ_is_no_verdict():
    """R2 #3 on #1934: a body cut short keeps its decoded prefix and stays 2xx and non-empty; replay serves
    base's full body, so any byte difference in a render-relevant resource is no verdict."""
    font = ("https://s.test/f.woff2", "font/woff2", 200, 10)
    with tempfile.TemporaryDirectory() as d:
        doc = lambda name, subs, **kw: recheck.document(_har(Path(d) / name, entries=subs, **kw), REPO)  # noqa: E731
        base = doc("base.har.gz", SUBS + [font])
        assert recheck.same_document(base, doc("same.har.gz", SUBS + [font])) == ""
        half = [SUBS[0][:3] + (5,)] + SUBS[1:] + [font]
        why = recheck.same_document(base, doc("half.har.gz", half))
        assert "a.css" in why and "smaller" in why, why
        flipped = [SUBS[0], SUBS[1] + ("y" * 10,), SUBS[2], font]
        why = recheck.same_document(base, doc("flip.har.gz", flipped))
        assert "a.js" in why and "different" in why, why
        assert "f.woff2" in recheck.same_document(base, doc("nofont.har.gz", SUBS))
        assert "f.woff2" in recheck.same_document(base, doc("halffont.har.gz", SUBS + [font[:3] + (4,)]))


# The fake models the real binary's env-dependent behaviour (R2 6366564558): parity-capture records
# image bodies only when REALSITE_HAR_KEEP_IMAGES=1 is in its own environment (main.rs, --dump-har).
FAKE_CAPTURE = """#!/usr/bin/env python3
import json, os, sys
a = sys.argv[1:]
raw = a[a.index("--dump-har") + 1]
doc = {"request": {"method": "GET", "url": "https://s.test/", "headers": []},
       "response": {"status": 200, "headers": [], "content": {"mimeType": "text/html", "size": 8, "text": "<p>x</p>"}}}
img = {"request": {"method": "GET", "url": "https://s.test/a.png", "headers": []},
       "response": {"status": 200, "headers": [], "content": {"mimeType": "image/png", "size": 3, "text": "iVBO", "encoding": "base64"}}}
if os.environ.get("REALSITE_HAR_KEEP_IMAGES") != "1":
    img["response"]["content"] = {"mimeType": "image/png", "size": 3}
json.dump({"log": {"entries": [doc, img]}}, open(raw, "w"))
"""


def test_the_recheck_recording_keeps_image_bodies(monkeypatch):
    """R2 #4 on #1934: without image bodies the candidate never decodes or paints an image on replay, so an
    image regression under the frame threshold launders. The recording keeps them (REALSITE_HAR_KEEP_IMAGES)."""
    import gzip
    import json
    monkeypatch.delenv("REALSITE_HAR_KEEP_IMAGES", raising=False)
    with tempfile.TemporaryDirectory() as d:
        binary = Path(d) / "capture"
        binary.write_text(FAKE_CAPTURE)
        binary.chmod(0o755)
        har, note = recheck.record_har(binary, "https://s.test/", Path(d) / "h", REPO)
        assert har is not None, note
        with gzip.open(har, "rt") as f:
            entries = json.load(f)["log"]["entries"]
        img = next(e for e in entries if e["request"]["url"].endswith("a.png"))
        assert img["response"]["content"].get("text") == "iVBO", img["response"]["content"]


def test_a_candidate_whose_image_bytes_differ_is_no_verdict():
    png = ("https://s.test/a.png", "image/png", 200, 10)
    with tempfile.TemporaryDirectory() as d:
        doc = lambda name, subs: recheck.document(_har(Path(d) / name, entries=subs), REPO)  # noqa: E731
        base = doc("b.har.gz", SUBS + [png])
        assert recheck.same_document(base, doc("same.har.gz", SUBS + [png])) == ""
        assert "a.png" in recheck.same_document(base, doc("cut.har.gz", SUBS + [png[:3] + (6,)]))
        assert "a.png" in recheck.same_document(base, doc("gone.har.gz", SUBS))


def test_a_shorter_candidate_document_must_end_as_base_does():
    """Under the 10% size rule a document cut 5% short passed; when the candidate's is smaller its end
    must be in base's tail."""
    full = "<html><body>" + "".join("<p>%d</p>" % i for i in range(300)) + "<footer>end</footer></body></html>"
    with tempfile.TemporaryDirectory() as d:
        doc = lambda name, html: recheck.document(_har(Path(d) / name, entries=SUBS, html=html), REPO)  # noqa: E731
        base = doc("b.har.gz", full)
        assert recheck.same_document(base, doc("same.har.gz", full)) == ""
        # A nonce in the middle that shortens the document is not an early end.
        assert recheck.same_document(base, doc("nonce.har.gz", full.replace("<p>7</p>", "<p></p>", 1))) == ""
        why = recheck.same_document(base, doc("cut.har.gz", full[: int(len(full) * 0.95)]))
        assert "does not end" in why, why


def test_a_candidate_that_changed_its_request_shape_is_no_verdict():
    with tempfile.TemporaryDirectory() as d:
        base = recheck.document(_har(Path(d) / "b.har.gz", entries=SUBS), REPO)
        cand = recheck.document(_har(Path(d) / "c.har.gz", ae="gzip, deflate, br", entries=SUBS), REPO)
        why = recheck.same_document(base, cand)
        assert "request shape" in why and "accept-encoding" in why


def test_the_candidate_recording_is_keyed_on_the_candidate_binary():
    seen = []

    def record(binary, url, hdir, wt):
        seen.append(Path(hdir))
        return Path(hdir) / "rustkit.har.gz", "HAR recorded"
    _, replay, _ = fakes()
    with tempfile.TemporaryDirectory() as d:
        bins = []
        for name, body in (("base", b"0"), ("head1", b"1"), ("head2", b"2")):
            (Path(d) / name).write_bytes(body)
            bins.append(Path(d) / name)
        for head in bins[1:]:
            recheck.run("walmart", "https://s.test/", [("base", bins[0]), ("head", head)], Path(d) / "har", Path(d) / "out",
                        REPO, Path("server.py"), record=record, replay=replay, docs=SAME_DOCS)
    base_dirs, head_dirs = {seen[0], seen[2]}, [seen[1], seen[3]]
    assert base_dirs == {Path(d) / "har"}
    assert head_dirs[0] != head_dirs[1] and all(h.parent == Path(d) / "har" for h in head_dirs)

STUB = """import json, sys
from pathlib import Path
a = sys.argv[1:]
out = Path(a[a.index("--out") + 1])
out.mkdir(parents=True, exist_ok=True)
(out / "replay.json").write_text(json.dumps({"status": "%s", "misses": 0}))
sys.exit(%d)
"""


def test_replay_capture_starts_fresh_and_reads_status_and_exit_code():
    with tempfile.TemporaryDirectory() as d:
        wt, out = Path(d) / "wt", Path(d) / "out"
        (wt / "scripts").mkdir(parents=True)
        out.mkdir()
        (out / "rustkit.ppm").write_bytes(b"P6 1 1 255 abc")  # a stale frame from an earlier attempt
        (wt / "scripts/realsite_har.py").write_text(STUB % ("blocked", 1))
        r = recheck.replay_capture(Path("bin"), Path("h.har.gz"), out, wt, Path("server.py"))
        assert (r["frame"], r["status"]) == ("MISSING", "blocked")
        (wt / "scripts/realsite_har.py").write_text(STUB % ("ok", 3))
        assert recheck.replay_capture(Path("bin"), Path("h.har.gz"), out, wt, Path("server.py"))["status"] == "exit 3"


def test_budget_caps_at_six():
    b = recheck.Budget()
    assert [b.take() for _ in range(8)] == [True] * 6 + [False] * 2


class Ctx:
    def __init__(self, root, table):
        self.dir, self.wt, self.lines = root, root, []
        self.batch = SimpleNamespace(number=231, previous=230, ab_skip=[], ab_flakes=[], ab_clock="real",
                                     movers_allowed=lambda: False)
        self.store = SimpleNamespace(root=root, har=lambda s: root / "har" / s, replay_server=root / "server.py",
                                     bank=lambda n: root / ("bank%d" % n))
        (root / "websuite").mkdir()
        sites = ",".join('{"id": "%s", "url": "https://%s.test/"}' % (s, s) for s in ("bing", "github", "zillow"))
        (root / "websuite/realsite-top20.json").write_text('{"sites": [%s]}' % sites)
        self.table = table

    def wait_lock(self, *_):
        pass

    wait_load = wait_lock

    def log(self, m):
        self.lines.append(m)

    note = log


def run_stage(table, monkeypatch, anchor=True, **kw):
    record, replay, calls = fakes(**kw)
    monkeypatch.setattr(recheck, "record_har", record)
    monkeypatch.setattr(recheck, "replay_capture", replay)
    monkeypatch.setattr(recheck, "same_document", lambda a, b: "")
    monkeypatch.setattr(recheck, "document", lambda har, wt: {})
    monkeypatch.setattr(stages, "anchored_to", lambda live: (lambda ppm: anchor))
    with tempfile.TemporaryDirectory() as d:
        ctx = Ctx(Path(d), table)
        p = Path(d) / "ab.txt"
        p.write_text(table)
        monkeypatch.setattr(stages, "ab_pass", lambda *a: p)
        monkeypatch.setattr(stages, "ab_flakes", lambda c: set())
        ok = stages.stage_ab(ctx)
        return ok, ctx.lines, calls


def test_ab_mover_identical_on_replay_is_a_note_not_red(monkeypatch):
    ok, lines, calls = run_stage(MOVER % "bing" + STILL % "github", monkeypatch)
    assert ok, lines
    assert any(l.startswith("NOTE A/B mover bing: live-variant for this run") for l in lines)
    assert not any(l.startswith("RED") for l in lines) and calls["replay"] == 4


def test_ab_mover_that_differs_on_replay_is_still_red(monkeypatch):
    ok, lines, _ = run_stage(MOVER % "bing", monkeypatch, frames={"bank230": "aaaa"})
    assert not ok
    assert any("replay recheck frames differ" in l for l in lines)
    assert any(l.startswith("RED A/B mover bing") for l in lines)


def test_ab_mover_with_no_har_is_still_red_with_a_note(monkeypatch):
    ok, lines, _ = run_stage(MOVER % "bing", monkeypatch, har=False)
    assert not ok and any("gave no verdict" in l for l in lines)


def test_ab_mover_whose_replay_does_not_match_its_live_frame_is_still_red(monkeypatch):
    # The fake stage writes no live frame, so the anchor cannot hold: no verdict, judged live.
    ok, lines, _ = run_stage(MOVER % "bing", monkeypatch, anchor=False)
    assert not ok and any("not the page judged" in l for l in lines)


def test_ab_movers_past_the_cap_are_judged_live(monkeypatch):
    monkeypatch.setattr(recheck, "MAX_RECHECKS", 1)
    monkeypatch.setattr(recheck.Budget.__init__, "__defaults__", (1,))
    ok, lines, calls = run_stage(MOVER % "bing" + MOVER % "github", monkeypatch)
    assert not ok and calls["replay"] == 4
    assert any("past the stage's 1 replay rechecks" in l for l in lines)
    assert any(l.startswith("RED A/B mover github") for l in lines)


def rs_res():
    base = {s: {"url": "https://%s.test/" % s} for s in ("bing", "zillow", "yelp", "espn")}
    base["x"] = {}
    res = {"green": False, "notes": [], "rows": [],
           "lost": ["bing:readable", "bing:app-budget:readable", "zillow:cut", "yelp:loads", "espn:looks_right", "x:readable"]}
    return base, res


def test_rs_pair_rechecks_frame_and_text_losses_only():
    # R2 on #1934: a replay is local and untimed, so loads, :cut and :app-budget: losses are never rechecked.
    base, res = rs_res()
    seen = []
    res = rs_pair.apply_recheck(res, base, lambda sid, url: (seen.append(sid), (recheck.LIVE_VARIANT, "line"))[1])
    assert seen == ["bing", "espn"]
    assert res["lost"] == ["bing:app-budget:readable", "zillow:cut", "yelp:loads", "x:readable"] and not res["green"]
    assert any("live-variant (replay identical), not lost" in n for n in res["notes"])
    assert any("x: no URL" in n for n in res["notes"])


def test_rs_pair_recheck_turns_green_and_respects_the_cap():
    base, res = rs_res()
    res["lost"] = ["bing:readable", "espn:looks_right"]
    res = rs_pair.apply_recheck(res, base, lambda sid, url: (recheck.LIVE_VARIANT, "line"), cap=1)
    assert res["lost"] == ["espn:looks_right"]
    assert any("espn: past the 1 replay rechecks" in n for n in res["notes"])
    res["lost"] = []
    assert rs_pair.apply_recheck(res, base, lambda s, u: (recheck.LIVE_VARIANT, ""))["green"]


if __name__ == "__main__":
    import pytest
    sys.exit(pytest.main([__file__, "-q"]))
