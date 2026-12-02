#!/usr/bin/env python3
"""A batch PR asks GitHub for as few macOS runners as the checks need.

WHAT THIS GUARDS
----------------
GitHub's macOS arm64 capacity ran out on 2026-11-30 ("jobs targeting macOS arm64
runners may experience longer queue times"): on batch 152, 3 of the 4 pr-swarm
shards never acquired a runner in 4 attempts, and a job that never starts reads
as a red batch. A job runs on macOS only when what it builds or tests needs the
Mac (CoreText text, Metal/AppKit, the app crate, pixel parity against Chrome);
pure-Rust suites and scripts run on Linux, and the PR swarm runs in 2 shards.

This guard counts, in `.github/workflows/parity.yml`, the macOS runners one batch
PR (`pull_request` with head `batch/...`) starts, matrix shards included, and
holds the count at the set below. A new macOS job on batch PRs must be added
here, with the reason, or it fails.

Run: python3 scripts/tests/test_batch_pr_macos_jobs.py
"""
import sys
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = REPO_ROOT / ".github" / "workflows" / "parity.yml"

# job -> why it needs macOS. Everything else a batch PR runs must be on Linux.
MACOS_ON_BATCH_PR = {
    "f1-test-compile": "compiles the whole workspace, hiwave-app (tao/muda/AppKit) included",
    "unit-suites": "rustkit-layout and rustkit-engine tests measure CoreText text",
    "render-suites": "rustkit-renderer/rustkit-image/rustkit-viewhost need Metal (wgpu) and the macOS windowing",
    "capture-suites": "parity-capture renders frames with CoreText fonts",
    "pr-swarm": "pixel parity against Chrome on macOS fonts and rendering",
}
PR_SWARM_SHARDS = 2


def _jobs():
    return yaml.safe_load(WORKFLOW.read_text(encoding="utf-8"))["jobs"]


def _runs_on_batch_pr(job):
    """Whether a job runs for a batch PR: no condition, or one that admits a pull_request on batch/."""
    cond = str(job.get("if", "")).strip()
    if not cond:
        return True
    if "github.event_name != 'pull_request'" in cond and "startsWith(github.head_ref, 'batch/')" in cond:
        return True
    if "github.event_name == 'pull_request' && startsWith(github.head_ref, 'batch/')" in cond:
        return True
    if "github.event_name != 'push'" in cond:
        return True
    return False


def _runners(job):
    matrix = (job.get("strategy") or {}).get("matrix") or {}
    n = 1
    for values in matrix.values():
        if isinstance(values, list):
            n *= len(values)
    return n


def test_only_the_jobs_that_need_macos_run_on_it_for_a_batch_pr():
    on_mac = {name for name, job in _jobs().items()
              if _runs_on_batch_pr(job) and str(job.get("runs-on", "")).startswith("macos")}
    extra = on_mac - set(MACOS_ON_BATCH_PR)
    assert not extra, f"batch-PR jobs on macOS without a reason here: {sorted(extra)} (Linux unless they need the Mac)"


def test_the_pr_swarm_runs_in_two_shards_and_says_so_to_the_swarm():
    job = _jobs()["pr-swarm"]
    shards = job["strategy"]["matrix"]["shard"]
    assert shards == list(range(PR_SWARM_SHARDS)), f"pr-swarm matrix is {shards}, want {list(range(PR_SWARM_SHARDS))}"
    run = "\n".join(s.get("run", "") for s in job["steps"])
    assert f"--shard-count {PR_SWARM_SHARDS}" in run, "parity_swarm.py --shard-count is not the matrix size"


def test_a_batch_pr_starts_at_most_six_macos_runners():
    count = sum(_runners(job) for name, job in _jobs().items()
                if _runs_on_batch_pr(job) and str(job.get("runs-on", "")).startswith("macos"))
    assert count <= 6, f"a batch PR starts {count} macOS runners (was 9 before 2026-11-30; want at most 6)"


if __name__ == "__main__":
    assert WORKFLOW.exists(), f"no workflow at {WORKFLOW}"
    failed = 0
    for name, fn in sorted(globals().items()):
        if name.startswith("test_") and callable(fn):
            try:
                fn()
                print(f"ok  {name}")
            except AssertionError as exc:
                failed = 1
                print(f"FAIL {name}: {exc}")
    if failed:
        sys.exit(1)
    print("PASS: a batch PR runs on macOS only where it must")
