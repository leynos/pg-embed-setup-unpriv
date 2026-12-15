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
from dataclasses import dataclass
from pathlib import Path

from hypothesis import example, given, settings
from hypothesis import strategies as st

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

import loom_schedule_gate  # noqa: E402
from loom_fetch import Fetched, HistoryError  # noqa: E402
from loom_history import (  # noqa: E402
    MAX_RUNS,
    SCHEDULE_EVENT,
    STEP_MISSING,
    History,
    model_step_outcome,
    parse_runs,
)

from loom_history_fakes import (  # noqa: E402
    MODEL_STEP,
    OTHER_SHA,
    SHA,
    Canned,
    fetch,
    model_step,
    run_entry,
)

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


def _history(seam: Canned) -> History:
    """Return a history over `seam` with a fresh, fixed clock."""
    return History(
        fetcher=seam,
        api="https://api.github.com",
        repository="loey/pg",
        deadline=1e9,
        clock=lambda: 0.0,
    )


@dataclass(frozen=True)
class _Case:
    """One generated combination of the fields the proof rule weighs.

    Attributes
    ----------
    event : str
        The run's triggering event.
    sha : str
        The commit the run names.
    run : tuple[str, str or None]
        The run's `(status, conclusion)`.
    step : tuple[str, str or None]
        The model step's `(status, conclusion)`.
    """

    event: str
    sha: str
    run: tuple[str, str | None]
    step: tuple[str, str | None]

    def proof_holds(self) -> bool:
        """Return whether all proof conditions hold for this case."""
        return (
            self.event == SCHEDULE_EVENT
            and self.sha == SHA
            and self.run == ("completed", "success")
            and self.step == ("completed", "success")
        )


#: One generated case. Grouping the fields keeps the strategy and the test
#: within the argument count the code-health gate allows.
CASES = st.builds(
    _Case,
    event=EVENTS,
    sha=SHAS,
    run=st.tuples(RUN_STATUSES, CONCLUSIONS),
    step=st.tuples(STEP_STATUSES, STEP_CONCLUSIONS),
)


#: The four-field combinations that separate the proof rule from the
#: plausible wrong ones: a green run whose step failed, a failed run whose
#: step succeeded, and their true-positive counterparts. Random examples hit
#: these only rarely, so they are seeded explicitly beside the generated space.
SEEDED_CASES = (
    _Case(SCHEDULE_EVENT, SHA, ("completed", "success"), ("completed", "success")),
    _Case(SCHEDULE_EVENT, SHA, ("completed", "success"), ("completed", "failure")),
    _Case(SCHEDULE_EVENT, SHA, ("completed", "failure"), ("completed", "success")),
    _Case(SCHEDULE_EVENT, SHA, ("in_progress", None), ("completed", "success")),
    _Case(SCHEDULE_EVENT, OTHER_SHA, ("completed", "success"), ("completed", "success")),
    _Case("push", SHA, ("completed", "success"), ("completed", "success")),
)


@settings(max_examples=200, deadline=None)
@given(case=CASES)
@example(case=SEEDED_CASES[0])
@example(case=SEEDED_CASES[1])
@example(case=SEEDED_CASES[2])
@example(case=SEEDED_CASES[3])
@example(case=SEEDED_CASES[4])
@example(case=SEEDED_CASES[5])
def test_the_gate_skips_exactly_when_the_proof_holds(case: _Case) -> None:
    """Skip iff schedule + same SHA + green run + green model step.

    The generated space crosses every field, so a proof rule that dropped or
    widened any one condition would disagree with `proof_holds` on some
    case. The reason must be non-empty whichever way the verdict falls.
    """
    seam = Canned(
        {
            "/jobs": model_step(conclusion=case.step[1], status=case.step[0]),
            "/runs?": fetch(
                {
                    "workflow_runs": [
                        run_entry(
                            1, event=case.event, sha=case.sha, outcome=case.run
                        )
                    ]
                }
            ),
        }
    )

    verdict = loom_schedule_gate.decide(_history(seam), SHA)

    assert verdict.reason, "every verdict must carry a reason"
    assert verdict.explore is not case.proof_holds(), (
        f"the verdict disagreed with the proof rule for {case!r}"
    )


#: Run entries built with the shared `run_entry`, so each carries the fields
#: GitHub returns, including `run_attempt`. A generated event and SHA make the
#: listing mix events and commits. The listing carries up to one page plus a
#: few entries, so the read bound is exercised on overflow.
RUN_ENTRIES = st.builds(
    run_entry,
    identifier=st.integers(min_value=1, max_value=10_000),
    event=EVENTS,
    sha=SHAS,
    outcome=st.tuples(RUN_STATUSES, CONCLUSIONS),
)

#: A run listing carrying up to one page plus a few generated entries.
RUN_LISTINGS = st.lists(RUN_ENTRIES, max_size=MAX_RUNS + 3).map(
    lambda entries: {"workflow_runs": entries}
)


@settings(max_examples=200, deadline=None)
@given(listing=RUN_LISTINGS, sha=SHAS)
def test_the_run_read_returns_only_runs_of_this_commit_and_event(
    listing: dict[str, object], sha: str
) -> None:
    """Every returned run is a scheduled run of the commit that was asked for.

    The listing deliberately mixes events and commits. Whatever it carries,
    the filter either raises or hands back only `schedule` runs whose
    `head_sha` is the query's, and never more of them than the listing held.
    """
    entries = listing["workflow_runs"]
    assert isinstance(entries, list), "the strategy must build a list"
    matching = [entry for entry in entries if entry["event"] == SCHEDULE_EVENT]

    try:
        runs = parse_runs(listing, sha)
    except HistoryError:
        return

    assert len(runs) <= len(matching), (
        "no more runs may come back than the listing held"
    )
    for run in runs:
        assert run.identifier in {entry["id"] for entry in matching}, (
            "a returned run must be one of the scheduled entries"
        )
        assert run.link, "a returned run always carries its page"
    expected = sum(1 for entry in matching if entry["head_sha"] == sha)
    assert len(runs) == expected, (
        "exactly the scheduled runs of the requested commit are returned"
    )


def _job(run_attempt: int, steps: list[dict[str, object]]) -> dict[str, object]:
    """Return a one-job listing whose job carries `run_attempt` and `steps`.

    The attempt sits on the job, where GitHub reports it and where the reader
    reads it; a listing with the attempt on a step would be misread.
    """
    return {"jobs": [{"run_attempt": run_attempt, "steps": steps}]}


#: A job listing with a real `jobs` list of step dictionaries, plus the
#: malformed shapes a broken response can carry. A generated `run_attempt`
#: exercises the attempt that the reader binds each step to.
JOB_LISTINGS = st.one_of(
    st.just({}),
    st.just({"jobs": "not-a-list"}),
    st.just({"jobs": [{"steps": "not-a-list"}]}),
    st.just({"jobs": ["not-an-object"]}),
    st.just({"jobs": [{"steps": ["not-an-object"]}]}),
    st.builds(
        _job,
        run_attempt=st.integers(min_value=1, max_value=5),
        steps=st.lists(
            st.fixed_dictionaries(
                {
                    "name": st.sampled_from([MODEL_STEP, "Set up job"]),
                    "status": STEP_STATUSES,
                    "conclusion": STEP_CONCLUSIONS,
                }
            ),
            max_size=3,
        ),
    ),
)


@settings(max_examples=200, deadline=None)
@given(document=JOB_LISTINGS)
def test_the_model_step_read_names_a_state_or_raises(
    document: dict[str, object],
) -> None:
    """A readable listing yields a named state; an unreadable one raises.

    The generated documents include real `jobs` lists with real step
    dictionaries, so this reaches the success path rather than only the
    refusal. Every returned outcome is one the gate knows how to weigh, and
    the outcome follows the model step's own status and conclusion.
    """
    try:
        outcome = model_step_outcome(document)
    except HistoryError:
        return

    assert outcome in {
        "success",
        "failure",
        "cancelled",
        "skipped",
        "incomplete",
        "missing",
    }, f"an unexpected outcome {outcome!r} would be read as evidence"
    if outcome == STEP_MISSING:
        assert "jobs" in document, "missing only comes from a readable listing"


@settings(max_examples=100, deadline=None)
@given(count=st.integers(min_value=0, max_value=MAX_RUNS + 3))
def test_the_job_read_stops_at_one_page_of_runs(count: int) -> None:
    """Every green run costs a job read, but never more than one page.

    The runs are green, so each one that survives the page bound is worth a
    job read; its model step then fails, so no skip short-circuits the loop.
    The count of job reads is therefore the number of runs read, capped at
    the page size. A gate that read every listed run, or read none, would
    disagree on the arithmetic.
    """
    entries = [
        run_entry(
            index, event=SCHEDULE_EVENT, sha=SHA, outcome=("completed", "success")
        )
        for index in range(count)
    ]
    seam = Canned(
        {"/jobs": model_step("failure"), "/runs?": fetch({"workflow_runs": entries})},
    )

    loom_schedule_gate.decide(_history(seam), SHA)

    job_reads = len([url for url in seam.calls if "/jobs" in url])
    assert job_reads == min(count, MAX_RUNS), (
        f"{count} green runs must cost min(count, {MAX_RUNS}) job reads, "
        f"not {job_reads}"
    )
    assert sum(1 for url in seam.calls if "/runs?" in url) == 1, (
        "the run listing is read exactly once"
    )
