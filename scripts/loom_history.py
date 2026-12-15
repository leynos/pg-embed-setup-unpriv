"""Read, within bounds, the scheduled history the Loom gate may trust.

The daily Loom trigger is cheap; the exploration it starts is not. Before a
cache is restored or a toolchain installed, the workflow asks one bounded,
read-only question of GitHub: has an earlier `schedule` run on this exact
commit already completed model execution successfully?

Only one shape is evidence: a run of this workflow, triggered by the schedule,
on the same commit, whose model step finished and concluded `success`.
Everything else is not proof, and the gate explores instead. A pull request
and a manual dispatch -- including one that chose the deeper profile -- are
different events. A green run whose model step was skipped executed nothing.
A failed, cancelled or unfinished attempt cannot vouch for a later one.

Every read is bounded: one run listing, at most one job listing per candidate
run, a per-request timeout and a whole-check deadline. A response this module
cannot read raises `HistoryError`, which the gate reports before exploring, so
an unexpected answer never becomes a silent skip. The HTTP seam and the token
live in `loom_fetch`; this module only reads what came back.

Examples
--------
>>> model_step_outcome(
...     {"jobs": [{"steps": [{"name": "Run Loom models",
...                            "status": "completed",
...                            "conclusion": "success"}]}]}
... )
'success'
"""

from __future__ import annotations

import time
import typing as typ
import urllib.parse
from dataclasses import dataclass

from loom_fetch import OK, Fetched, Fetcher, HistoryError

#: The event whose runs are the only ones that can prove anything.
SCHEDULE_EVENT: typ.Final = "schedule"

#: The workflow file whose runs are read.
WORKFLOW_FILE: typ.Final = "loom.yml"

#: The step that proves model execution actually happened.
MODEL_STEP: typ.Final = "Run Loom models"

#: How many earlier runs one check may list, and read job listings for.
MAX_RUNS: typ.Final = 5

#: How long the whole history check may take.
CHECK_SECONDS: typ.Final = 30.0

#: The step conclusion that proves the models ran and passed.
STEP_SUCCESS: typ.Final = "success"

#: The outcome reported for a step that has not finished.
STEP_INCOMPLETE: typ.Final = "incomplete"

#: The outcome reported when no job of a run carries the model step.
STEP_MISSING: typ.Final = "missing"

__all__ = [
    "CHECK_SECONDS",
    "MAX_RUNS",
    "MODEL_STEP",
    "SCHEDULE_EVENT",
    "STEP_INCOMPLETE",
    "STEP_MISSING",
    "STEP_SUCCESS",
    "History",
    "HistoryError",
    "Run",
    "is_proof",
    "model_step_outcome",
    "parse_runs",
]


@dataclass(frozen=True)
class Run:
    """One scheduled run of the Loom workflow.

    Attributes
    ----------
    identifier : int
        The run's numeric identifier, used to read its jobs.
    status : str
        The run's status: `queued`, `in_progress` or `completed`.
    conclusion : str or None
        The run's conclusion once it completed, or `None` while it has not.
    link : str
        The run's page, so a skip can name the run that proved the work.
    """

    identifier: int
    status: str
    conclusion: str | None
    link: str

    @property
    def green(self) -> bool:
        """Return whether the run finished and succeeded.

        Examples
        --------
        >>> Run(1, "completed", "success", "u").green
        True
        >>> Run(2, "in_progress", None, "u").green
        False
        """
        return self.status == "completed" and self.conclusion == STEP_SUCCESS


def parse_runs(document: object, sha: str) -> tuple[Run, ...]:
    """Return the scheduled runs of `sha` a listing reports, newest first.

    Parameters
    ----------
    document : object
        The decoded listing response.
    sha : str
        The commit every kept run must name. The query already asks for it,
        and a run that names another commit is dropped rather than trusted.

    Returns
    -------
    tuple[Run, ...]
        The runs of this workflow, triggered by the schedule, on `sha`.

    Raises
    ------
    HistoryError
        If the document is not the listing this module expects. A shape that
        cannot be read is ambiguous, and an ambiguous answer must explore.

    Examples
    --------
    >>> listing = {"workflow_runs": [
    ...     {"id": 7, "event": "schedule", "status": "completed",
    ...      "conclusion": "success", "head_sha": "abc", "html_url": "u"},
    ...     {"id": 8, "event": "push", "status": "completed",
    ...      "conclusion": "success", "head_sha": "abc", "html_url": "u"},
    ... ]}
    >>> [run.identifier for run in parse_runs(listing, "abc")]
    [7]
    """
    entries = _entries(document)
    runs: list[Run] = []
    for entry in entries:
        if entry.get("event") != SCHEDULE_EVENT:
            continue
        if entry.get("head_sha") != sha:
            continue
        runs.append(_run(entry))
    return tuple(runs)


def _entries(document: object) -> list[typ.Mapping[str, object]]:
    """Return the run entries of a listing response.

    Raises
    ------
    HistoryError
        If the document is not an object carrying a list of run objects.
    """
    if not isinstance(document, dict):
        raise HistoryError("the run listing was not an object")
    listed = document.get("workflow_runs")
    if not isinstance(listed, list):
        raise HistoryError("the run listing carried no run list")
    if not all(isinstance(entry, dict) for entry in listed):
        raise HistoryError("the run listing carried an entry that is not an object")
    return listed


def _run(entry: typ.Mapping[str, object]) -> Run:
    """Return one run from its listing entry.

    Raises
    ------
    HistoryError
        If the entry carries no usable identifier, status or page.
    """
    identifier = entry.get("id")
    status = entry.get("status")
    link = entry.get("html_url")
    if not isinstance(identifier, int) or not isinstance(status, str):
        raise HistoryError("a run entry carried no identifier or status")
    if not isinstance(link, str):
        raise HistoryError("a run entry carried no page")
    conclusion = entry.get("conclusion")
    return Run(
        identifier=identifier,
        status=status,
        conclusion=conclusion if isinstance(conclusion, str) else None,
        link=link,
    )


def model_step_outcome(document: object) -> str:
    """Return the model step's outcome across every job of one run.

    A well-formed listing that carries no job with the model step reports
    `missing`: the gate has no evidence and must explore. A listing that
    cannot be read at all is a different matter, and raises, so a broken
    response never masquerades as "the step was absent".

    Parameters
    ----------
    document : object
        The decoded response of a run's job listing.

    Returns
    -------
    str
        The step's conclusion once it finished (`success`, `failure`,
        `cancelled` or `skipped`), `incomplete` while it has not, or `missing`
        when no job carries it.

    Raises
    ------
    HistoryError
        If the document is not an object, its `jobs` value is not a list, or
        a job or step entry is not an object.
    """
    step = next(_model_steps(document), None)
    return STEP_MISSING if step is None else _step_outcome(step)


def _model_steps(document: object) -> typ.Iterator[typ.Mapping[str, object]]:
    """Yield every step named as the model step, across the run's jobs.

    A separate generator keeps `model_step_outcome` flat: the two nested
    loops live here, over one comprehension, rather than as a ladder of
    guards inside the decision.
    """
    return (
        step
        for steps in _job_steps(document)
        for step in steps
        if step.get("name") == MODEL_STEP
    )


def _jobs(document: object) -> list[typ.Mapping[str, object]]:
    """Return the job entries of a job listing response.

    Raises
    ------
    HistoryError
        If the document is not an object, its `jobs` value is not a list, or
        a job entry is not an object.
    """
    if not isinstance(document, dict):
        raise HistoryError("the job listing was not an object")
    listed = document.get("jobs")
    if not isinstance(listed, list):
        raise HistoryError("the job listing carried no job list")
    if not all(isinstance(job, dict) for job in listed):
        raise HistoryError("the job listing carried an entry that is not an object")
    return listed


def _job_steps(document: object) -> typ.Iterator[list[typ.Mapping[str, object]]]:
    """Yield each job's list of step mappings.

    Raises
    ------
    HistoryError
        If the listing is unreadable, or a job's `steps` value is not a list,
        or a step entry is not an object. An omitted `steps` key is a job with
        no steps, which is read as an empty list.
    """
    for job in _jobs(document):
        steps = job.get("steps", [])
        if not isinstance(steps, list):
            raise HistoryError(
                "the job listing carried a job whose steps are not a list"
            )
        if not all(isinstance(step, dict) for step in steps):
            raise HistoryError(
                "the job listing carried a step that is not an object"
            )
        yield steps


def _step_outcome(step: typ.Mapping[str, object]) -> str:
    """Return one step's outcome, never guessing a conclusion it lacks."""
    if step.get("status") != "completed":
        return STEP_INCOMPLETE
    conclusion = step.get("conclusion")
    return conclusion if isinstance(conclusion, str) else STEP_INCOMPLETE


def is_proof(outcome: str) -> bool:
    """Return whether a step outcome proves the models were executed.

    Examples
    --------
    >>> is_proof("success"), is_proof("skipped"), is_proof("cancelled")
    (True, False, False)
    """
    return outcome == STEP_SUCCESS


@dataclass(frozen=True)
class History:
    """Read the scheduled history within its request and time bounds.

    Attributes
    ----------
    fetcher : Fetcher
        The HTTP seam; the tests replace it with a canned one.
    api : str
        The GitHub API base, without a trailing slash.
    repository : str
        The `owner/name` whose runs are read.
    deadline : float
        The clock reading after which no further request may start.
    clock : callable
        The monotonic reading the deadline is measured against.
    """

    fetcher: Fetcher
    api: str
    repository: str
    deadline: float
    clock: typ.Callable[[], float] = time.monotonic

    def scheduled_runs(self, sha: str) -> tuple[Run, ...]:
        """Return this workflow's scheduled runs of `sha`, newest first.

        Raises
        ------
        HistoryError
            If the listing cannot be read or trusted.
        """
        query = urllib.parse.urlencode(
            {"event": SCHEDULE_EVENT, "head_sha": sha, "per_page": MAX_RUNS}
        )
        document = self._read(
            f"{self.api}/repos/{self.repository}/actions/workflows"
            f"/{WORKFLOW_FILE}/runs?{query}"
        )
        return parse_runs(document, sha)

    def model_outcome(self, run: Run) -> str:
        """Return the model step's outcome for one finished run.

        The latest attempt is read on purpose: a re-run replaces the original
        attempt's evidence, so an earlier success cannot vouch for it.

        Raises
        ------
        HistoryError
            If the job listing cannot be read or trusted.
        """
        document = self._read(
            f"{self.api}/repos/{self.repository}/actions/runs"
            f"/{run.identifier}/jobs?filter=latest"
        )
        return model_step_outcome(document)

    def _read(self, url: str) -> object:
        """Return one response's document, refusing anything unusable.

        Raises
        ------
        HistoryError
            If the check has spent its deadline, the API answered with a
            status other than 200, or the body was not JSON.
        """
        if self.deadline - self.clock() <= 0:
            raise HistoryError("the history check ran out of time")
        fetched: Fetched = self.fetcher(url)
        if fetched.status != OK:
            raise HistoryError(f"the API answered {fetched.status}")
        if fetched.document is None:
            raise HistoryError("the API answered with no readable document")
        return fetched.document
