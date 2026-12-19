#!/usr/bin/env python3
"""Compare what each `gate.py replay` arm asked for, next to its frames.

`gate.py replay <N> <site>` leaves one directory per arm run under runs/batchN/replay/<site>/ (base1, base2, head1,
head2, pc-after<PR>1, ...), each with the requests.jsonl the replay server wrote. This tool reads them and checks that
every arm made the same requests and was served the same answers:

  * each request becomes (method, URL, status served, every header the server logs for comparison, the names of the
    other headers): the server's allow-list is tools/replay/server.py COMPARED_HEADERS + COMPARED_PREFIXES, built so
    a volatile or secret value never enters the log;
  * the status is resolved with the replay server's own HarArchive.take on the raw URL, with the same RSC pick the
    server makes (fresh per arm, in log order), so it is the entry the server answered with, or MISS for a request
    the recording does not hold; a /generate_204 probe is 204, as the server answers it;
  * a MISS is keyed by its URL after the server's own normalisation, with one change: a query parameter's value is
    dropped when the base runs sent different sets of values for that method, host, path and parameter, as clocks
    and random ids in beacons do (see volatile_params; with one base run nothing is dropped). Every other value is
    kept exactly, so two unrecorded requests for different ids, files or redirect targets never merge, even when every
    base run calls the endpoint with several ids. The parameters dropped are printed.

Not compared: request bodies. The log holds a body_sha256 for POST/PUT/PATCH, but beacon bodies carry clocks and ids,
so a body change is invisible here; judge body-affecting changes with their own test.

Verdict (coordinator rule 12-18): a request diff is judged against base-vs-base variance, not against zero. BEYOND the
base variance: a request identity no base run made; one every base run made that the arm did not; a different status
on a repeat both made; or more repeats than the base runs allow (more than max(2 x the largest base count, that
count + 2): a redirect loop or a request storm). Fewer or a few more repeats of a request the base runs also made are
WITHIN it.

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
import re
import sys
from pathlib import Path
from urllib.parse import parse_qsl, urlsplit

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "replay"))
import server as replay_server  # noqa: E402  (tools/replay/server.py: HarArchive, normalize_url)

Row = tuple  # (method, url key, status, compared headers as a sorted tuple, other header names)

def _split(raw: str) -> tuple[str, str, list[tuple[str, str]]]:
    """(method-free location: scheme://host/path after the server's normalisation, its query pairs)."""
    parts = urlsplit(replay_server.normalize_url(raw))
    return "%s://%s%s" % (parts.scheme, parts.netloc, parts.path), parts.query, parse_qsl(parts.query, keep_blank_values=True)


def volatile_params(base_logs: list[list[dict]]) -> set[tuple[str, str, str]]:
    """(method, location, parameter) whose values differ between base runs: a clock or a random id.

    Each base run gives, per (method, location, parameter), the set of values it sent: one entry per request, the
    tuple of that request's values for the name (so `?id=1&id=2` is the one entry ("1", "2")). A parameter is volatile
    only when two or more base runs sent it and their sets differ. Several values that every run sends alike (an
    endpoint called with id=1 and id=2 each time) are stable, so a different value in another arm stays visible. With
    one base run there is no evidence of variance and nothing is dropped, which errs toward BEYOND, never toward hiding;
    a parameter only one base run sent is kept exactly for the same reason.
    """
    per_run = []
    for log in base_logs:
        values: dict[tuple[str, str, str], set[tuple[str, ...]]] = collections.defaultdict(set)
        for r in log:
            loc, _, pairs = _split(r.get("raw_url") or r["url"])
            by_name: dict[str, list[str]] = collections.defaultdict(list)
            for name, value in pairs:
                by_name[name].append(value)
            for name, vals in by_name.items():
                values[(r["method"].upper(), loc, name)].add(tuple(vals))
        per_run.append(values)
    volatile = set()
    for key in set().union(*per_run) if per_run else ():
        sets = [run[key] for run in per_run if key in run]
        if len(sets) > 1 and any(s != sets[0] for s in sets[1:]):
            volatile.add(key)
    return volatile


def miss_key(method: str, raw: str, volatile: set[tuple[str, str, str]]) -> str:
    """The normalised URL with the values of the base-volatile parameters dropped; every other value kept exactly."""
    loc, query, pairs = _split(raw)
    if not query:
        return "MISS-KEY " + loc
    q = [name if (method.upper(), loc, name) in volatile else "%s=%s" % (name, value) for name, value in pairs]
    return "MISS-KEY %s?%s" % (loc, "&".join(q))


def compared_headers(headers: dict) -> tuple:
    keep = []
    for name, value in (headers or {}).items():
        name = name.lower()
        if name in replay_server.COMPARED_HEADERS or name.startswith(replay_server.COMPARED_PREFIXES):
            keep.append((name, value))
    return tuple(sorted(keep))


def rows_for_arm(requests: list[dict], har: dict | None, volatile: set[tuple[str, str, str]] = frozenset()) -> list[Row]:
    """One row per logged request, in log order, with the status the replay server served it."""
    archive = replay_server.HarArchive(har) if har is not None else None
    rows = []
    for r in requests:
        raw = r.get("raw_url") or r["url"]
        h = {k.lower(): v for k, v in (r.get("headers") or {}).items()}
        status = "?"
        if urlsplit(raw).path.endswith("/generate_204"):
            status = 204
        elif archive is not None:
            rsc = None
            if "rsc" in h and "next-router-segment-prefetch" not in h:
                rsc = "next-router-prefetch" in h
            entry, _ = archive.take(r["method"], raw, rsc)
            status = (entry.get("response") or {}).get("status", "MISS") if entry else "MISS"
        url = miss_key(r["method"], raw, volatile) if status == "MISS" else replay_server.normalize_url(raw)
        rows.append((r["method"].upper(), url, status, compared_headers(h), tuple(sorted(r.get("other_headers") or ()))))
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
        # repeats beyond what the base runs allow: a redirect loop or a request storm
        for k, v in sorted(st.items()):
            most = max(len(b.get(k, [])) for b in base_statuses)
            if most and len(v) > max(2 * most, most + 2):
                new.append("%s (repeated %d times; base at most %d)" % (k, len(v), most))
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
        logs = {}
        for arm in sorted(p for p in d.iterdir() if p.is_dir()):
            log = arm / "requests.jsonl"
            if not log.exists():
                print("%s: %s has no requests.jsonl" % (site, arm.name))
                return 2
            logs[arm.name] = [json.loads(line) for line in log.open()]
        volatile = volatile_params([v for k, v in logs.items() if k.startswith("base")])
        arms = {k: rows_for_arm(v, har, volatile) for k, v in logs.items()}
        print("%s: %s%s" % (site, ", ".join("%s %d req (%d miss)" % (k, len(v), sum(1 for r in v if r[2] == "MISS"))
                                            for k, v in arms.items()), "" if har else " (no HAR: statuses unknown)"))
        if volatile:
            print("  values dropped (they differ between or within base runs): %s" % "; ".join(
                sorted("%s %s %s" % k for k in volatile)[:12]) + (" ... %d in all" % len(volatile) if len(volatile) > 12 else ""))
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
