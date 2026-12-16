"""The live-variant site list (live_variant.txt; the gate store's live-variant.txt replaces it when present).

Kept out of the batch config on purpose: a batch file's text is its digest, and the run state is bound to the
digest, so adding a site to `ab_flakes` mid-batch made the resume refuse its run dir (batch 230).
"""
from __future__ import annotations

from pathlib import Path

DEFAULT = Path(__file__).resolve().parent / "live_variant.txt"
STORE_NAME = "live-variant.txt"


def parse(text: str) -> tuple:
    out = []
    for line in text.splitlines():
        sid = line.split("#", 1)[0].strip()
        if sid and sid not in out:
            out.append(sid)
    return tuple(out)


def source(store_root: Path | None = None) -> Path:
    """The file in force: the store's override when it exists, else the repo default."""
    if store_root is not None and (Path(store_root) / STORE_NAME).is_file():
        return Path(store_root) / STORE_NAME
    return DEFAULT


def load(store_root: Path | None = None) -> tuple:
    return parse(source(store_root).read_text())
