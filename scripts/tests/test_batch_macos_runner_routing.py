#!/usr/bin/env python3
"""Only a same-repository batch PR, with the switch on, reaches the self-hosted runner.

WHAT THIS GUARDS
----------------
GitHub's macOS arm64 runners failed to pick up jobs on three batches on
2026-12-02. The five jobs a batch PR runs on macOS can therefore run on a
self-hosted runner (label `aftermath`) instead, behind a switch that is off by
default: the repository variable AFTERMATH_RUNNER. `.github/workflows/parity.yml`
("Batch-PR runner routing") has the reasons.

A self-hosted machine keeps its disk between jobs, so which jobs can land on it
matters more than for a GitHub-hosted runner. This guard holds that:

a. Exactly the five batch-PR macOS jobs carry the routing expression, and the
   five copies are the same text (`env` is not available in `runs-on`, so the
   expression cannot be written once).
b. The expression picks the self-hosted labels only when ALL four conditions
   hold (switch on, `pull_request`, head `batch/...`, head repository is this
   one), and falls back to `macos-15`.
c. No other job, in any workflow file, mentions a self-hosted runner.
d. Each routed job points cargo at the persistent target dir, in a step that
   runs only on the self-hosted runner, straight after checkout (checkout wipes
   the workspace, `target/` included), and uses rust-cache only on GitHub's
   runners.
e. The swarm finds the binary it just built: scripts/parity_lib.py reads
   CARGO_TARGET_DIR, and is unchanged when it is unset.

The conditions are routing, not a security boundary: a fork PR runs the fork's
copy of the workflow. The protection there is the repository setting "Require
approval for all external contributors", which no file in this repository can
check.

Run: python3 scripts/tests/test_batch_macos_runner_routing.py
"""
import json
import os
import sys
from pathlib import Path

import yaml

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import batch_runner_routing as routing  # noqa: E402
import parity_lib  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = REPO_ROOT / ".github" / "workflows"
PARITY = WORKFLOWS / "parity.yml"


def _workflow_files():
    files = sorted(list(WORKFLOWS.glob("*.yml")) + list(WORKFLOWS.glob("*.yaml")))
    assert PARITY in files, f"no {PARITY}"
    return files


def _jobs(path):
    return yaml.safe_load(path.read_text(encoding="utf-8")).get("jobs") or {}


def _routed():
    jobs = _jobs(PARITY)
    missing = [name for name in routing.ROUTED_JOBS if name not in jobs]
    assert not missing, f"jobs gone from parity.yml: {missing}"
    return {name: jobs[name] for name in routing.ROUTED_JOBS}


def test_exactly_the_five_batch_macos_jobs_are_routed_and_the_copies_are_identical():
    with_expression = {
        name for name, job in _jobs(PARITY).items() if "${{" in str(job.get("runs-on", ""))
    }
    assert with_expression == set(routing.ROUTED_JOBS), (
        f"jobs with an expression in runs-on: {sorted(with_expression)}; "
        f"want exactly {sorted(routing.ROUTED_JOBS)}"
    )
    copies = {name: job["runs-on"] for name, job in _routed().items()}
    distinct = set(copies.values())
    assert len(distinct) == 1, f"the routing expression differs between jobs: {copies}"


def test_no_other_workflow_file_has_an_expression_in_runs_on():
    # baseline-audit, develop-compile, parity-metrics and r1-label name plain
    # labels. An expression there is a second routing nobody has reviewed.
    for path in _workflow_files():
        if path == PARITY:
            continue
        for name, job in _jobs(path).items():
            runs_on = job.get("runs-on", "")
            assert isinstance(runs_on, str) and "${{" not in runs_on, (
                f"{path.name}:{name} runs-on is not a plain label: {runs_on!r}"
            )


def test_the_self_hosted_runner_needs_all_four_conditions_and_falls_back_to_macos15():
    for name, job in _routed().items():
        parts = routing.assert_guarded_routing(job["runs-on"], name)
        assert sorted(parts["conditions"]) == sorted(routing.CONDITIONS), (name, parts["conditions"])
        for condition in routing.CONDITIONS:
            assert condition in job["runs-on"], f"{name}: runs-on lacks `{condition}`"
        assert job["runs-on"].rstrip().endswith("|| 'macos-15' }}"), (
            f"{name}: runs-on does not end in the macos-15 fallback: {job['runs-on']!r}"
        )
        assert routing.github_hosted_runner(job["runs-on"], name) == "macos-15"


def test_no_other_job_in_any_workflow_mentions_a_self_hosted_runner():
    for path in _workflow_files():
        for name, job in _jobs(path).items():
            if path == PARITY and name in routing.ROUTED_JOBS:
                continue
            text = json.dumps(job)
            for word in routing.SELF_HOSTED_WORDS:
                assert word not in text, f"{path.name}:{name} mentions `{word}`; only the routed jobs may"
        if path != PARITY:
            # Comments included: nothing in the other workflow files is about this runner.
            raw = path.read_text(encoding="utf-8")
            for word in routing.SELF_HOSTED_WORDS:
                assert word not in raw, f"{path.name} mentions `{word}`"


def test_a_routed_job_mentions_the_self_hosted_runner_only_in_its_routing():
    # In a routed job the words belong to `runs-on` and to the target-dir step
    # (its name and its condition on runner.environment), nowhere else: no
    # second label list, no other step gated on the self-hosted runner.
    for name, job in _routed().items():
        rest = dict(job)
        rest.pop("runs-on")
        rest["steps"] = [step for step in job["steps"] if not routing.is_target_dir_step(step)]
        text = json.dumps(rest)
        for word in routing.SELF_HOSTED_WORDS:
            assert word not in text, f"{name} mentions `{word}` outside runs-on and the target-dir step"


def test_each_routed_job_sets_the_target_dir_on_the_self_hosted_runner_only():
    for name, job in _routed().items():
        steps = job["steps"]
        found = [i for i, step in enumerate(steps) if routing.is_target_dir_step(step)]
        assert len(found) == 1, (
            f"{name}: want one step with `if: {routing.TARGET_DIR_STEP_IF}` and "
            f"`run: {routing.TARGET_DIR_STEP_RUN}`, found {len(found)}"
        )
        at = found[0]
        assert at > 0 and str(steps[at - 1].get("uses", "")).startswith("actions/checkout@"), (
            f"{name}: the target-dir step must come straight after checkout"
        )
        # Every write of CARGO_TARGET_DIR in the job is that step: an ungated
        # one would move GitHub-hosted builds out of the directory rust-cache saves.
        writers = [i for i, step in enumerate(steps) if "CARGO_TARGET_DIR" in json.dumps(step)]
        assert writers == [at], f"{name}: CARGO_TARGET_DIR is set outside the self-hosted step (steps {writers})"
        cargo = [i for i, step in enumerate(steps)
                 if "cargo " in str(step.get("run", "")) or "parity_swarm.py" in str(step.get("run", ""))]
        assert cargo, f"{name}: no step runs cargo"
        assert at < min(cargo), f"{name}: cargo runs before the target dir is set"


def test_rust_cache_runs_only_on_github_hosted_runners_in_routed_jobs():
    for name, job in _routed().items():
        for step in job["steps"]:
            if str(step.get("uses", "")).startswith("Swatinem/rust-cache@"):
                assert str(step.get("if", "")).strip() == "runner.environment == 'github-hosted'", (
                    f"{name}: rust-cache must run only on GitHub-hosted runners (if: {step.get('if')!r})"
                )


def test_a_plain_self_hosted_label_or_an_unknown_expression_is_refused():
    # The reader the other guards use: it must not hand back a label for a
    # runs-on it cannot vouch for.
    good = _routed()["unit-suites"]["runs-on"]
    same_repo = " && github.event.pull_request.head.repo.full_name == github.repository"
    assert same_repo in good
    bad = [
        "self-hosted",
        ["self-hosted", "macOS", "ARM64", "aftermath"],
        "${{ vars.RUNNER }}",
        good.replace(same_repo, ""),
        good.replace("vars.AFTERMATH_RUNNER == 'on' && ", ""),
        good.replace("github.event_name == 'pull_request'", "github.event_name == 'pull_request' || true"),
        good.replace("== 'pull_request'", "!= 'push'"),
        good.replace("'macos-15'", "'ubuntu-latest'"),
        good.replace('"aftermath"', '"other"'),
    ]
    for runs_on in bad:
        try:
            routing.github_hosted_runner(runs_on, "probe")
        except AssertionError:
            continue
        raise AssertionError(f"github_hosted_runner accepted {runs_on!r}")
    assert routing.github_hosted_runner("ubuntu-latest", "probe") == "ubuntu-latest"
    assert routing.github_hosted_runner(good, "probe") == "macos-15"


def test_the_swarm_finds_its_binary_under_cargo_target_dir():
    saved = os.environ.get("CARGO_TARGET_DIR")
    try:
        os.environ.pop("CARGO_TARGET_DIR", None)
        assert parity_lib.parity_capture_binary() == parity_lib.REPO_ROOT / "target" / "release" / "parity-capture"
        os.environ["CARGO_TARGET_DIR"] = ""
        assert parity_lib.cargo_target_dir() == parity_lib.REPO_ROOT / "target"
        absolute = str(Path(os.sep) / "somewhere" / "ci-target")
        os.environ["CARGO_TARGET_DIR"] = absolute
        assert parity_lib.parity_capture_binary() == Path(absolute) / "release" / "parity-capture"
        os.environ["CARGO_TARGET_DIR"] = "elsewhere"
        assert parity_lib.cargo_target_dir() == parity_lib.REPO_ROOT / "elsewhere"
    finally:
        if saved is None:
            os.environ.pop("CARGO_TARGET_DIR", None)
        else:
            os.environ["CARGO_TARGET_DIR"] = saved
    # No path to the binary is spelled out past the helper.
    source = (REPO_ROOT / "scripts" / "parity_lib.py").read_text(encoding="utf-8")
    assert source.count('"release" / "parity-capture"') == 1, (
        "parity_lib.py builds the parity-capture path somewhere other than parity_capture_binary()"
    )


if __name__ == "__main__":
    assert PARITY.exists(), f"no workflow at {PARITY}"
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
    print("PASS: only a same-repository batch PR with the switch on reaches the self-hosted runner")
