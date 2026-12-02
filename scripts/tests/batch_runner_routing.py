"""How a workflow job's `runs-on` is read by the script guards.

A job in `.github/workflows/parity.yml` names its runner in one of two ways:

- a plain label, e.g. `macos-15` or `ubuntu-latest`;
- the batch-PR routing expression (parity.yml, "Batch-PR runner routing"):
  `${{ (<four conditions joined by &&>) && fromJSON('[<self-hosted labels>]') || 'macos-15' }}`,
  which picks the self-hosted runner only when the repository variable
  AFTERMATH_RUNNER is `on` AND the event is a `pull_request` AND the head branch
  starts with `batch/` AND the head repository is this repository; otherwise the
  job runs on the fallback label.

Guards that used to compare `runs-on` with a label call `github_hosted_runner`:
it returns the label the job runs on whenever it is not routed, and fails on any
other shape, so a `runs-on` that reaches a self-hosted machine some other way, or
an expression this file cannot read, is a red guard and not an uncounted job.

Not a test file (no `test_` prefix): the guards import it, as they do posix_bash.
"""
import json
import re

# The five jobs a batch PR runs on macOS; the only jobs allowed to be routed.
ROUTED_JOBS = ("f1-test-compile", "unit-suites", "render-suites", "capture-suites", "pr-swarm")

# The runner when the switch is off, or the run is not a same-repository batch PR.
FALLBACK = "macos-15"

# The self-hosted runner's labels. `aftermath` is the one that names the machine.
SELF_HOSTED_LABELS = ["self-hosted", "macOS", "ARM64", "aftermath"]

# ALL of these must hold for the self-hosted labels to be chosen.
CONDITIONS = (
    "vars.AFTERMATH_RUNNER == 'on'",
    "github.event_name == 'pull_request'",
    "startsWith(github.head_ref, 'batch/')",
    "github.event.pull_request.head.repo.full_name == github.repository",
)

# Words that must not appear in a job outside the routing itself.
SELF_HOSTED_WORDS = ("self-hosted", "aftermath")

# The only two step conditions on the runner's kind. A step with the first
# runs on the self-hosted runner alone; one with the second on GitHub's alone.
SELF_HOSTED_IF = "runner.environment == 'self-hosted'"
GITHUB_HOSTED_IF = "runner.environment == 'github-hosted'"

TARGET_DIR_STEP_IF = SELF_HOSTED_IF
TARGET_DIR_STEP_RUN = 'echo "CARGO_TARGET_DIR=$HOME/ci-target" >> "$GITHUB_ENV"'

# pr-swarm is the one routed job that needs node and Python. On the
# self-hosted runner it takes them from Homebrew instead of the setup actions.
# The order matters: each line written to $GITHUB_PATH goes in FRONT of PATH,
# so the last line wins, and the Python 3.11 directory has to win over any
# other python3 in /opt/homebrew/bin.
SWARM_JOB = "pr-swarm"
HOMEBREW_MARK = "/opt/homebrew"
PATH_STEP_NAME = "Homebrew node and Python 3.11 on PATH (self-hosted runner only)"
PATH_STEP_RUN_LINES = [
    'echo "/opt/homebrew/bin" >> "$GITHUB_PATH"',
    'echo "/opt/homebrew/opt/python@3.11/libexec/bin" >> "$GITHUB_PATH"',
]
VERSION_STEP_NAME = "Tool versions (self-hosted runner only)"

_ROUTING = re.compile(
    r"^\$\{\{ \((?P<conditions>[^()]*(?:\([^()]*\)[^()]*)*)\) && "
    r"fromJSON\('(?P<labels>\[[^']*\])'\) \|\| '(?P<fallback>[^']*)' \}\}$"
)


def parse_routing(runs_on):
    """The parts of a routing expression, or None when `runs_on` is not one.

    Returns {"conditions": [...], "labels": [...], "fallback": "..."}.
    """
    if not isinstance(runs_on, str):
        return None
    match = _ROUTING.match(runs_on.strip())
    if not match:
        return None
    return {
        "conditions": [c.strip() for c in match.group("conditions").split(" && ")],
        "labels": json.loads(match.group("labels")),
        "fallback": match.group("fallback"),
    }


def assert_guarded_routing(runs_on, where):
    """`runs_on` is the routing expression, behind exactly the four conditions."""
    routing = parse_routing(runs_on)
    assert routing is not None, f"{where}: runs-on is not the batch-PR routing expression: {runs_on!r}"
    conditions = routing["conditions"]
    assert "||" not in " ".join(conditions), (
        f"{where}: an `||` inside the routing conditions opens the self-hosted runner "
        f"to runs the four conditions exclude: {conditions}"
    )
    missing = [c for c in CONDITIONS if c not in conditions]
    assert not missing, f"{where}: the self-hosted runner is reachable without {missing}"
    extra = [c for c in conditions if c not in CONDITIONS]
    assert not extra, f"{where}: routing conditions this guard does not know: {extra}"
    assert routing["labels"] == SELF_HOSTED_LABELS, (
        f"{where}: self-hosted labels are {routing['labels']}, want {SELF_HOSTED_LABELS}"
    )
    assert routing["fallback"] == FALLBACK, (
        f"{where}: the fallback runner is {routing['fallback']!r}, want {FALLBACK!r}"
    )
    return routing


def github_hosted_runner(runs_on, where):
    """The label a job runs on when it is not routed to the self-hosted runner.

    A plain label is returned as it is. The routing expression is checked
    (`assert_guarded_routing`) and its fallback returned. Anything else fails:
    a list, another expression, or a plain label that is a self-hosted one.
    """
    assert isinstance(runs_on, str), f"{where}: runs-on is not a string: {runs_on!r}"
    if "${{" not in runs_on:
        for word in SELF_HOSTED_WORDS:
            assert word not in runs_on, f"{where}: runs-on names a self-hosted runner outright: {runs_on!r}"
        return runs_on
    return assert_guarded_routing(runs_on, where)["fallback"]


def step_kind(step):
    """A short name for a step: `target-dir`, the action it uses (no version), or its name."""
    if is_target_dir_step(step):
        return "target-dir"
    uses = str(step.get("uses", ""))
    if uses:
        return uses.split("@", 1)[0]
    return str(step.get("name", "")).strip()


def is_target_dir_step(step):
    """The step that points cargo at the persistent target dir on the self-hosted runner."""
    return (
        str(step.get("if", "")).strip() == TARGET_DIR_STEP_IF
        and str(step.get("run", "")).strip() == TARGET_DIR_STEP_RUN
    )


def lane_run_steps(job):
    """A job's `run` steps, the self-hosted target-dir step left out.

    The suite guards hold their lane to ONE run step (the one that runs the
    suites and writes the receipt). The target-dir step is a second `run` that
    does not run on GitHub's runners at all, and only writes one line to
    $GITHUB_ENV on the self-hosted one; it is matched exactly, so no other
    step can hide here.
    """
    return [s for s in job["steps"] if "run" in s and not is_target_dir_step(s)]
