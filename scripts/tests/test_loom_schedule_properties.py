"""Properties of the schedule gate's proof rule and fail-open parsing.

The examples in `test_loom_schedule_gate.py` pin the cases the issue names.
These properties generate the space between them: every combination of
event, run outcome and model-step outcome, and arbitrary malformed JSON
handed to the reader. The invariant under test is one line of policy:

    The gate skips only when a scheduled run on this exact commit both
    completed successfully and finished its model step successfully;
    otherwise it explores, and always with a reason.

A table can be complete for the cases someone thought of; a property can
also find the combination they did not.
"""

from __future__ import annotations

import sys
import typing as typ
from pathlib import Path

from hypothesis import given, settings
from hypothesis import strategies as st

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

import loom_schedule_gate  # noqa: E402
from loom_fetch import Fetched, HistoryError  # noqa: E402
from loom_history import (  # noqa: E402
    MAX_RUNS,
    SCHEDULE_EVENT,
    History,
    model_step_outcome,
    parse_runs,
)

SHA = "8b98fd498004d565c487700d39141edfd6b7dfba"
OTHER_SHA = "7a99c522f5270000000000000000000000000000"
MODEL_STEP = "Run Loom models"

#: Every event the workflow can carry, plus a few that name no trigger at all.
EVENTS = st.sampled_from(["schedule", "push", "pull_request", "workflow_dispatch", "x"])

#: A run status GitHub reports, or one it never would.
RUN_STATUSES = st.sampled_from(["completed", "in_progress", "queued", "x"])

#: A run conclusion, including `None` while a run has not finished.
CONCLUSIONS = st.sampled_from(["success", "failure", "cancelled", "skipped", None, "x"])

#: A step status, including the ones that mean "not finished yet".
STEP_STATUSES = st.sampled_from(["completed", "in_progress", "queued", "x"])

#: A step conclusion, or `None` when the step has not concluded.
STEP_CONCLUSIONS = st.sampled_from(
    ["success", "failure", "cancelled", "skipped", None, "x"]
)

#: A commit identifier: the one under test, another, or something else.
SHAS = st.sampled_from([SHA, OTHER_SHA, "", "deadbeef"])


def _run_entry(
    event: str,
    sha: str,
    run_status: str,
    run_conclusion: str | None,
    identifier: int,
) -> dict[str, object]:
    """Return one listing entry with the generated fields."""
    return {
        "id": identifier,
        "event": event,
        "head_sha": sha,
        "status": run_status,
        "conclusion": run_conclusion,
        "html_url": f"https://example.test/runs/{identifier}",
    }


def _job_listing(step_status: str, step_conclusion: str | None) -> dict[str, object]:
    """Return a job listing whose model step has the generated outcome."""
    return {
        "jobs": [
            {
                "steps": [
                    {"name": "Set up job", "status": "completed", "conclusion": "success"},
                    {
                        "name": MODEL_STEP,
                        "status": step_status,
                        "conclusion": step_conclusion,
                    },
                ]
            }
        ]
    }


class _Canned:
    """Answer a run listing and a job listing, and record the calls made."""

    def __init__(self, runs: object, jobs: object) -> None:
        """Build the seam from the two documents it will answer with."""
        self._runs = runs
        self._jobs = jobs
        self.calls: list[str] = []

    def __call__(self, url: str) -> Fetched:
        """Return whichever listing `url` asks for."""
        self.calls.append(url)
        if "/jobs" in url:
            return Fetched(200, self._jobs)
        return Fetched(200, self._runs)


def _history(seam: _Canned) -> History:
    """Return a history over `seam` with a fresh, fixed clock."""
    return History(
        fetcher=seam,
        api="https://api.github.com",
        repository="loey/pg",
        deadline=1e9,
        clock=lambda: 0.0,
    )


def _proof_holds(
    event: str,
    sha: str,
    run_status: str,
    run_conclusion: str | None,
    step_status: str,
    step_conclusion: str | None,
) -> bool:
    """Return whether all four proof conditions hold for one generated case."""
    return (
        event == SCHEDULE_EVENT
        and sha == SHA
        and run_status == "completed"
        and run_conclusion == "success"
        and step_status == "completed"
        and step_conclusion == "success"
    )


@settings(max_examples=200, deadline=None)
@given(
    event=EVENTS,
    sha=SHAS,
    run_status=RUN_STATUSES,
    run_conclusion=CONCLUSIONS,
    step_status=STEP_STATUSES,
    step_conclusion=STEP_CONCLUSIONS,
)
def test_the_gate_skips_exactly_when_the_proof_holds(
    event: str,
    sha: str,
    run_status: str,
    run_conclusion: str | None,
    step_status: str,
    step_conclusion: str | None,
) -> None:
    """Skip iff schedule + same SHA + green run + green model step.

    The generated space crosses every field, so a proof rule that dropped or
    widened any one condition would disagree with `_proof_holds` on some
    case. The reason must be non-empty whichever way the verdict falls.
    """
    seam = _Canned(
        {"workflow_runs": [_run_entry(event, sha, run_status, run_conclusion, 1)]},
        _job_listing(step_status, step_conclusion),
    )

    verdict = loom_schedule_gate.decide(_history(seam), SHA)

    assert verdict.reason, "every verdict must carry a reason"
    assert verdict.explore is not _proof_holds(
        event, sha, run_status, run_conclusion, step_status, step_conclusion
    ), f"event={event} sha={sha} run={(run_status, run_conclusion)} step={(step_status, step_conclusion)}"


@settings(max_examples=200, deadline=None)
@given(document=st.recursive(
    st.none()
    | st.booleans()
    | st.integers()
    | st.text(max_size=8)
    | st.lists(st.text(max_size=4), max_size=3),
    lambda children: st.dictionaries(
        st.sampled_from(["jobs", "workflow_runs", "status", "conclusion", "id"]),
        children,
        max_size=3,
    ),
    max_leaves=8,
))
def test_an_arbitrary_run_listing_either_supplies_runs_or_raises(
    document: object,
) -> None:
    """A listing never becomes a false skip, whatever shape it has.

    `parse_runs` either returns runs that genuinely match `event` and
    `head_sha`, or raises `HistoryError`. It never returns a run it could not
    read, so a malformed document cannot smuggle in a "proof".
    """
    try:
        runs = parse_runs(document, SHA)
    except HistoryError:
        return
    for run in runs:
        assert run.link, "a returned run always carries its page"
        assert isinstance(run.identifier, int)
        assert run.status


@settings(max_examples=200, deadline=None)
@given(document=st.recursive(
    st.none()
    | st.booleans()
    | st.integers()
    | st.text(max_size=8),
    lambda children: st.dictionaries(
        st.sampled_from(["jobs", "steps", "name", "status", "conclusion"]),
        children,
        max_size=3,
    ),
    max_leaves=8,
))
def test_an_arbitrary_job_listing_reads_or_raises_history_error(
    document: object,
) -> None:
    """The job read fails open too: an outcome, or the documented refusal.

    The outcome is either a named state or `missing` for a readable listing
    without the step. Anything it cannot read is a `HistoryError`, never a
    quiet `missing` that hides a malformed response.
    """
    try:
        outcome = model_step_outcome(document)
    except HistoryError:
        return
    assert outcome in {"success", "failure", "cancelled", "skipped", "incomplete", "missing"}


@settings(max_examples=100, deadline=None)
@given(count=st.integers(min_value=0, max_value=MAX_RUNS + 3))
def test_the_run_read_is_bounded_by_its_page(count: int) -> None:
    """One listing, one page: the gate never reads more runs than it asked for."""
    entries = [
        _run_entry("schedule", SHA, "completed", "failure", index)
        for index in range(count)
    ]
    seam = _Canned(
        {"workflow_runs": entries},
        _job_listing("success", "success"),
    )

    loom_schedule_gate.decide(_history(seam), SHA)

    assert len([url for url in seam.calls if "/jobs" in url]) <= MAX_RUNS, (
        "the job reads must not exceed the page the listing asked for"
    )
    assert sum(1 for url in seam.calls if "/runs?" in url) == 1, (
        "the run listing is read exactly once"
    )
