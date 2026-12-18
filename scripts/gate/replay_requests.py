#!/usr/bin/env python3
"""Compare what each `gate.py replay` arm asked for, next to its frames.

`gate.py replay <N> <site>` leaves one directory per arm run under runs/batchN/replay/<site>/ (base1, base2, head1,
head2, pc-after<PR>1, ...), each with the requests.jsonl the replay server wrote. This tool reads them and checks that
every arm made the same requests and was served the same answers:

  * each request becomes (method, URL, status served, Referer, Origin, Sec-Fetch-Site);
  * the status is resolved with the replay server's own HarArchive.take (fresh per arm, in log order), so it is the
    entry the server answered with, or MISS for a request the recording does not hold;
  * a MISS is keyed by scheme + host + path only, because unrecorded beacons carry timestamps and random ids in the
    query.

Verdict (coordinator rule 12-18): a request diff is judged against base-vs-base variance, not against zero. A request
key that no base run made, or one every base run made that an arm did not, is BEYOND the base variance; extra or
fewer repeats of a key the base runs also vary on are WITHIN it.

Usage:
  python scripts/gate/replay_requests.py --store <gate-store> --run-dir <runs/batchN> <site> [<site> ...]

Exit status: 0 when every arm is the same as or within base variance, 1 when any arm is beyond it, 2 on a usage or
input error.
"""
from __future__ import annotations

import argparse
import collections
import gzip
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "replay"))
import server as replay_server  # noqa: E402  (tools/replay/server.py: HarArchive, normalize_url)

Row = tuple  # (method, url key, status, referer, origin, sec-fetch-site)


def rows_for_arm(requests: list[dict], har: dict | None) -> list[Row]:
    """One row per logged request, in log order, with the status the replay server served it."""
    archive = replay_server.HarArchive(har) if har is not None else None
    rows = []
    for r in requests:
        status = "?"
        if archive is not None:
            entry, _ = archive.take(r["method"], r["url"])
            status = (entry.get("response") or {}).get("status", "MISS") if entry else "MISS"
        url = replay_server.normalize_url(r["url"])
        if status == "MISS":
            url = "MISS-KEY " + url.split("?")[0]
        h = {k.lower(): v for k, v in (r.get("headers") or {}).items()}
        rows.append((r["method"].upper(), url, status, h.get("referer"), h.get("origin"), h.get("sec-fetch-site")))
    return rows


def judge(arms: dict[str, list[Row]]) -> tuple[bool, list[str]]:
    """(within base variance, report lines). Arms named base* are the reference; every other arm is judged."""
    bases = {k: collections.Counter(v) for k, v in arms.items() if k.startswith("base")}
    if not bases:
        return False, ["no base arm"]
    # A request's identity leaves out the status: a beacon repeated more often than in the base runs is served the
    # recording's next entry for that key (200 then 204, say). Statuses are compared in order per identity instead.
    ident = lambda row: row[:2] + row[3:]
    seen_by_any_base = {ident(r) for c in bases.values() for r in c}
    in_every_base = set.intersection(*({ident(r) for r in c} for c in bases.values()))
    def statuses(rows):
        out = collections.defaultdict(list)
        for r in rows:
            out[ident(r)].append(r[2])
        return out
    base_statuses = [statuses(arms[k]) for k in sorted(bases)]
    ref_name = sorted(bases)[0]
    ref = bases[ref_name]
    lines, ok = [], True
    for name in sorted(arms):
        c = collections.Counter(arms[name])
        if c == ref:
            lines.append("  %s: same requests as %s%s" % (name, ref_name, "" if arms[name] == arms[ref_name] else " (order differs)"))
            continue
        mine = {ident(r) for r in c}
        new = sorted(k for k in mine if k not in seen_by_any_base)
        gone = sorted(k for k in in_every_base if k not in mine)
        # the statuses this arm got for a request must match a base run's for as many repeats as both made
        st = statuses(arms[name])
        moved = sorted(k for k, v in st.items() if k in seen_by_any_base and not any(
            v[:min(len(v), len(b.get(k, [])))] == b.get(k, [])[:min(len(v), len(b.get(k, [])))] and b.get(k) for b in base_statuses))
        new += ["%s (status %s; base %s)" % (k, st[k], [b.get(k) for b in base_statuses]) for k in moved]
        verdict = "BEYOND base variance" if (new or gone) and not name.startswith("base") else "within base variance"
        if verdict.startswith("BEYOND"):
            ok = False
        lines.append("  %s vs %s: %d only in %s, %d only in %s -> %s" % (
            name, ref_name, sum((ref - c).values()), ref_name, sum((c - ref).values()), name, verdict))
        for k in new[:8]:
            lines.append("    + %s" % (k,))
        for k in gone[:8]:
            lines.append("    - %s" % (k,))
    return ok, lines


def same_binaries(bins: Path) -> list[str]:
    """Groups of byte-identical capture binaries in runs/batchN/bins (head = parity-capture, pc-after<PR> = a member's),
    so a reader can tell a member arm that ran the very same build as the head."""
    import hashlib
    groups: dict[str, list[str]] = collections.defaultdict(list)
    for f in sorted(bins.glob("*")) if bins.is_dir() else []:
        if f.is_file() and (f.name == "parity-capture" or f.name.startswith("pc-after")) and not f.name.startswith("pc-afterbase"):
            groups[hashlib.sha1(f.read_bytes()).hexdigest()[:8]].append("head" if f.name == "parity-capture" else f.name)
    return ["%s = %s" % (" = ".join(v), k) for k, v in groups.items() if len(v) > 1]


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--store", type=Path, required=True, help="the gate store (holds har/<site>/batchN/rustkit.har.gz)")
    ap.add_argument("--run-dir", type=Path, required=True, help="runs/batchN in the gate store")
    ap.add_argument("sites", nargs="+")
    a = ap.parse_args(argv)
    all_ok = True
    for site in a.sites:
        d = a.run_dir / "replay" / site
        if not d.is_dir():
            print("%s: no replay directory %s" % (site, d))
            return 2
        har_path = a.store / "har" / site / a.run_dir.name / "rustkit.har.gz"
        har = json.load(gzip.open(har_path, "rt", encoding="utf-8", errors="replace")) if har_path.exists() else None
        arms = {}
        for arm in sorted(p for p in d.iterdir() if p.is_dir()):
            log = arm / "requests.jsonl"
            if not log.exists():
                print("%s: %s has no requests.jsonl" % (site, arm.name))
                return 2
            arms[arm.name] = rows_for_arm([json.loads(line) for line in log.open()], har)
        print("%s: %s%s" % (site, ", ".join("%s %d req (%d miss)" % (k, len(v), sum(1 for r in v if r[2] == "MISS"))
                                            for k, v in arms.items()), "" if har else " (no HAR: statuses unknown)"))
        ok, lines = judge(arms)
        print("\n".join(lines))
        all_ok = all_ok and ok
    same = same_binaries(a.run_dir / "bins")
    if same:
        print("NOTE byte-identical binaries (their arms are one build; a diff between them is run-to-run variance): " + "; ".join(same))
    print("REQUESTS WITHIN BASE VARIANCE ON EVERY ARM" if all_ok else "REQUESTS BEYOND BASE VARIANCE")
    return 0 if all_ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
