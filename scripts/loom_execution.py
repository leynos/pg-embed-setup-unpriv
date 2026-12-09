"""Execute one Loom model and classify its single outcome.

`loom_runner` orchestrates a run: it builds the test binary, discovers the
inventory, validates the manifest, and writes the summaries. This module owns
the per-model step inside that run: the deadline arithmetic, the child
process, the log the child wrote, and the one outcome the run records for it.
Keeping the classification here lets the runner read as the sequence of stages
it performs, and keeps each module below the repository's file-size limit.

A pass means the model explored completely within the stated bounds. It is not
a proof for schedules outside those bounds.

Examples
--------
>>> classify("", 0, True, "a::b", "pr")
'timeout'
>>> classify("Model exceeded maximum number of branches", 101, False, "a::b", "pr")
'branch_limit'
"""

from __future__ import annotations

import time
import typing as typ
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path

from loom_manifest import Model
from loom_process import Runner, log_name, model_command
from loom_report import (
    BRANCH_LIMIT_TEXT,
    EffectiveSettings,
    ModelResult,
    failure_tail,
    parse_marker,
    settings_from_marker,
)

#: Written as the log and failure tail of a model the run budget never reached.
BUDGET_EXHAUSTED: typ.Final = (
    "the aggregate run budget was exhausted before this model started"
)


def marker_positions(output: str) -> tuple[int, int] | None:
    """Return the line numbers of the single start and complete markers."""
    starts: list[int] = []
    completes: list[int] = []
    for index, line in enumerate(output.splitlines()):
        fields = parse_marker(line)
        if fields is None:
            continue
        (starts if fields["kind"] == "start" else completes).append(index)
    if len(starts) != 1 or len(completes) != 1:
        return None
    return starts[0], completes[0]


def markers_agree(output: str, name: str, profile: str) -> bool:
    """Return whether both markers name `name` and `profile`, in order."""
    positions = marker_positions(output)
    if positions is None or positions[0] >= positions[1]:
        return False
    markers = [fields for line in output.splitlines() if (fields := parse_marker(line))]
    return all(
        marker.get("test") == name and marker.get("profile") == profile
        for marker in markers
    )


def libtest_passed(output: str, name: str) -> bool:
    """Return whether libtest ran exactly one test and it passed.

    `--nocapture` lets the model's markers interleave with libtest's progress
    line, so the result word is not always on the `test <name> ...` line. The
    line prefix and the summary's `1 passed; 0 failed` together prove that the
    named test was the one that ran and that it passed.
    """
    lines = [line.strip() for line in output.splitlines()]
    executed = [line for line in lines if line.startswith(f"test {name} ...")]
    summary = [
        line
        for line in lines
        if line.startswith("test result: ok. 1 passed; 0 failed;")
    ]
    return len(executed) == 1 and len(summary) == 1


def classify(
    output: str,
    exit_code: int,
    timed_out: bool,
    name: str,
    profile: str,
) -> str:
    """Return the single outcome for one model run.

    Parameters
    ----------
    output : str
        The captured standard output and standard error of the model.
    exit_code : int
        The process exit code, negative when a signal ended it.
    timed_out : bool
        Whether the deadline killed the model.
    name : str
        The model's full libtest name, which the markers must repeat.
    profile : str
        The profile the runner asked for, which the markers must repeat.

    Returns
    -------
    str
        One of `timeout`, `branch_limit`, `failed`, `incomplete` or `passed`,
        decided in that priority order.

    Examples
    --------
    >>> classify("", 0, True, "a::b", "pr")
    'timeout'
    >>> classify("Model exceeded maximum number of branches", 101, False, "a::b", "pr")
    'branch_limit'
    >>> classify("", 1, False, "a::b", "pr")
    'failed'
    >>> classify("", 0, False, "a::b", "pr")
    'incomplete'
    """
    if timed_out:
        return "timeout"
    if BRANCH_LIMIT_TEXT in output:
        return "branch_limit"
    if exit_code != 0:
        return "failed"
    if not markers_agree(output, name, profile):
        return "incomplete"
    if not libtest_passed(output, name):
        return "incomplete"
    return "passed"


def budget_exhausted(model: Model, log: str, logs: Path) -> ModelResult:
    """Record a model the aggregate budget did not leave time to run."""
    (logs / log).write_text(BUDGET_EXHAUSTED + "\n", encoding="utf-8")
    return ModelResult(
        name=model.name,
        suite=model.suite,
        spawned_threads=model.spawned_threads,
        context_threads=model.context_threads,
        outcome="timeout",
        duration_seconds=0.0,
        exit_code=None,
        log=f"logs/{log}",
        failure_tail=BUDGET_EXHAUSTED,
        started=False,
    )


def run_model(
    model: Model,
    executable: Path,
    profile: str,
    ceiling: float,
    deadline: float,
    repo: Path,
    environment: Mapping[str, str],
    runner: Runner,
    logs: Path,
    clock: Callable[[], float] = time.monotonic,
) -> ModelResult:
    """Run one model within the profile's per-model and whole-run limits.

    The per-model ceiling bounds a single model; the aggregate deadline bounds
    the run, so a pathological profile still reaches summary writing before
    the workflow step ceiling cancels it. `clock` is the monotonic reading the
    deadline and duration use; the tests pass their own so they never replace
    a module global.
    """
    log = log_name(model.name)
    remaining = deadline - clock()
    if remaining <= 0:
        return budget_exhausted(model, log, logs)
    started = clock()
    completed = runner(
        model_command(executable, model.name),
        repo,
        environment,
        min(remaining, ceiling),
    )
    duration = clock() - started
    output = completed.stdout + completed.stderr
    if not completed.reaped:
        output += (
            "\nloom_runner: the model process could not be reaped after SIGKILL\n"
        )
    (logs / log).write_text(output, encoding="utf-8")
    outcome = classify(
        output, completed.returncode, completed.timed_out, model.name, profile
    )
    return ModelResult(
        name=model.name,
        suite=model.suite,
        spawned_threads=model.spawned_threads,
        context_threads=model.context_threads,
        outcome=outcome,
        duration_seconds=duration,
        exit_code=None if completed.timed_out else completed.returncode,
        log=f"logs/{log}",
        failure_tail="" if outcome == "passed" else failure_tail(output),
    )


def settings_from_output(output: str) -> EffectiveSettings | None:
    """Return the settings the first start marker reported, if any.

    A truncated or foreign marker is skipped rather than raising: the report
    must still be written after every model has run.
    """
    for line in output.splitlines():
        fields = parse_marker(line)
        if fields is None or fields["kind"] != "start":
            continue
        try:
            return settings_from_marker(fields)
        except (KeyError, ValueError):
            continue
    return None


def settings_from_logs(logs: Path, models: Sequence[Model]) -> EffectiveSettings:
    """Return the settings any model reported, or a sentinel when none did.

    A model killed before it printed its start marker leaves the bounds
    unknown; the report says so rather than inventing them.
    """
    for model in models:
        settings = settings_from_output(
            (logs / log_name(model.name)).read_text(encoding="utf-8")
        )
        if settings is not None:
            return settings
    return EffectiveSettings(
        0, 0, None, "unknown", "unknown", "unknown", known=False
    )
