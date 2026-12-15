"""Drive the gate's fail-open reading of run and job listings.

The decision suite states the proof rule over well-formed answers. This
suite states what happens when the answer is not the shape the gate asked
for: a listing that cannot be read must explore and name the fault, rather
than quietly reporting an absent step. The two cases are deliberately kept
apart, because they mean opposite things.

The distinction the suite protects is the one the reader makes:

- A readable job listing whose jobs carry no model step is *data*: the step
  was absent, and the outcome is `missing`.
- A job listing that is not an object, carries no job list, or carries a
  malformed job or step is *a fault*: it raises, and the gate explores with a
  reason that names the unreadable listing.
"""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

from loom_history import MAX_RUNS  # noqa: E402
from loom_fetch import Fetched  # noqa: E402
from loom_history_fakes import (  # noqa: E402
    MODEL_STEP,
    SHA,
    Canned,
    decide,
    fetch,
    jobs,
    listing,
    run_entry,
)

# --- A malformed job listing is unreadable, not an absent step -------------


@pytest.mark.parametrize(
    ("document", "fragment"),
    [
        pytest.param(["nope"], "not-an-object", id="not-an-object"),
        pytest.param({"jobs": "nope"}, "no-job-list", id="no-job-list"),
        pytest.param({"jobs": ["nope"]}, "bad-job-entry", id="bad-job-entry"),
        pytest.param(
            {"jobs": [{"steps": "nope"}]}, "bad-step-list", id="bad-step-list"
        ),
        pytest.param(
            {"jobs": [{"steps": ["nope"]}]}, "bad-step-entry", id="bad-step-entry"
        ),
    ],
)
def test_an_unreadable_job_listing_explores_and_names_the_fault(
    document: object, fragment: str
) -> None:
    """A job listing that cannot be read is a refusal, not a missing step.

    The run listing already raises on the same kinds of malformation. If the
    job read instead reported `missing`, a broken response would be
    indistinguishable from a run that never carried the model step, and the
    reason would not say which of the two had happened.
    """
    seam = Canned({"/jobs": fetch(document), "/runs?": listing(run_entry(1))})

    verdict = decide(seam)

    assert verdict.explore is True, f"{fragment} must not produce a skip"
    assert "job listing" in verdict.reason, (
        "the reason must say the job listing could not be read"
    )


def test_a_well_formed_listing_without_the_model_step_is_missing_not_a_fault() -> None:
    """The one job-listing case that is data, not a fault, still says `missing`.

    This is the counterpart to the malformed cases: a readable listing whose
    jobs simply carry no model step is evidence of absence, and the reason
    must not claim the listing was unreadable.
    """
    seam = Canned(
        {
            "/jobs": jobs({"name": "Set up job", "conclusion": "success"}),
            "/runs?": listing(run_entry(1)),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is True, "an absent step must explore"
    assert "job listing" not in verdict.reason, (
        "a readable listing without the step is not an unreadable one"
    )


@pytest.mark.parametrize(
    ("step_status", "conclusion"),
    [
        pytest.param("in_progress", None, id="step-in-progress"),
        pytest.param("queued", None, id="step-queued"),
        pytest.param("completed", None, id="step-completed-without-conclusion"),
    ],
)
def test_a_model_step_that_has_not_concluded_explores(
    step_status: str, conclusion: str | None
) -> None:
    """A step-level unfinished state is incomplete even on a green run.

    The run-level status is only half the evidence. A run can report
    `completed`/`success` while its model step has not finished, and the gate
    must not read that half-written pair as a pass.
    """
    seam = Canned(
        {
            "/jobs": jobs(
                {
                    "name": MODEL_STEP,
                    "status": step_status,
                    "conclusion": conclusion,
                }
            ),
            "/runs?": listing(run_entry(1, outcome=("completed", "success"))),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is True, (
        "an unfinished model step cannot prove the models ran"
    )


def test_five_skips_push_proof_off_the_page_and_re_explore() -> None:
    """The five-run window is bounded memory, and the docs must match it.

    A skipped day is itself a scheduled run, so each no-op takes one of the
    five listing slots. With the proof still on the page the gate skips; once
    a fifth no-op (here modelled without the current run) pushes it off, the
    gate explores once. The developer guide states this as a deliberate
    bounded safety net rather than a defect. This test pins the arithmetic,
    so a change to the page size or the no-op handling must update the docs.
    """
    proof_id = 50
    no_ops = [run_entry(100 + index) for index in range(MAX_RUNS)]
    proof = run_entry(proof_id)

    # Control: the proof is still on the page (current run + 3 no-ops + proof
    # = five entries), so the gate skips. This proves the per-run job answers
    # below are not uniform: the proof's own step is the only success.
    on_page = _per_run([*no_ops[: MAX_RUNS - 2], proof], proof_id=proof_id)
    assert decide(on_page).explore is False, (
        "with the proof still on the page the gate skips, proving the fixture"
    )

    # Five no-ops then push the proof off the page, so the gate re-explores.
    off_page = _per_run([*no_ops, proof], proof_id=proof_id)
    assert decide(off_page).explore is True, (
        "five no-ops displace the evidence, so the gate re-explores once"
    )
    assert len([url for url in off_page.calls if "/jobs" in url]) == MAX_RUNS, (
        "the re-exploration still reads only one page"
    )


class _PerRun:
    """Answer runs with a fixed listing and each run's jobs by its identity.

    The proof run's model step succeeded; every other run's was skipped. The
    distinction is what makes the on-page control skip and the off-page case
    explore, rather than both reading one uniform answer.

    Attributes
    ----------
    calls : list[str]
        Every URL asked for, so a test can assert the request bounds.
    """

    def __init__(self, entries: list[dict[str, object]], proof_id: int) -> None:
        """Build the fetcher from the listing and the proof run's id."""
        self._runs = {"workflow_runs": entries}
        self._proof_id = proof_id
        self.calls: list[str] = []

    def __call__(self, url: str) -> Fetched:
        """Return the runs listing, or the matching run's job listing."""
        self.calls.append(url)
        if "/runs?" in url:
            return Fetched(200, self._runs)
        identifier = int(url.split("/runs/")[1].split("/")[0])
        conclusion = "success" if identifier == self._proof_id else "skipped"
        return Fetched(
            200,
            {
                "jobs": [
                    {
                        "run_attempt": 1,
                        "steps": [
                            {
                                "name": MODEL_STEP,
                                "status": "completed",
                                "conclusion": conclusion,
                            }
                        ],
                    }
                ]
            },
        )


def _per_run(entries: list[dict[str, object]], proof_id: int) -> _PerRun:
    """Return a per-run fetcher over `entries` whose proof is `proof_id`."""
    return _PerRun(entries, proof_id)


def test_a_job_listing_from_another_attempt_is_refused() -> None:
    """Two attempts of one run are two executions and must not be combined.

    A re-run is a new attempt. If the run listing described attempt 1 as a
    success but the job read returned attempt 2's jobs, weighing them
    together would skip on evidence from two different executions. The
    reader refuses the mismatch, so the gate explores.
    """
    seam = Canned(
        {
            "/jobs": fetch(
                {"jobs": [{"run_attempt": 2, "steps": []}]}
            ),
            "/runs?": listing(run_entry(1)),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is True, (
        "a job read from another attempt is not this run's evidence"
    )
    assert "different attempt" in verdict.reason, (
        "the reason must say the attempt did not match"
    )
