"""Rulings: board, campaign and anim movers a person has judged and accepted, kept outside the batch file.

A ruling used to mean editing the batch config, which changes its digest, so the run dir refused to resume
(batch 265, 2026-12-20). A rulings file sits in the store, is read fresh each time a stage judges its movers
(so a resume picks it up), is not part of the batch fingerprint, and `gate.py bank` keeps a copy with the bank.

    <store>/rulings/<run dir name>.toml     when it exists (a run dir given with --run-dir)
    <store>/rulings/batch<N>.toml           otherwise

    [[ruling]]
    stage = "board"                          # board, campaign or anim
    key = "news/bbc/1280x800"                # the mover's row, case or fixture, as its RED / NOTE-JUDGE line names it
    reason = "toward Chrome 148: header gap now 8 px as in Chrome (#2081 review)"

A ruled mover is logged as RULED with its reason and neither stops the run nor waits for a judgement.
A ruling the run never used is logged as RULING UNUSED (a warning: the expected move did not happen).
"""
from __future__ import annotations

import tomllib
from dataclasses import dataclass
from pathlib import Path

STAGES = ("board", "campaign", "anim")
KEYS = {"stage", "key", "reason"}


class RulingsError(ValueError):
    pass


@dataclass(frozen=True)
class Ruling:
    stage: str
    key: str
    reason: str


def path_for(store_root: Path, run_dir: Path, number: int) -> Path:
    """The run dir's own rulings file when it exists, else the batch's."""
    d = Path(store_root) / "rulings"
    own = d / ("%s.toml" % Path(run_dir).name)
    return own if own.exists() else d / ("batch%d.toml" % number)


def parse(text: str, where: str = "rulings") -> list[Ruling]:
    try:
        d = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        raise RulingsError("%s: not TOML: %s" % (where, e)) from None
    extra = sorted(set(d) - {"ruling"})
    if extra:
        raise RulingsError("%s: unknown top-level key(s) %s (only [[ruling]])" % (where, ", ".join(extra)))
    items = d.get("ruling", [])
    if not isinstance(items, list):
        raise RulingsError("%s: `ruling` must be an array of tables ([[ruling]])" % where)
    out, seen = [], set()
    for i, r in enumerate(items):
        w = "%s ruling[%d]" % (where, i)
        if not isinstance(r, dict):
            raise RulingsError("%s: must be a table {stage, key, reason}" % w)
        bad = sorted(set(r) - KEYS)
        if bad:
            raise RulingsError("%s: unknown key(s) %s (only stage, key, reason)" % (w, ", ".join(bad)))
        vals = {}
        for k in ("stage", "key", "reason"):
            v = r.get(k)
            if not isinstance(v, str) or not v.strip():
                raise RulingsError("%s: `%s` must be a non-empty string" % (w, k))
            vals[k] = v.strip()
        if vals["stage"] not in STAGES:
            raise RulingsError("%s: stage must be one of %s" % (w, ", ".join(STAGES)))
        if (vals["stage"], vals["key"]) in seen:
            raise RulingsError("%s: %s %s is ruled twice" % (w, vals["stage"], vals["key"]))
        seen.add((vals["stage"], vals["key"]))
        out.append(Ruling(**vals))
    return out


def load(path: Path) -> list[Ruling]:
    """The file's rulings; [] when there is no file. A malformed file raises RulingsError (the stage goes red)."""
    p = Path(path)
    return parse(p.read_text(), str(p)) if p.exists() else []


def find(rulings: list[Ruling], stage: str, key: str) -> Ruling | None:
    return next((r for r in rulings if r.stage == stage and r.key == key), None)


def unused(rulings: list[Ruling], stage: str, used: set[str]) -> list[Ruling]:
    return [r for r in rulings if r.stage == stage and r.key not in used]
