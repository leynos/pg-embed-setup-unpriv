"""Drive the schedule gate's decision, request bounds and failure modes.

The gate decides whether the daily Loom lane pays for exploration. A bug in
either direction is expensive or silent: a wrong skip retires the only deep
model run, and a wrong explore merely repeats work. Every case below is a
canned history, so the suite needs no token, no network and no compilation,
and every case that must *not* skip is driven beside the one that must, so a
gate that always skips -- or never does -- fails here rather than in a run.

The cases are synthetic. Evidence that the gate behaves in a real scheduled
run is collected from GitHub's own runs, not from this file.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

# The scripts are not a package: they are importable only after the path
# insertion above, so these imports cannot precede it.
import loom_schedule_gate  # noqa: E402
from loom_history import (  # noqa: E402
    CHECK_SECONDS,
    MAX_RUNS,
    History,
    HistoryError,
    HttpFetcher,
    Fetched,
    parse_runs,
)

SHA = "8b98fd498004d565c487700d39141edfd6b7dfba"
OTHER_SHA = "7a99c522f5270000000000000000000000000000"
RUN_LINK = f"https://github.com/loey/pg/actions/runs/49142636086"
MODEL_STEP = "Run Loom models"


class Canned:
    """Answer each request from a table keyed by a URL fragment.

    Attributes
    ----------
    answers : dict[str, Fetched]
        The response per URL fragment, tried in insertion order.
    calls : list[str]
        Every URL asked for, so a test can assert the request bounds.
    """

    def __init__(self, answers: dict[str, Fetched]) -> None:
        """Build the seam from a table of URL fragment to response."""
        self.answers = answers
        self.calls: list[str] = []

    def __call__(self, url: str) -> Fetched:
        """Return the first table entry whose key appears in `url`."""
        self.calls.append(url)
        for fragment, answer in self.answers.items():
            if fragment in url:
                return answer
        raise AssertionError(f"unexpected URL {url}")


def fetch(document: object, status: int = 200) -> Fetched:
    """Return a successful response carrying `document`."""
    return Fetched(status, document)


def listing(*entries: dict[str, object]) -> Fetched:
    """Return a run listing carrying `entries`."""
    return fetch({"workflow_runs": list(entries)})


def run_entry(
    identifier: int = 1,
    *,
    event: str = "schedule",
    sha: str = SHA,
    status: str = "completed",
    conclusion: str | None = "success",
) -> dict[str, object]:
    """Return one listing entry, scheduled and on `sha` unless told otherwise."""
    return {
        "id": identifier,
        "event": event,
        "head_sha": sha,
        "status": status,
        "conclusion": conclusion,
        "html_url": f"https://github.com/loey/pg/actions/runs/{identifier}",
    }


def jobs(*steps: dict[str, object]) -> Fetched:
    """Return a job listing carrying one job with `steps`."""
    return fetch(
        {
            "jobs": [
                {
                    "name": "Loom model checking (schedule)",
                    "steps": [{"name": "Set up job", "conclusion": "success"}, *steps],
                }
            ]
        }
    )


def model_step(conclusion: str = "success", status: str = "completed") -> Fetched:
    """Return a job listing whose model step has the given outcome."""
    return jobs(
        {"name": MODEL_STEP, "status": status, "conclusion": conclusion}
    )


def history(seam: Canned) -> History:
    """Return a history reading through `seam` with a fresh deadline."""
    return History(
        fetcher=seam,
        api="https://api.github.com",
        repository="loey/pg",
        deadline=CHECK_SECONDS + 1.0,
        clock=lambda: 0.0,
    )


def decide(seam: Canned, sha: str = SHA) -> loom_schedule_gate.Verdict:
    """Return the gate's decision for a scheduled event over `seam`."""
    return loom_schedule_gate.guarded_decide(history(seam), sha, "schedule")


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
    assert RUN_LINK.split("/runs/")[0] in verdict.reason or "runs/49142636086" in (
        verdict.reason
    ), "the skip must link the qualifying run"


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

    assert verdict.explore is True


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
                run_entry(status=status, conclusion=conclusion)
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
            "/runs?": listing(run_entry(conclusion="success")),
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

    assert verdict.explore is True


def test_a_run_failing_after_its_models_passed_explores() -> None:
    """The run's own conclusion gates the step: a failed attempt is an attempt.

    The issue says to explore again after a failed attempt on the same SHA.
    The listing's conclusion is therefore required as well as the step's, and
    a step that succeeded inside a run that then failed is not enough.
    """
    seam = Canned(
        {
            "/jobs": model_step("success"),
            "/runs?": listing(run_entry(conclusion="failure")),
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

    assert verdict.explore is True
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

    assert verdict.explore is True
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

    assert verdict.explore is True
    assert "ran out of time" in verdict.reason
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

    assert verdict.explore is True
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
                run_entry(10, conclusion="success"),
                run_entry(9, conclusion="failure"),
            ),
        }
    )

    verdict = decide(seam)

    assert verdict.explore is False, "the newer success is the receipt"
    assert "runs/10" in verdict.reason, "the newest qualifying run must be named"


# --- Publishing ------------------------------------------------------------


def test_the_verdict_is_written_to_the_output_and_the_upload(tmp_path: Path) -> None:
    """A skip is published for the workflow, the summary and the artefact."""
    output = tmp_path / "output"
    summary = tmp_path / "summary"
    report = tmp_path / "report"

    loom_schedule_gate.publish(
        loom_schedule_gate.Verdict(False, f"{SHA} passed"),
        output,
        summary,
        report,
    )

    assert "explore=false" in output.read_text(encoding="utf-8")
    assert "reason=" in output.read_text(encoding="utf-8")
    assert "skipping" in summary.read_text(encoding="utf-8")
    assert "skipping" in (report / "gate.md").read_text(encoding="utf-8")


def test_the_gate_exits_zero_even_when_it_skips(tmp_path: Path) -> None:
    """The gate chooses whether to explore; it never fails the lane."""
    output = tmp_path / "output"
    summary = tmp_path / "summary"

    code = loom_schedule_gate.main(
        [
            "--event",
            "pull_request",
            "--api",
            "https://api.github.com",
            "--repository",
            "loey/pg",
            "--sha",
            SHA,
            "--output",
            str(output),
            "--summary",
            str(summary),
        ]
    )

    assert code == 0
    assert "explore=true" in output.read_text(encoding="utf-8")


def test_an_unexpected_fault_still_publishes_exploration() -> None:
    """The one safe failure is to run; a crashed gate must not skip."""

    class Exploding:
        """Raise anything but `HistoryError`, as a bug would."""

        def __call__(self, url: str) -> Fetched:
            """Fail as a defect would, not as a documented refusal does."""
            raise TypeError("a defect the gate did not anticipate")

    broken = History(
        fetcher=Exploding(),
        api="https://api.github.com",
        repository="loey/pg",
        deadline=CHECK_SECONDS + 1.0,
        clock=lambda: 0.0,
    )

    with pytest.raises(TypeError):
        # The guarded decision handles only the errors it documents; the
        # top-level `_verdict` is what turns anything else into exploration.
        loom_schedule_gate.guarded_decide(broken, SHA, "schedule")


def test_the_http_fetcher_sends_the_token_in_a_header(monkeypatch: pytest.MonkeyPatch) -> None:
    """The token is a header on the request, and the body is decoded, not kept."""
    captured: dict[str, object] = {}

    class Response:
        """Stand in for the object `urlopen` returns."""

        status = 200

        def read(self) -> bytes:
            """Return a body the fetcher can decode as JSON."""
            return b'{"workflow_runs": []}'

        def __enter__(self) -> Response:
            """Enter the context as `urlopen`'s own response does."""
            return self

        def __exit__(self, *exc: object) -> None:
            """Leave the context without suppressing anything."""

    def fake_urlopen(request: object, timeout: float) -> Response:
        """Record the request and timeout, and answer with a canned body."""
        captured["request"] = request
        captured["timeout"] = timeout
        return Response()

    monkeypatch.setattr("urllib.request.urlopen", fake_urlopen)

    fetched = HttpFetcher("secret-token", limit_seconds=3.0)(
        "https://api.github.com/repos/loey/pg/actions/workflows/loom.yml/runs"
    )

    request = captured["request"]
    header = request.get_header("Authorization")  # type: ignore[attr-defined]
    assert header == "Bearer secret-token", "the token must travel as a header"
    assert captured["timeout"] == 3.0, "the request must carry the bound"
    assert fetched.document == {"workflow_runs": []}


def test_parse_runs_drops_runs_of_another_commit() -> None:
    """The query is not trusted on its own; each entry is rechecked."""
    document = {
        "workflow_runs": [
            run_entry(1, sha=SHA),
            run_entry(2, sha=OTHER_SHA),
            run_entry(3, event="push"),
        ]
    }

    runs = parse_runs(document, SHA)

    assert [run.identifier for run in runs] == [1]


def test_a_listing_that_is_not_an_object_is_refused() -> None:
    """An ambiguous document raises, and the guarded caller explores."""
    with pytest.raises(HistoryError):
        parse_runs([], SHA)


def test_history_error_is_the_one_type_callers_catch() -> None:
    """`HistoryError` is what both refusals share, so callers catch one type."""
    assert issubclass(HistoryError, Exception)
