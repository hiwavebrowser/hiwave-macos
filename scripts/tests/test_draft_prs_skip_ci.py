#!/usr/bin/env python3
"""DRAFT-CI (2026-12-21): a draft PR skips f1-test-compile and script-guards, and can never look checked.

GitHub shows a skipped job as passing. So a draft's run also has a job that fails, and marking the PR ready
starts a new run with every check. Without that trigger, or without the failing job, a PR marked ready would
carry the draft's green run for a tree nobody compiled.

Pure Python plus pyyaml (script-guards CI lane). Run: python3 scripts/tests/test_draft_prs_skip_ci.py
"""
import re
import sys
from pathlib import Path

import yaml

WORKFLOWS = Path(__file__).resolve().parents[2] / ".github" / "workflows"
SKIPPED_ON_DRAFTS = ("f1-test-compile", "script-guards")
MARKER = "draft-not-checked"


def _load(name="parity.yml"):
    doc = yaml.safe_load((WORKFLOWS / name).read_text(encoding="utf-8"))
    return doc, doc.get("on", doc.get(True))  # yaml reads a bare `on` as True


def _runs(job, event, draft=None, ref="refs/heads/x"):
    """Evaluate a job's `if` for one event (only the operators these jobs use)."""
    cond = str(job.get("if", "true"))
    for name, value in (("github.event.pull_request.draft", draft), ("github.event_name", event), ("github.ref", ref)):
        cond = re.sub(re.escape(name) + r"(?![\w.])", repr(value), cond)
    cond = cond.replace("&&", " and ").replace("||", " or ")
    cond = re.sub(r"!(?!=)", " not ", cond)
    return bool(eval(cond, {"__builtins__": {}}, {"true": True, "false": False}))  # noqa: S307


def test_a_draft_skips_the_expensive_jobs_and_a_ready_pr_runs_them():
    jobs = _load()[0]["jobs"]
    for name in SKIPPED_ON_DRAFTS:
        assert not _runs(jobs[name], "pull_request", draft=True), f"{name} runs on a draft"
        assert _runs(jobs[name], "pull_request", draft=False), f"{name} does not run on a ready PR"


def test_events_without_a_pull_request_are_unchanged():
    jobs = _load()[0]["jobs"]
    for event in ("schedule", "workflow_dispatch"):
        for name in SKIPPED_ON_DRAFTS:
            assert _runs(jobs[name], event), f"{name} no longer runs on {event}"
    assert _runs(jobs["f1-test-compile"], "push", ref="refs/heads/master")
    assert not _runs(jobs["f1-test-compile"], "push", ref="refs/heads/develop")


def test_marking_a_pr_ready_starts_a_new_run():
    types = (_load()[1]["pull_request"] or {}).get("types")
    # Naming any type drops the defaults, so they are named too.
    assert set(types or ()) >= {"opened", "synchronize", "reopened", "ready_for_review"}, types


def test_a_drafts_run_fails_and_only_a_drafts():
    job = _load()[0]["jobs"][MARKER]
    assert _runs(job, "pull_request", draft=True)
    for event, draft in (("pull_request", False), ("push", None), ("schedule", None), ("workflow_dispatch", None)):
        assert not _runs(job, event, draft=draft), (event, draft)
    assert job["name"] == "draft: checks not run"
    assert not job.get("continue-on-error")
    assert len(job["steps"]) == 1 and job["steps"][0]["run"].rstrip().endswith("exit 1")
    assert not job["steps"][0].get("continue-on-error")


def test_a_new_push_cancels_the_prs_older_runs():
    for name in ("parity.yml", "baseline-audit.yml"):
        group = _load(name)[0].get("concurrency") or {}
        assert "github.event.pull_request.number" in str(group.get("group")), name
        assert "github.run_id" in group["group"], f"{name}: runs without a PR must not share a group"
        assert group["cancel-in-progress"] == "${{ github.event_name == 'pull_request' }}", name


if __name__ == "__main__":
    failed = 0
    for name, fn in sorted(globals().items()):
        if name.startswith("test_") and callable(fn):
            try:
                fn()
                print(f"ok  {name}")
            except (AssertionError, KeyError) as exc:
                failed = 1
                print(f"FAIL {name}: {exc}")
    sys.exit(failed)
