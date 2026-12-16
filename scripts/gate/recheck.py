"""REPLAY-FIRST: settle a live-site mover on offline replay before it is judged (#1934).

One live HAR is recorded with the base binary (kept in the gate store, never in git), then the base binary
and the candidate's are each replayed twice through develop's `tools/replay/server.py`. If all four frames
are byte-identical, the live difference was the site, not the change: the mover is a live variant for this
run. Frames that differ, or a recheck that gives no verdict (no HAR, a replay cut short), leave the mover to
be judged as before, with a note.

Used by `gate.py replay` (one site, by hand), the A/B stage (every scored mover, at most MAX_RECHECKS
per stage) and `rs_pair.py compare --recheck` (every site that would be lost, same cap).

The two steps that touch the network or a binary (`record` and `replay`) are parameters, so the gate
tests run the logic with fakes (scripts/tests/test_gate_recheck.py).
"""
from __future__ import annotations

import hashlib
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import capture_settle  # noqa: E402

MAX_RECHECKS = 6  # per stage; movers past the cap are judged as before, with a NOTE-JUDGE
LIVE_VARIANT = "live-variant"
DIFFER = "differ"
NO_VERDICT = "no-verdict"


def _sha12(p: Path) -> str:
    return hashlib.sha1(p.read_bytes()).hexdigest()[:12]


def record_har(base: Path, url: str, hdir: Path, wt: Path) -> tuple[Path | None, str]:
    """Record `url` live with `base` into hdir/rustkit.har.gz (kept: a second recheck of the site in the
    same batch replays the same HAR). Returns (the HAR or None, a shape-only note)."""
    hdir.mkdir(parents=True, exist_ok=True)
    har = hdir / "rustkit.har.gz"
    if har.exists():
        return har, "HAR from an earlier recheck"
    raw = hdir / "raw.har"
    try:
        subprocess.run([str(base), "--url", url, "--width", "1280", "--height", "800", "--timeout-ms", "30000",
                        "--dump-har", str(raw)], capture_output=True, text=True, timeout=180)
    except subprocess.TimeoutExpired:
        return None, "HAR capture timed out"
    sys.path.insert(0, str(Path(wt) / "scripts"))
    import realsite_har
    st = realsite_har.archive_inputs(hdir, "rustkit", raw, 50 * 1024 * 1024)
    if not har.exists():
        return None, "no HAR (%s)" % st.get("error", "not archived")
    return har, "HAR recorded: %s entries, %s bytes" % (st.get("entries"), st.get("har_gz_bytes"))


def replay_capture(binary: Path, har: Path, out: Path, wt: Path, server: Path) -> tuple[str, str | None]:
    """Replay `har` with `binary` into `out`: (the frame's short hash or MISSING, why its settle was cut or None)."""
    try:
        subprocess.run([sys.executable, "scripts/realsite_har.py", "replay", "--har", str(har), "--capture-bin", str(binary),
                        "--out", str(out), "--server", str(server)], cwd=str(wt), capture_output=True, text=True, timeout=300)
    except subprocess.TimeoutExpired:
        return "MISSING", None
    f = out / "rustkit.ppm"
    return (_sha12(f) if f.exists() else "MISSING"), capture_settle.dir_cut_reason(out)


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
        note=lambda line: None, record=record_har, replay=replay_capture) -> tuple[str, str]:
    """Record once (the first arm's binary), replay every arm twice. Returns (LIVE_VARIANT | DIFFER |
    NO_VERDICT, the verdict line). `note` gets one shape-only line per step. A recheck that breaks (a tool
    missing, a disk full) is no verdict, never a crash of the stage that asked for it."""
    try:
        return _run(site, url, arms, har_dir, out_root, wt, server, note, record, replay)
    except Exception as e:  # noqa: BLE001 - any failure here means "no verdict", and the mover is judged as before
        return NO_VERDICT, "NOTE recheck %s: no verdict (%s: %s)" % (site, type(e).__name__, str(e)[:120])


def _run(site, url, arms, har_dir, out_root, wt, server, note, record, replay):
    har, how = record(arms[0][1], url, har_dir, wt)
    note("recheck %s: %s" % (site, how))
    if har is None:
        return NO_VERDICT, "NOTE recheck %s: no verdict (%s)" % (site, how)
    frames, cuts = {}, {}
    for arm, binary in arms:
        for k in (1, 2):
            frames[(arm, k)], cuts[(arm, k)] = replay(binary, har, out_root / site / ("%s%d" % (arm, k)), wt, server)
            note("recheck %s %s%d: frame %s%s" % (site, arm, k, frames[(arm, k)],
                                                 " (NOT COMPARABLE: %s)" % cuts[(arm, k)] if cuts[(arm, k)] else ""))
    same, line = verdict(site, frames, cuts)
    if same:
        return LIVE_VARIANT, line
    if any(cuts.values()):
        return NO_VERDICT, line
    return DIFFER, line


class Budget:
    """At most `cap` rechecks; `take()` is False once they are spent."""

    def __init__(self, cap: int = MAX_RECHECKS):
        self.cap, self.used = cap, 0

    def take(self) -> bool:
        if self.used >= self.cap:
            return False
        self.used += 1
        return True
