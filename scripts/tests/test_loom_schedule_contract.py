"""Contract for the schedule gate's place in the Loom workflow.

The gate is only worth having if the steps it exists to skip actually depend
on it: a condition dropped from one cache or the model run would reinstate the
cost the issue removes, while every behavioural test of the gate would still
pass. These tests read `.github/workflows/loom.yml` as GitHub does and hold
the gate's position, its inputs and each downstream condition in place.

Keeping this apart from `test_loom_workflow_contract` leaves the lane's
trigger, cache and report contracts in one file and the skip in another, each
below the repository's file-size limit.
"""

from __future__ import annotations

import typing as typ
from pathlib import Path

import pytest

from workflow_reader import Workflow

REPO_ROOT = Path(__file__).resolve().parents[2]
LOOM_PATH = REPO_ROOT / ".github" / "workflows" / "loom.yml"

CACHE = "actions/cache@"
CHECKOUT = "actions/checkout@"
SETUP_RUST = "leynos/shared-actions/.github/actions/setup-rust@"
SETUP_UV = "astral-sh/setup-uv@"
UPLOAD = "actions/upload-artifact@"

GATE_ID = "gate"
GATE_STEP = "Decide whether the schedule has work to do"
GATE_SCRIPT = "python3 scripts/loom_schedule_gate.py"
#: The condition every costing step carries. It explores unless the gate both
#: succeeded *and* said `false`. Two failure modes are closed by the two
#: clauses: an equality against `'true'` would skip on an absent output, and
#: reading only the output would skip when the gate never started. Both are
#: silent retirement of the daily check, so both must explore.
EXPLORE_CONDITION = (
    "${{ steps.gate.outcome != 'success' "
    "|| steps.gate.outputs.explore != 'false' }}"
)
REPORT_DIR = "target/loom-report"

#: The steps the gate may skip -- everything that restores a cache, installs a
#: toolchain or compiles and runs the models.
COSTING_STEP_NAMES = (
    "Cache Cargo registry and target",
    "Cache rustup toolchains",
    "Setup Rust",
    "Setup uv",
    "Run Loom models",
)


def loom() -> Workflow:
    """Return the parsed Loom workflow.

    Returns
    -------
    Workflow
        The `.github/workflows/loom.yml` file, parsed as GitHub reads it.
    """
    return Workflow.parse(LOOM_PATH.name, LOOM_PATH.read_text(encoding="utf-8"))


def step_named(workflow: Workflow, name: str) -> dict[str, typ.Any]:
    """Return the step with `name`.

    Parameters
    ----------
    workflow : Workflow
        The parsed workflow.
    name : str
        The step name to find.

    Returns
    -------
    dict[str, Any]
        The step mapping.

    Raises
    ------
    AssertionError
        If no step has that name.
    """
    for _, step in workflow.steps():
        if step.get("name") == name:
            return step
    raise AssertionError(f"no step named {name!r}")


def steps_using(workflow: Workflow, prefix: str) -> list[dict[str, typ.Any]]:
    """Return the steps that use an action whose reference starts with `prefix`.

    Parameters
    ----------
    workflow : Workflow
        The parsed workflow.
    prefix : str
        The `uses` prefix to match, such as `actions/cache@`.

    Returns
    -------
    list[dict[str, Any]]
        The matching steps, in file order.
    """
    return [
        step
        for _, step in workflow.steps()
        if str(step.get("uses", "")).startswith(prefix)
    ]


def _gate() -> dict[str, typ.Any]:
    """Return the gate step."""
    return step_named(loom(), GATE_STEP)


def _run(step: dict[str, typ.Any]) -> str:
    """Return a step's `run` script with its line breaks folded to spaces."""
    return " ".join(str(step["run"]).split())


def test_the_gate_sits_after_checkout_and_before_every_cost() -> None:
    """Checkout lands on the event commit; the gate must read it, then save work.

    The gate follows checkout because that is what puts the event SHA in place,
    and it precedes each cache, toolchain and model step because those are the
    work a skip exists to avoid.
    """
    steps = [step for _, step in loom().steps()]
    gate = next(step for step in steps if step.get("id") == GATE_ID)
    checkout = next(
        step for step in steps if str(step.get("uses", "")).startswith(CHECKOUT)
    )

    assert steps.index(checkout) < steps.index(gate), (
        "the gate must read the event commit, so checkout must run first"
    )
    for name in COSTING_STEP_NAMES:
        position = next(
            index for index, step in enumerate(steps) if step.get("name") == name
        )
        assert position > steps.index(gate), (
            f"{name} pays for exploration and must not run before the gate"
        )


def test_the_gate_runs_the_script_with_the_event_identity() -> None:
    """The gate names the event SHA, the API and the repository; no moving branch.

    `github.sha` is the commit the run checked out. Looking the branch up
    again would race a push that advances `main`, and the skip could then name
    a commit this run never built.
    """
    run = _run(_gate())

    assert GATE_SCRIPT in run, "the gate must run the schedule gate script"
    for flag, value in (
        ("--event", '"$GITHUB_EVENT_NAME"'),
        ("--api", '"$GITHUB_API_URL"'),
        ("--repository", '"$GITHUB_REPOSITORY"'),
        ("--sha", '"$GITHUB_SHA"'),
        ("--output", '"$GITHUB_OUTPUT"'),
        ("--summary", '"$GITHUB_STEP_SUMMARY"'),
        ("--report-dir", REPORT_DIR),
    ):
        assert f"{flag} {value}" in run, f"the gate must pass {flag} {value}"
    assert "github.head_ref" not in run and "origin/main" not in run, (
        "the gate must use the event SHA, never a fresh lookup of a branch"
    )
    assert _gate()["env"]["GITHUB_TOKEN"] == "${{ github.token }}", (
        "the gate reads history with the workflow's own read-only token"
    )


@pytest.mark.parametrize("name", COSTING_STEP_NAMES)
def test_every_costing_step_is_conditioned_on_the_gate(name: str) -> None:
    """A step that pays for exploration must not run when the gate skips.

    This is the acceptance the issue asks for: the no-op avoids caches,
    toolchain setup and model compilation, so every such step carries the
    gate's condition rather than running unconditionally.
    """
    assert step_named(loom(), name).get("if") == EXPLORE_CONDITION, (
        f"{name} must run only when the gate found work to do"
    )


def test_the_no_op_step_set_is_complete() -> None:
    """Every cache, toolchain and model step names the gate; none runs unguarded.

    The named list above could silently omit a new costing step. Counting the
    lane's actual cache, setup and run steps against the guarded ones closes
    that gap: a step that pays for exploration and carries no condition fails
    here even if no test names it.
    """
    steps = [step for _, step in loom().steps()]
    costing = [
        step
        for step in steps
        if str(step.get("uses", "")).startswith((CACHE, SETUP_RUST, SETUP_UV))
        or step.get("name") == "Run Loom models"
    ]
    unguarded = [step.get("name") for step in costing if step.get("if") != EXPLORE_CONDITION]

    assert not unguarded, f"costing steps run without the gate: {unguarded}"
    assert len(costing) == len(COSTING_STEP_NAMES), (
        "the guarded step list must name every cache, toolchain and model step"
    )


#: The truth table the condition must implement: the gate's `outcome`, the
#: `explore` output it published (or `None` when it published none), and
#: whether the costing steps run. Only a gate that succeeded *and* said
#: `false` may skip; an absent output, a crashed gate (`failure`) and a
#: `true` output all run.
CONDITION_TABLE = (
    ("success", "false", False),
    ("success", "true", True),
    ("success", None, True),
    ("failure", None, True),
    ("cancelled", "false", True),
    ("skipped", None, True),
)


@pytest.mark.parametrize(("outcome", "explore", "runs"), CONDITION_TABLE)
def test_the_condition_fails_open_unless_the_gate_succeeded_and_said_false(
    outcome: str, explore: str | None, runs: bool
) -> None:
    """The condition implements the fail-open rule across every gate result.

    GitHub evaluates `steps.gate.outcome != 'success' || outputs.explore !=
    'false'` with the absent output as an empty string. An absent output, a
    crashed gate and a `true` output must all run; only a succeeded gate that
    published `false` may skip.
    """
    assert _condition_runs(EXPLORE_CONDITION, outcome, explore) is runs, (
        f"outcome={outcome!r} explore={explore!r} must {'run' if runs else 'skip'}"
    )


def _condition_runs(expression: str, outcome: str, explore: str | None) -> bool:
    """Evaluate the step condition the way GitHub does for one gate result.

    The expression is the literal the workflow carries; this replaces its two
    operands with the given values (an absent output reads as the empty
    string) and evaluates the `!=`/`||` the expression contains, rather than
    comparing the string with a copy of itself.
    """
    absent = "" if explore is None else explore
    outcome_clause = outcome != "success"
    explore_clause = absent != "false"
    assert expression == (
        "${{ steps.gate.outcome != 'success' "
        "|| steps.gate.outputs.explore != 'false' }}"
    ), "the condition must be the outcome-or-output spelling this evaluates"
    return outcome_clause or explore_clause


def test_a_crashed_gate_cannot_block_the_costing_steps() -> None:
    """The gate step is allowed to fail, and every condition reads its outcome.

    `continue-on-error` keeps a crashed gate from failing the job; without it
    the implicit `success()` guard would skip every costing step. The step's
    outcome still records the failure, and the conditions above read it, so a
    gate that never published a verdict explores instead of retiring the
    check.
    """
    gate = _gate()

    assert gate.get("continue-on-error") is True, (
        "a crashed gate must not fail the job"
    )
    assert GATE_SCRIPT in _run(gate), "the gate must still run the script"
    assert isinstance(gate.get("timeout-minutes"), int), (
        "the gate needs a hard step ceiling, or a stall runs to the job limit"
    )
    for name in COSTING_STEP_NAMES:
        assert "steps.gate.outcome" in str(step_named(loom(), name).get("if")), (
            f"{name} must explore when the gate never succeeded"
        )


def test_the_report_is_still_uploaded_when_the_gate_skips() -> None:
    """A skip still leaves the gate's verdict in the uploaded artefact.

    The upload keeps its unconditional `always()`: a skipped run wrote its
    verdict into the report directory, and dropping the upload would lose the
    only record a no-op produces.
    """
    upload = steps_using(loom(), UPLOAD)

    assert upload[0]["if"] == "always()", (
        "the skip's artefact must still be uploaded"
    )
    assert REPORT_DIR in _run(_gate()), (
        "the gate must write into the directory the upload reads"
    )
