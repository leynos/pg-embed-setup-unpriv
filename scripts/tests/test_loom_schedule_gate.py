"""Drive the schedule gate's proof rule, request bounds and failure modes.

The gate decides whether the daily Loom lane pays for exploration. A bug in
either direction is expensive or silent: a wrong skip retires the only deep
model run, and a wrong explore merely repeats work. Every case below is a
canned history, so the suite needs no token, no network and no compilation,
and every case that must *not* skip is driven beside the one that must, so a
gate that always skips -- or never does -- fails here rather than in a run.

The cases are synthetic. The evidence that the gate behaves in a real
scheduled run is collected from GitHub's own runs, not from this file.

Publishing, the HTTP seam and the listing parser are held in
`test_loom_schedule_publish`.
"""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

# The scripts are not a package: they are importable only after the path
# insertion above, so these imports cannot precede it.
import loom_schedule_gate  # noqa: E402
from loom_fetch import Fetched  # noqa: E402
from loom_history import History, MAX_RUNS  # noqa: E402

from loom_history_fakes import (  # noqa: E402
    MODEL_STEP,
    OTHER_SHA,
    RUN_LINK,
    SHA,
    Canned,
    decide,
    fetch,
    history,
    jobs,
    listing,
    model_step,
    run_entry,
)

# --- The four outcomes the issue names, each with its opposite --------------


def test_an_unchanged_sha_with_a_prior_scheduled_success_is_skipped() -> None:
    """The proof case: a completed schedule run whose model step succeeded."""
    seam = Canned(
        {
            "/jobs": model_step("success"),
            "/runs?": listing(run_entry(49142636086)),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is False, "a proven SHA must not explore again"
    assert SHA in verdict.reason, "the skip must name the commit it skipped"
    assert RUN_LINK in verdict.reason, "the skip must link the qualifying run"


def test_a_new_sha_runs() -> None:
    """A listing that reports no run for this commit is no proof."""
    seam = Canned({"/runs?": listing()})

    verdict = decide(seam, OTHER_SHA)

    assert verdict.explore is True, "a commit with no history must explore"
    assert OTHER_SHA in verdict.reason, "the reason must name the commit"


def test_a_first_run_with_no_listing_at_all_runs() -> None:
    """Before any scheduled run exists, the very first one explores."""
    seam = Canned({"/runs?": listing()})

    verdict = decide(seam)

    assert verdict.explore is True, "an unproven SHA must explore"


@pytest.mark.parametrize(
    ("status", "conclusion"),
    [
        pytest.param("completed", "failure", id="failed"),
        pytest.param("completed", "cancelled", id="cancelled"),
        pytest.param("in_progress", None, id="still-running"),
        pytest.param("queued", None, id="queued"),
    ],
)
def test_a_failed_cancelled_or_incomplete_run_explores_again(
    status: str, conclusion: str | None
) -> None:
    """A run that is not a completed success cannot vouch for a later one."""
    seam = Canned(
        {
            "/jobs": model_step("success"),
            "/runs?": listing(
                run_entry(outcome=(status, conclusion))
            ),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is True, "an unfinished or failed run is not proof"


@pytest.mark.parametrize(
    "outcome",
    [
        pytest.param("skipped", id="the-step-was-skipped"),
        pytest.param("cancelled", id="the-step-was-cancelled"),
        pytest.param("failure", id="the-step-failed"),
    ],
)
def test_a_green_run_whose_model_step_did_not_succeed_explores(
    outcome: str,
) -> None:
    """The issue's sharpest case: a green workflow proves nothing on its own."""
    seam = Canned(
        {
            "/jobs": model_step(outcome),
            "/runs?": listing(run_entry(outcome=("completed", "success"))),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is True, (
        "a run whose model step was skipped, cancelled or failed executed no "
        "model and must not be read as proof"
    )


def test_a_run_whose_jobs_omit_the_model_step_explores() -> None:
    """A missing step is a missing receipt, not a passing one."""
    seam = Canned(
        {
            "/jobs": jobs({"name": "Set up job", "conclusion": "success"}),
            "/runs?": listing(run_entry()),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is True, "this case must explore"


def test_a_run_failing_after_its_models_passed_explores() -> None:
    """The run's own conclusion gates the step: a failed attempt is an attempt.

    The issue says to explore again after a failed attempt on the same SHA.
    The listing's conclusion is therefore required as well as the step's, and
    a step that succeeded inside a run that then failed is not enough.
    """
    seam = Canned(
        {
            "/jobs": model_step("success"),
            "/runs?": listing(run_entry(outcome=("completed", "failure"))),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is True, "the run itself must have succeeded"


@pytest.mark.parametrize(
    ("event", "label"),
    [
        pytest.param("pull_request", "pr", id="a-pull-request"),
        pytest.param("workflow_dispatch", "manual", id="a-manual-dispatch"),
    ],
)
def test_a_pull_request_or_manual_run_is_never_proof(event: str, label: str) -> None:
    """Only a schedule event is read as proof, even with a perfect history."""
    seam = Canned(
        {
            "/jobs": model_step("success"),
            "/runs?": listing(run_entry(event=event)),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is True, f"a {label} run must not satisfy the schedule"


def test_a_manual_or_pr_trigger_does_not_consult_the_history() -> None:
    """The gate leaves those triggers alone, and makes no request for them."""
    seam = Canned({})

    verdict = loom_schedule_gate.guarded_decide(history(seam), SHA, "workflow_dispatch")

    assert verdict.explore is True, "this case must explore"
    assert seam.calls == [], "an unchanged trigger must not spend an API call"


# --- Availability, ambiguity and bounds ------------------------------------


@pytest.mark.parametrize(
    ("answer", "fragment"),
    [
        pytest.param(fetch({"workflow_runs": []}, status=401), "401", id="unauthorised"),
        pytest.param(fetch({"workflow_runs": []}, status=403), "403", id="forbidden"),
        pytest.param(fetch({"workflow_runs": []}, status=404), "404", id="not-found"),
        pytest.param(fetch({"workflow_runs": []}, status=500), "500", id="server-error"),
        pytest.param(Fetched(200, None), "unreadable", id="not-json"),
        pytest.param(fetch({"runs": []}), "no-run-list", id="wrong-shape"),
        pytest.param(fetch({"workflow_runs": ["nope"]}), "bad-entry", id="bad-entry"),
    ],
)
def test_an_unavailable_or_ambiguous_history_explores_and_says_why(
    answer: Fetched, fragment: str
) -> None:
    """Every way the answer can be unusable must explore, with a reason."""
    seam = Canned({"/runs?": answer})

    verdict = decide(seam)

    assert verdict.explore is True, f"{fragment} must not produce a skip"
    assert "unavailable or ambiguous" in verdict.reason, (
        "the reason must say the check could not be trusted"
    )


def test_a_refused_request_explores_rather_than_raising() -> None:
    """An HTTP refusal is an answer the gate reports, not an exception."""
    seam = Canned({"/runs?": Fetched(502, None)})

    verdict = decide(seam)

    assert verdict.explore is True, "this case must explore"
    assert "502" in verdict.reason, "the reason must name the status"


def test_a_deadline_that_has_expired_stops_before_any_request() -> None:
    """The check is bounded: a spent deadline makes no call and explores."""
    seam = Canned({})
    expired = History(
        fetcher=seam,
        api="https://api.github.com",
        repository="loey/pg",
        deadline=0.0,
        clock=lambda: 1.0,
    )

    verdict = loom_schedule_gate.guarded_decide(expired, SHA, "schedule")

    assert verdict.explore is True, "this case must explore"
    assert "ran out of time" in verdict.reason, (
        "an expired check must say so in its reason"
    )
    assert seam.calls == [], "an expired check must not spend a request"


def test_a_multi_page_listing_is_cut_to_the_run_bound() -> None:
    """The per-run job reads are bounded by the listing's own page size."""
    seam = Canned(
        {
            "/jobs": model_step("failure"),
            "/runs?": listing(*[run_entry(index) for index in range(1, 8)]),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is True, "this case must explore"
    assert len([url for url in seam.calls if "/jobs" in url]) <= MAX_RUNS, (
        "the gate must not read more job listings than one page holds"
    )
    assert "per_page=5" in seam.calls[0], "the listing must ask for one page"


def test_the_listing_asks_for_one_commit_and_the_schedule_event() -> None:
    """The query is the bound: one commit, one event, one page."""
    seam = Canned({"/runs?": listing()})

    decide(seam, OTHER_SHA)

    (url,) = seam.calls
    assert "event=schedule" in url, "only scheduled runs can prove anything"
    assert f"head_sha={OTHER_SHA}" in url, "the event SHA is the only commit read"
    assert "/workflows/loom.yml/runs" in url, "only this workflow's runs are read"


def test_a_skipped_run_links_the_first_success_and_ignores_older_failures() -> None:
    """A newer success is proof even when an older attempt on the SHA failed."""
    seam = Canned(
        {
            "/jobs": model_step("success"),
            "/runs?": listing(
                run_entry(10, outcome=("completed", "success")),
                run_entry(9, outcome=("completed", "failure")),
            ),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is False, "the newer success is the receipt"
    assert "runs/10" in verdict.reason, "the newest qualifying run must be named"


def test_the_job_read_names_the_qualifying_run_and_its_latest_attempt() -> None:
    """The job listing is read for the run that proved the SHA, latest attempt.

    The run listing hands back every scheduled run of the commit. The job
    read must follow the *qualifying* one, not merely the newest, and ask for
    its latest attempt: a re-run replaces the original attempt's evidence.
    """
    seam = Canned(
        {
            "/jobs": model_step("success"),
            "/runs?": listing(
                run_entry(20, outcome=("completed", "failure")),
                run_entry(19, outcome=("completed", "success")),
            ),
        }
    )

    decide(seam)

    job_calls = [url for url in seam.calls if "/jobs" in url]
    assert len(job_calls) == 1, "only the green run is worth a job read"
    assert "/actions/runs/19/attempts/" in job_calls[0], (
        "the job read must follow the qualifying run, not the newest"
    )
    assert "/attempts/1/jobs" in job_calls[0], (
        "the job read must name the run's own attempt, not merely the latest"
    )
