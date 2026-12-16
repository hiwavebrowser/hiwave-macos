#!/usr/bin/env python3
"""The periodic stress run's missing-number alarm: every arm the run was meant to score has a score.

    periodic_check.py <slot dir> <mode: periodic|nightly> <kind: compare|baseline|unmoved>

Run by Aftermath's ~/periodic.sh at the end of each run, after periodic_summary.py. The nightly's JetStream head
arm produced no score for days (status `exited` at first-inspector-code-load, 0 scored) and nothing said so: the
summary line carried it in the middle of a long line. This check names each arm with no score and puts
`ALARM MISSING SCORE: ...` at the front of the slot's summary.txt (which the MacBook's nightly trigger posts to
atlas on the exchange, as an alert when it starts with ALARM) and in alarm.txt; it exits 1 then, else 0.

The arms expected: every label the run started (each timed run leaves `<label>-HHMMSS.out` in the slot), plus
the ones the run must always make for its mode and kind, so an arm that never started is missed too:
  compare   per-mm-head, per-mm-base, per-js-head      baseline  per-mm-head, per-js-head
  nightly   adds nightly-sp, nightly-mm-headed
An arm is scored when one of its records in <slot>/stress/ has status ok and a positive numeric score. A record
set aside as contaminated (moved to <slot>/contaminated/) does not count.
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

REQUIRED = {
    "compare": ("per-mm-head", "per-mm-base", "per-js-head"),
    "baseline": ("per-mm-head", "per-js-head"),
    "unmoved": (),
}
NIGHTLY = ("nightly-sp", "nightly-mm-headed")
OUT_FILE = re.compile(r"^(.+)-\d{6}\.out$")
PREFIX = "ALARM MISSING SCORE: "


def started_labels(slot: Path) -> set:
    return {m.group(1) for p in slot.glob("*.out") if (m := OUT_FILE.match(p.name))}


def expected(slot: Path, mode: str, kind: str) -> list:
    want = set(REQUIRED.get(kind, ())) | started_labels(slot)
    if mode == "nightly":
        want |= set(NIGHTLY)
    return sorted(want)


def records(slot: Path) -> dict:
    """label -> [record] from <slot>/stress/*.json."""
    out: dict = {}
    for p in sorted((slot / "stress").glob("*.json")):
        try:
            d = json.loads(p.read_text())
        except (OSError, ValueError):
            continue
        if isinstance(d, dict) and d.get("label"):
            out.setdefault(d["label"], []).append(d)
    return out


def scored(r: dict) -> bool:
    s = r.get("score")
    return r.get("status") == "ok" and isinstance(s, (int, float)) and not isinstance(s, bool) and s > 0


def why_unscored(label: str, recs: list, started: set, slot: Path) -> str:
    if not recs:
        if label not in started:
            return "%s (never started)" % label
        aside = list((slot / "contaminated").glob("*_%s_*.json" % label))
        return "%s (started, no record%s)" % (label, "; %d set aside as contaminated" % len(aside) if aside else "")
    last = recs[-1]
    detail = last.get("error") or last.get("stopped_at") or ""
    return "%s (%s, score %s%s)" % (label, last.get("status"), last.get("score"),
                                    ("; " + str(detail)[:80]) if detail else "")


def check(slot: Path, mode: str, kind: str) -> list:
    """The arms with no score, each with why; [] when every expected arm scored."""
    recs, started = records(slot), started_labels(slot)
    return [why_unscored(l, recs.get(l, []), started, slot) for l in expected(slot, mode, kind)
            if not any(scored(r) for r in recs.get(l, []))]


def main(argv=None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) != 3:
        print(__doc__.split("\n\n")[1])
        return 2
    slot, mode, kind = Path(argv[0]), argv[1], argv[2]
    missing = check(slot, mode, kind)
    if not slot.is_dir():
        # A slot the run never made: every expected arm is missing, and the alarm still has somewhere to go.
        missing = ["slot directory missing"] + missing
        slot.mkdir(parents=True, exist_ok=True)
    if not missing:
        print("periodic_check: every expected arm scored (%s)" % (", ".join(expected(slot, mode, kind)) or "none"))
        return 0
    line = PREFIX + "; ".join(missing)
    print(line)
    (slot / "alarm.txt").write_text(line + "\n")
    summary = slot / "summary.txt"
    old = summary.read_text().strip() if summary.exists() else "PERIODIC %s (%s): no summary" % (slot.name, mode)
    if not old.startswith(PREFIX):
        summary.write_text(line + " | " + old + "\n")
    return 1


if __name__ == "__main__":
    sys.exit(main())
