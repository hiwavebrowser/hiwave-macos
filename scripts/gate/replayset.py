"""REPLAY-FIRST v2: the A/B stage's fixed input, one recording set that both arms replay.

Two back-to-back live recordings of a board site differ on 4 of 5 sites before images are counted
(#1934, issuecomment-7762904543), so a live A/B mixes the page's churn into the comparison. Here both
arms load the same bytes, so live variance cannot move the A/B at all:

- **The set.** `record` loads every A/B site live once with one binary and keeps what it got, image
  bodies included (`REALSITE_HAR_KEEP_IMAGES=1` in parity-capture's own environment: it decides from
  that, not from the archiver). Secrets are scrubbed by `realsite_har.archive_inputs`. A set lives in
  the gate store (`<store>/replayset/<stamp>/`), never in git, with a manifest naming each site's HAR
  by sha256. Run nightly; `latest` takes the newest set no older than MAX_AGE_H.
- **Integrity.** A site whose HAR no longer matches its manifest hash is not replayed (`site_har`).
- **Per site, A, B, A, B on replay** (`verdict`): the same four captures and the same pixel rule as the
  live A/B (stages.ab_line, parse.ab_rows: within an arm <= 0.01 %, across > 0.05 %). Our engine has
  its own nondeterminism (timers, Math.random, Date, scheduling), so a difference is real only when it
  reproduces: each arm identical with itself and the arms apart is a MOVER; an arm that varies with
  itself on the same bytes is ENGINE NONDETERMINISM, a finding (a plan row), never a pass.
- **Requests.** A candidate that asks for URLs the set does not hold, in both of its runs, where develop
  asked for none of them (missed-URL sets, not counts): REQUESTS CHANGED, and the site is judged live.
  Every site is judged live when the batch's diff touches a path in REQUEST_PATHS (what we request: the
  HTTP stack, request building, identity, encodings, blocking, fetch/XHR, workers), or changes a line that
  sets a request header anywhere (HEADER_SET): the replay server answers by URL, so a header change
  would not show as a miss.
- **Missing, stale or not comparable.** A site with no fresh, intact recording, or whose replay was not
  comparable (a cut settle, a failed capture), is judged on the live A/B, and says so.

Tested by scripts/tests/test_gate_replayset.py (the script guards: CI's python3 loop and pytest, the gate's
scripts stage).
"""
from __future__ import annotations

import argparse
import re
import datetime as dt
import gzip
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
MAX_AGE_H = 36
# What we request, and how: a change under any of these is judged on today's live A/B as well (design point 4).
REQUEST_PATHS = (
    "crates/rustkit-http/",
    "crates/rustkit-net/",
    "crates/rustkit-common/src/identity.rs",
    "crates/rustkit-engine/src/script_net.rs",
    "crates/rustkit-sw/",
    "crates/rustkit-worker/",
    "crates/hiwave-shield/",
    "crates/hiwave-shield-intercept/",
)
# A changed line that sets a request header, in any Rust file (the subresource Accept and Range headers and the
# form-submit Content-Type and Origin are built in rustkit-engine/src/lib.rs, which is not listed whole: that
# would send nearly every engine PR live). Test files are left out.
HEADER_SET = re.compile(r"\.header\(|headers?\.(insert|append)\(")
STAMP = "%Y-%m-%d-%H%M"


def _is_test(path: str) -> bool:
    return path.endswith("_tests.rs") or path.endswith("_test.rs") or "/tests/" in path


def requests_changed(paths: list[str], diff: str = "") -> list[str]:
    """What in the batch changes what we request: paths under REQUEST_PATHS, and files where a changed line
    (`diff`, a unified diff) sets a request header (HEADER_SET), named "<file> (sets a request header)"."""
    out = {p for p in paths if any(p == r or p.startswith(r) for r in REQUEST_PATHS)}
    current = None
    for line in diff.splitlines():
        if line.startswith("+++ "):
            current = line[4:].split("/", 1)[1] if line[4:].startswith(("a/", "b/")) else None
            continue
        if line.startswith("--- ") or not current or not current.endswith(".rs") or _is_test(current):
            continue
        if line[:1] in "+-" and HEADER_SET.search(line[1:]) and current not in out:
            out.add(current + " (sets a request header)")
    return sorted(out)


def new_misses(misses: list[set]) -> set:
    """The URLs the candidate missed in both of its runs (B1, B3) and develop in neither (A0, A2): a request
    change that reproduces, not one run's random URL."""
    if len(misses) != 4:
        return set()
    return (misses[1] & misses[3]) - (misses[0] | misses[2])


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def root(store_root: Path) -> Path:
    return Path(store_root) / "replayset"


def latest(store_root: Path, now: dt.datetime, max_age_h: float = MAX_AGE_H):
    """(set dir, manifest) for the newest complete set no older than max_age_h, else (None, why)."""
    r = root(store_root)
    sets = sorted((d for d in r.iterdir() if (d / "manifest.json").exists()), reverse=True) if r.exists() else []
    if not sets:
        return None, "no replay set"
    d = sets[0]
    m = json.loads((d / "manifest.json").read_text())
    age_h = (now - dt.datetime.strptime(m["created"], STAMP)).total_seconds() / 3600
    if age_h > max_age_h:
        return None, "replay set %s is %.0f h old (> %d h)" % (d.name, age_h, max_age_h)
    return d, m


def site_har(set_dir: Path, manifest: dict, site: str):
    """(HAR path, None) when the site is in the set and its HAR matches the manifest, else (None, why)."""
    entry = (manifest.get("sites") or {}).get(site)
    if not entry or not entry.get("sha256"):
        return None, "not in replay set %s" % set_dir.name
    har = set_dir / site / "rustkit.har.gz"
    if not har.exists():
        return None, "HAR missing from replay set %s" % set_dir.name
    if sha256(har) != entry["sha256"]:
        return None, "HAR does not match replay set %s's manifest" % set_dir.name
    return har, None


def verdict(site: str, row: dict | None, misses: list[set], cut: bool) -> tuple[str, str]:
    """(kind, note) for one site's replay A, B, A, B. `row` is parse.ab_rows' row for the site's table line
    (None when the line is NOT COMPARABLE), `misses` the four captures' missed-request sets (A0, B1, A2, B3).
    kind: requests and not-comparable (both judged live), nondeterminism, mover, same."""
    new = new_misses(misses)
    if new:
        return "requests", "REQUESTS CHANGED: the candidate asked, in both of its runs, for %d URL(s) the set does not hold and develop never asked for: judged live" % len(new)
    if cut or row is None or not row.get("scored"):
        return "not-comparable", "NOT COMPARABLE on replay: judged live"
    if row["failed"]:
        return "not-comparable", "%d replay capture(s) failed: judged live" % row["failed"]
    if row["within_a"] > 0.01 or row["within_b"] > 0.01:
        arms = [a for a, w in (("develop", row["within_a"]), ("candidate", row["within_b"])) if w > 0.01]
        return "nondeterminism", "ENGINE NONDETERMINISM: %s differs from itself on the same bytes (within A %.2f%%, within B %.2f%%); a finding for a plan row, not a pass" % (
            " and ".join(arms), row["within_a"], row["within_b"])
    if row["mover"]:
        return "mover", "MOVER on replay: each arm identical with itself, the arms apart (across %s)" % (
            " ".join("%.2f%%" % x for x in row["across"]))
    return "same", "same on replay"


# ------------------------------------------------------------------ recording a set

def record_site(binary: Path, url: str, out: Path, scripts: Path) -> dict:
    """One live load with image bodies kept, archived (secrets scrubbed) as out/rustkit.har.gz."""
    out.mkdir(parents=True, exist_ok=True)
    raw = out / "raw.har"
    env = {**os.environ, "REALSITE_HAR_KEEP_IMAGES": "1"}
    try:
        subprocess.run([str(binary), "--url", url, "--width", "1280", "--height", "800", "--timeout-ms", "30000",
                        "--dump-har", str(raw)], capture_output=True, text=True, timeout=180, env=env)
    except subprocess.TimeoutExpired:
        pass
    if not raw.exists():
        return {"error": "no HAR"}
    sys.path.insert(0, str(scripts))
    import realsite_har
    st = realsite_har.archive_inputs(out, "rustkit", raw, 50 * 1024 * 1024, keep_images=True)
    raw.unlink(missing_ok=True)
    har = out / "rustkit.har.gz"
    if not har.exists():
        return {"error": st.get("error") or "not archived"}
    with gzip.open(har, "rt", encoding="utf-8", errors="replace") as f:
        entries = json.load(f)["log"]["entries"]
    images = sum(1 for e in entries if ((e.get("response") or {}).get("content") or {}).get("mimeType", "").startswith("image/")
                 and ((e.get("response") or {}).get("content") or {}).get("text") is not None)
    return {"sha256": sha256(har), "entries": len(entries), "image_bodies": images, "bytes": har.stat().st_size}


def record(store_root: Path, binary: Path, sites: list[dict], scripts: Path, now: dt.datetime) -> Path:
    """Record a new set; the manifest is written last, so a set without one is incomplete and never used."""
    d = root(store_root) / now.strftime(STAMP)
    d.mkdir(parents=True, exist_ok=True)
    man = {"created": now.strftime(STAMP), "binary_sha256": sha256(binary), "sites": {}}
    for s in sites:
        man["sites"][s["id"]] = {"url": s["url"], **record_site(binary, s["url"], d / s["id"], scripts)}
        print("%-12s %s" % (s["id"], {k: v for k, v in man["sites"][s["id"]].items() if k not in ("url", "sha256")}), flush=True)
    (d / "manifest.json").write_text(json.dumps(man, indent=1))
    return d


def prune(store_root: Path, keep: int = 3) -> list[str]:
    """Keep the newest `keep` sets (each is ~1 GB with images)."""
    import shutil
    r = root(store_root)
    gone = []
    for d in sorted((d for d in r.iterdir() if d.is_dir()), reverse=True)[keep:] if r.exists() else []:
        shutil.rmtree(d, ignore_errors=True)
        gone.append(d.name)
    return gone


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="REPLAY-FIRST v2: record the A/B stage's replay set (nightly)")
    ap.add_argument("cmd", choices=["record"])
    ap.add_argument("--binary", required=True, help="parity-capture to record with (develop's bank)")
    ap.add_argument("--store-root", help="default: the gate store's root")
    ap.add_argument("--sites", default=str(HERE.parents[1] / "websuite/realsite-top20.json"))
    ap.add_argument("--keep", type=int, default=3)
    a = ap.parse_args(argv)
    sys.path.insert(0, str(HERE))
    from store import Store
    store_root = Path(a.store_root) if a.store_root else Store().root
    sites = json.loads(Path(a.sites).read_text())["sites"]
    d = record(store_root, Path(a.binary), sites, HERE.parent, dt.datetime.now())
    man = json.loads((d / "manifest.json").read_text())
    bad = [s for s, e in man["sites"].items() if e.get("error")]
    print("replay set %s: %d sites, %d without a recording%s; pruned %s" % (
        d.name, len(man["sites"]), len(bad), " (%s)" % ", ".join(bad) if bad else "", prune(store_root, a.keep) or "none"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
