"""REPLAY-FIRST: settle a live-site mover on offline replay before it is judged (#1934).

One live HAR is recorded with the base binary and one with the candidate's (kept in the gate store, never in
git). Then each binary replays base's HAR twice through develop's `tools/replay/server.py`. The mover is a
live variant for this run only when every guard holds:

1. The two live recordings serve the same document: status, final URL, HTML size within 10% (and a shorter
   candidate document ends as base's does), the same page scripts (at least 80% shared), the same request
   shape, and every stylesheet, script, font and image base got byte for byte. Recordings keep image bodies,
   so the candidate decodes and paints them on replay. A candidate that changes what it
   asks for (headers, Accept-Encoding, the UA) can be served a different page live, and one whose transport
   or decoding cuts a body short keeps the prefix; base's HAR would hide both (R2 on #1934).
2. Every replay says `status: ok`, and none was cut short.
3. The candidate's replays asked for nothing base's did not (`misses.txt`): a request the HAR does not hold
   is the candidate fetching something else.
4. All four replayed frames are byte-identical.
5. The anchor: base's replayed frame is within ANCHOR_PCT of base's live frame from the stage that flagged the
   mover, so the HAR is the page that stage judged (not a consent or challenge page recorded instead).

Anything else is no verdict or frames that differ, and the mover is judged on its live captures as before.

Used by `gate.py replay` (one site, by hand; no anchor there), the A/B stage (every scored mover, at most
MAX_RECHECKS per stage) and `rs_pair.py compare --recheck` (frame and text losses only, same cap).

The steps that touch the network or a binary (`record` and `replay`) are parameters, so the gate tests run
the logic with fakes (scripts/tests/test_gate_recheck.py).
"""
from __future__ import annotations

import base64
import gzip
import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import capture_settle  # noqa: E402

MAX_RECHECKS = 6   # per stage; movers past the cap are judged as before, with a NOTE-JUDGE
ANCHOR_PCT = 5.0   # base's replayed frame vs its live frame: the A/B's across-arm bound, in percent of pixels
DOC_SIZE_TOL = 0.10
SCRIPTS_SHARED = 0.80
LIVE_VARIANT = "live-variant"
DIFFER = "differ"
NO_VERDICT = "no-verdict"


def _sha12(p: Path) -> str:
    return hashlib.sha1(p.read_bytes()).hexdigest()[:12]


def _binary_key(p: Path) -> str:
    """The candidate recording's key: the binary's content hash (its name when there is no file to hash)."""
    return _sha12(p) if p.is_file() else p.name


def record_har(binary: Path, url: str, hdir: Path, wt: Path) -> tuple[Path | None, str]:
    """Record `url` live with `binary` into hdir/rustkit.har.gz (kept: a second recheck of the site in the
    same batch reuses it; the anchor shows it is still the page judged). Returns (the HAR or None, a note)."""
    hdir.mkdir(parents=True, exist_ok=True)
    har = hdir / "rustkit.har.gz"
    if har.exists():
        return har, "HAR from an earlier recheck"
    raw = hdir / "raw.har"
    try:
        # parity-capture records image bodies only when REALSITE_HAR_KEEP_IMAGES=1 is in its own environment
        # (--dump-har); archive_inputs below keeps what it recorded.
        subprocess.run([str(binary), "--url", url, "--width", "1280", "--height", "800", "--timeout-ms", "30000",
                        "--dump-har", str(raw)], capture_output=True, text=True, timeout=180,
                       env={**os.environ, "REALSITE_HAR_KEEP_IMAGES": "1"})
    except subprocess.TimeoutExpired:
        return None, "HAR capture timed out"
    sys.path.insert(0, str(Path(wt) / "scripts"))
    import realsite_har
    # Image bodies kept (REALSITE_HAR_KEEP_IMAGES): without them the candidate never decodes or paints an
    # image on replay, and an image regression under the frame threshold would read as the same frames.
    st = realsite_har.archive_inputs(hdir, "rustkit", raw, 50 * 1024 * 1024, keep_images=True)
    if not har.exists():
        return None, "no HAR (%s)" % st.get("error", "not archived")
    return har, "HAR recorded: %s entries, %s bytes" % (st.get("entries"), st.get("har_gz_bytes"))


def replay_capture(binary: Path, har: Path, out: Path, wt: Path, server: Path) -> dict:
    """Replay `har` with `binary` into a fresh `out`: {frame (short hash or MISSING), ppm (path or None),
    cut, status, misses (set of requests the HAR did not hold)}."""
    shutil.rmtree(out, ignore_errors=True)
    try:
        p = subprocess.run([sys.executable, "scripts/realsite_har.py", "replay", "--har", str(har), "--capture-bin",
                            str(binary), "--out", str(out), "--server", str(server)],
                           cwd=str(wt), capture_output=True, text=True, timeout=300)
        rc = p.returncode
    except subprocess.TimeoutExpired:
        rc = None
    try:
        res = json.loads((out / "replay.json").read_text())
    except (OSError, ValueError):
        res = {}
    status = res.get("status") or ("timeout" if rc is None else "no replay.json (exit %s)" % rc)
    if status == "ok" and rc != 0:
        status = "exit %s" % rc
    f = out / "rustkit.ppm"
    misses = out / "misses.txt"
    return {"frame": _sha12(f) if f.exists() else "MISSING", "ppm": f if f.exists() else None,
            "cut": capture_settle.dir_cut_reason(out), "status": status,
            "misses": set(l.strip() for l in misses.read_text().splitlines() if l.strip()) if misses.exists() else set()}


REQUEST_SHAPE = ("accept-encoding", "accept", "user-agent")


TAIL_KEEP = 128  # a document's last characters kept for the end check
TAIL_MATCH = 64  # how much of a shorter candidate document's end must be in base's tail


def _is_subresource(mime: str) -> bool:
    """A render-relevant resource: stylesheets, scripts, fonts (font/*, woff, woff2) and images."""
    return ("javascript" in mime or "ecmascript" in mime or "text/css" in mime
            or "font" in mime or "woff" in mime or mime.startswith("image/"))


def _body(content: dict) -> bytes | None:
    text = content.get("text")
    if text is None:
        return None
    if content.get("encoding") == "base64":
        try:
            return base64.b64decode(text)
        except ValueError:
            return text.encode("utf-8", "replace")
    return text.encode("utf-8", "replace")


def _fingerprint(content: dict) -> tuple[int, str]:
    """(size, sha256 prefix) of a decoded body; the hash is "" when the recording kept no text."""
    body = _body(content)
    if body is None:
        return int(content.get("size") or 0), ""
    return len(body), hashlib.sha256(body).hexdigest()[:16]


def document(har_path: Path, wt: Path) -> dict | None:
    """The served document of a recording: {status, url, size, scripts (set of script URLs without query),
    shape (the main document's accept-encoding / accept / user-agent), subs (every css/js/font URL -> the
    fingerprints, (size, sha256), of the non-empty bodies it was got with a 2xx; empty when none), tail (the
    document's last TAIL_KEEP characters)}. Recordings keep decoded bodies and drop content-encoding, so replay
    never runs the candidate's transfer decoding: `shape` and `subs` are how a change there is seen."""
    sys.path.insert(0, str(Path(wt) / "scripts"))
    import realsite_har
    with gzip.open(har_path, "rt", encoding="utf-8", errors="replace") as f:
        har = json.load(f)
    entries = (har.get("log") or {}).get("entries") or []
    i = realsite_har._main_document_index(entries)
    if i is None:
        return None
    doc = realsite_har.main_document(har)
    mime = lambda e: ((((e.get("response") or {}).get("content") or {}).get("mimeType")) or "").lower()  # noqa: E731
    scripts = {((e.get("request") or {}).get("url") or "").split("?")[0] for e in entries if "javascript" in mime(e)}
    subs: dict[str, frozenset] = {}
    for e in entries:
        if not _is_subresource(mime(e)):
            continue
        r = e.get("response") or {}
        url = (e.get("request") or {}).get("url") or ""
        got = set(subs.get(url, frozenset()))
        if 200 <= (r.get("status") or 0) < 300:
            fp = _fingerprint(r.get("content") or {})
            if fp[0] > 0:
                got.add(fp)
        subs[url] = frozenset(got)
    hdrs = {(h.get("name") or "").lower(): h.get("value") for h in ((entries[i].get("request") or {}).get("headers") or [])}
    return {"status": entries[i]["response"].get("status"), "url": doc[0] if doc else None,
            "size": len(doc[1]) if doc else 0, "scripts": scripts,
            "shape": {k: hdrs.get(k) for k in REQUEST_SHAPE}, "subs": subs,
            "tail": doc[1].rstrip()[-TAIL_KEEP:] if doc else ""}


def same_document(a: dict | None, b: dict | None) -> str:
    """"" when two recordings serve the same document, else why not (shapes only)."""
    if a is None or b is None:
        return "no HTML document in %s recording" % ("base's" if a is None else "the candidate's")
    if a["status"] != b["status"]:
        return "document status %s vs %s" % (a["status"], b["status"])
    if a["url"] != b["url"]:
        return "the final document URL differs"
    big = max(a["size"], b["size"]) or 1
    if abs(a["size"] - b["size"]) / big > DOC_SIZE_TOL:
        return "HTML size %d vs %d bytes" % (a["size"], b["size"])
    # A candidate document cut short by under 10% passes the size rule: when the candidate's is the smaller,
    # its last TAIL_MATCH characters must be in base's last TAIL_KEEP (a nonce changes the middle, not the end;
    # a wider window would pass a document cut inside it).
    if b["size"] < a["size"] and a.get("tail") is not None and b.get("tail") is not None:
        if b["tail"][-TAIL_MATCH:] not in a["tail"]:
            return "the candidate's document is shorter and does not end as base's does"
    shape = [k for k in REQUEST_SHAPE if (a.get("shape") or {}).get(k) != (b.get("shape") or {}).get(k)]
    if shape:
        return "the candidate changed its request shape (%s): replay cannot judge it" % ", ".join(shape)
    # Every stylesheet, script and font base got must reach the candidate byte for byte: replay serves base's
    # decoded bodies, so a candidate-only fetch, transport or decode failure (a body cut short and kept as a
    # prefix, a corrupted one) is invisible to it. Any byte difference is no verdict; no tolerance (a rotating
    # bundle makes this over-cautious, which is safe).
    asubs, bsubs = a.get("subs") or {}, b.get("subs") or {}
    lost = sorted(u for u, fps in asubs.items() if fps and not bsubs.get(u))
    if lost:
        return "%d stylesheet/script/font/image(s) base got are missing or empty in the candidate's recording (first: %s)" % (
            len(lost), lost[0].split("?")[0])
    changed = sorted(u for u, fps in asubs.items() if fps and bsubs.get(u) != fps)
    if changed:
        u = changed[0]
        how = "smaller" if max(s for s, _ in bsubs[u]) < max(s for s, _ in asubs[u]) else "different"
        return "%d stylesheet/script/font/image(s) differ in the candidate's recording (first: %s, %s)" % (
            len(changed), u.split("?")[0], how)
    union = a["scripts"] | b["scripts"]
    if union and len(a["scripts"] & b["scripts"]) / len(union) < SCRIPTS_SHARED:
        return "scripts shared %d of %d" % (len(a["scripts"] & b["scripts"]), len(union))
    return ""


def verdict(site: str, frames: dict, cuts: dict | None = None) -> tuple[bool, str]:
    """(identical, the log line): frames maps (arm, k) to a frame hash or MISSING; `cuts` maps (arm, k) to
    why that capture's settle was cut short (BOARD-CUTSHORT): any makes the replay NOT COMPARABLE."""
    cut = {k: v for k, v in (cuts or {}).items() if v}
    if cut and all(k[0] != "base" for k in cut) and not all(capture_settle.is_memory_cut(v) for v in cut.values()):
        return False, "NOTE-JUDGE replay %s: %s (base settled; %s) -> bisect with --member and judge" % (
            site, capture_settle.CAND_ONLY, "; ".join("%s%d %s" % (k[0], k[1], v) for k, v in sorted(cut.items())))
    if cut:
        return False, "NOTE replay %s: NOT COMPARABLE (settle cut short: %s) -> rerun the replay on an idle machine" % (
            site, "; ".join("%s%d %s" % (k[0], k[1], v) for k, v in sorted(cut.items())))
    same = len(set(frames.values())) == 1 and "MISSING" not in frames.values()
    if same:
        return True, "NOTE replay %s: base x2 = head x2 byte-identical (%s) -> a live variant, not a mover" % (site, next(iter(frames.values())))
    return False, "NOTE-JUDGE replay %s: frames differ on replay %s -> bisect with --member and judge vs Chrome 148" % (
        site, {"%s%d" % k: v for k, v in frames.items()})


def run(site: str, url: str, arms: list[tuple[str, Path]], har_dir: Path, out_root: Path, wt: Path, server: Path,
        note=lambda line: None, record=record_har, replay=replay_capture, anchor=None, docs=None) -> tuple[str, str]:
    """The recheck of one site. `arms` is [("base", bin), ("head", bin), ...]; base's HAR goes to har_dir and the
    candidate's to har_dir/head-<binary hash>. `anchor(ppm)` says whether base's replayed frame is the page the stage judged
    (None: no anchor, by hand only). `docs(base_har, head_har)` compares the two recordings ("" = same; default
    `same_document`). Returns (LIVE_VARIANT | DIFFER | NO_VERDICT, the verdict line). A recheck that breaks (a
    tool missing, a disk full) is no verdict, never a crash of the stage that asked for it."""
    try:
        return _run(site, url, arms, har_dir, out_root, wt, server, note, record, replay, anchor, docs)
    except Exception as e:  # noqa: BLE001 - any failure here means "no verdict", and the mover is judged as before
        return NO_VERDICT, "NOTE recheck %s: no verdict (%s: %s)" % (site, type(e).__name__, str(e)[:120])


def _run(site, url, arms, har_dir, out_root, wt, server, note, record, replay, anchor, docs):
    no = lambda why: (NO_VERDICT, "NOTE recheck %s: no verdict (%s)" % (site, why))  # noqa: E731
    har, how = record(arms[0][1], url, har_dir, wt)
    note("recheck %s: base %s" % (site, how))
    if har is None:
        return no(how)
    # Guard 1: the candidate is served the same document live.
    # Keyed on the candidate binary: a batch re-gated under the same number after a recut records afresh.
    cand_har, how = record(arms[1][1], url, Path(har_dir) / ("head-" + _binary_key(Path(arms[1][1]))), wt)
    note("recheck %s: candidate %s" % (site, how))
    if cand_har is None:
        return no("candidate: " + how)
    why = (docs or (lambda a, b: same_document(document(a, wt), document(b, wt))))(har, cand_har)
    if why:
        return no("the candidate is served a different document live: %s" % why)
    runs = {}
    for arm, binary in arms:
        for k in (1, 2):
            r = replay(binary, har, Path(out_root) / site / ("%s%d" % (arm, k)), wt, server)
            runs[(arm, k)] = r
            note("recheck %s %s%d: %s frame %s, %d misses%s" % (site, arm, k, r["status"], r["frame"], len(r["misses"]),
                                                                " (NOT COMPARABLE: %s)" % r["cut"] if r["cut"] else ""))
    # Guard 2: every replay ran to the end.
    bad = ["%s%d %s" % (k[0], k[1], r["status"]) for k, r in sorted(runs.items()) if r["status"] != "ok"]
    if bad:
        return no("replay status: %s" % "; ".join(bad))
    same, line = verdict(site, {k: r["frame"] for k, r in runs.items()}, {k: r["cut"] for k, r in runs.items()})
    if any(r["cut"] for r in runs.values()):
        return NO_VERDICT, line
    if not same:
        return DIFFER, line
    # Guard 3: the candidate asked for nothing base did not.
    base_misses = set().union(*(r["misses"] for k, r in runs.items() if k[0] == "base"))
    extra = set().union(*(r["misses"] for k, r in runs.items() if k[0] != "base")) - base_misses
    if extra:
        return no("the candidate made %d requests base did not (replay misses)" % len(extra))
    # Guard 5: the replay is the page the stage judged.
    if anchor is not None and not anchor(runs[("base", 1)]["ppm"]):
        return no("base's replayed frame is not base's live frame (over %.0f%% of pixels): the HAR is not the page judged" % ANCHOR_PCT)
    return LIVE_VARIANT, line


class Budget:
    """At most `cap` rechecks; `take()` is False once they are spent."""

    def __init__(self, cap: int = MAX_RECHECKS):
        self.cap, self.used = cap, 0

    def take(self) -> bool:
        if self.used >= self.cap:
            return False
        self.used += 1
        return True
