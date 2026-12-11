"""BOARD-CUTSHORT: a capture whose settle was cut short is not comparable.

parity-capture's stepped settle stops at a real-time budget (`settle_stats.cut_short`) and then
falls back to the frame it took before the settle (`fell_back`). How far a cut settle got depends
on the machine's load and on how slow each turn is, so two such captures differ for timing alone
(DO-POLY-DROP, 12-11: develop's digitalocean capture was cut after 8 turns and fell back to a frame
from before the cookie banner; the candidate's settled fully and drew it, and a whole-band pixel
diff was read as a renderer bug). Every comparison of two captures (board diff, gate A/B, RS-PAIR,
gate replay) asks `cut_reason` of both sides and reports a cut one as NOT COMPARABLE, with the
reason, never as a pixel diff or a mover.

A tool that compares our binary with our binary retries a cut capture once on parity-capture's
pinned page clock (`PINNED`): its settle budget is the capture's whole timeout, so a slow turn
no longer cuts it. A board scored against Chrome does not retry: the pinned clock would no longer
match Chrome's real wait.

Pure Python standard library.
"""
from __future__ import annotations

import json
from pathlib import Path

PINNED = "--deterministic-clock"


def cut_reason(capture) -> str | None:
    """Why `capture` (parity-capture's JSON, or a record holding it under `capture` or `rustkit`)
    is not comparable, or None. Older captures without `settle_stats` are comparable."""
    if not isinstance(capture, dict):
        return None
    for key in ("capture", "rustkit"):
        if isinstance(capture.get(key), dict) and "settle_stats" not in capture:
            return cut_reason(capture[key])
    stats = capture.get("settle_stats")
    if not isinstance(stats, dict) or not (stats.get("cut_short") or stats.get("fell_back")):
        return None
    why = "settle cut short at %s virtual ms (slowest turn %s ms)" % (
        stats.get("virtual_ms", "?"), stats.get("max_turn_ms", "?"))
    if stats.get("fell_back"):
        why += ", fell back to the pre-settle frame"
    return why


def dir_cut_reason(capture_dir) -> str | None:
    """`cut_reason` of a capture directory's replay.json (realsite_har.py replay); None without one."""
    p = Path(capture_dir) / "replay.json"
    try:
        res = json.loads(p.read_text(encoding="utf-8", errors="replace"))
    except (OSError, ValueError):
        return None
    return res.get("not_comparable") or cut_reason(res)


def last_json(stdout: str):
    """parity-capture's JSON: the last stdout line that starts with '{', or None."""
    for line in reversed((stdout or "").splitlines()):
        if line.strip().startswith("{"):
            try:
                return json.loads(line)
            except ValueError:
                return None
    return None


def pair_reason(a, b, names=("base", "cand")) -> str | None:
    """'NOT COMPARABLE' reason for a pair of captures (either side cut), naming the side(s)."""
    parts = ["%s %s" % (n, r) for n, r in zip(names, (cut_reason(a), cut_reason(b))) if r]
    return "; ".join(parts) or None
