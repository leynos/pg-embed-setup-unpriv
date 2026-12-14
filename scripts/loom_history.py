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
an unexpected answer never becomes a silent skip. The token travels in a
request header and no response body is kept, so neither can reach a log.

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

import json
import time
import typing as typ
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass

#: The event whose runs are the only ones that can prove anything.
SCHEDULE_EVENT: typ.Final = "schedule"

#: The workflow file whose runs are read.
WORKFLOW_FILE: typ.Final = "loom.yml"

#: The step that proves model execution actually happened.
MODEL_STEP: typ.Final = "Run Loom models"

#: How many earlier runs one check may list, and read job listings for.
MAX_RUNS: typ.Final = 5

#: How long one HTTP request may take.
REQUEST_SECONDS: typ.Final = 10.0

#: How long the whole history check may take.
CHECK_SECONDS: typ.Final = 30.0

#: The step conclusion that proves the models ran and passed.
STEP_SUCCESS: typ.Final = "success"

#: The outcome reported for a step that has not finished.
STEP_INCOMPLETE: typ.Final = "incomplete"

#: The outcome reported when no job of a run carries the model step.
STEP_MISSING: typ.Final = "missing"

#: The only HTTP status the gate reads a document from.
OK: typ.Final = 200


class HistoryError(Exception):
    """Raised when the scheduled history cannot be read or trusted."""


@dataclass(frozen=True)
class Fetched:
    """One API response, reduced to the parts the gate may look at.

    Attributes
    ----------
    status : int
        The HTTP status code.
    document : object
        The decoded JSON body, or `None` when the body was not JSON. The raw
        body is never kept, so it cannot reach a log by accident.
    """

    status: int
    document: object


class Fetcher(typ.Protocol):
    """Fetch one absolute GitHub API URL and return its response."""

    def __call__(self, url: str) -> Fetched:
        """Return the response for `url`, raising when the call did not finish."""


@dataclass(frozen=True)
class HttpFetcher:
    """Fetch GitHub API URLs under a bearer token, logging neither.

    Attributes
    ----------
    token : str
        The workflow's read-only token. It is written into the request header
        and never into a message.
    limit_seconds : float
        The socket timeout of one request.
    """

    token: str
    limit_seconds: float = REQUEST_SECONDS

    def __call__(self, url: str) -> Fetched:
        """Return the response for `url`.

        Raises
        ------
        HistoryError
            If the request did not complete. The message names the endpoint
            without its query and never carries the token or a body.
        """
        request = urllib.request.Request(
            url,
            headers={
                "Accept": "application/vnd.github+json",
                "Authorization": f"Bearer {self.token}",
                "X-GitHub-Api-Version": "2022-11-28",
                "User-Agent": "pg-embed-setup-unpriv-loom-schedule-gate",
            },
        )
        try:
            # The URL is built here from configured values, never from input.
            with urllib.request.urlopen(  # noqa: S310
                request, timeout=self.limit_seconds
            ) as response:
                return Fetched(int(response.status), _decode(response.read()))
        except urllib.error.HTTPError as err:
            # A refusal is an answer: the gate reports the status and explores.
            return Fetched(int(err.code), None)
        except (urllib.error.URLError, TimeoutError, OSError) as err:
            reason = getattr(err, "reason", err)
            raise HistoryError(
                f"the request to {_endpoint(url)} failed: {reason}"
            ) from err


def _decode(body: bytes) -> object:
    """Return the decoded JSON body, or `None` when it is not JSON.

    Examples
    --------
    >>> _decode(b'{"a": 1}')
    {'a': 1}
    >>> _decode(b'not json') is None
    True
    """
    try:
        return json.loads(body)
    except ValueError:
        # `json` reports bad UTF-8 and bad syntax with the same base class.
        return None


def _endpoint(url: str) -> str:
    """Return a URL without its query, keeping a log line short and stable.

    Examples
    --------
    >>> _endpoint("https://api.github.com/repos/o/r/runs?event=schedule")
    'https://api.github.com/repos/o/r/runs'
    """
    return url.split("?", 1)[0]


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

    A run that never carried the step at all, or whose job list cannot be
    read, reports `missing`: the gate has no evidence and must explore.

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
    """
    jobs = document.get("jobs") if isinstance(document, dict) else None
    if not isinstance(jobs, list):
        return STEP_MISSING
    for job in jobs:
        steps = job.get("steps") if isinstance(job, dict) else None
        if not isinstance(steps, list):
            continue
        for step in steps:
            if isinstance(step, dict) and step.get("name") == MODEL_STEP:
                return _step_outcome(step)
    return STEP_MISSING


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
        fetched = self.fetcher(url)
        if fetched.status != OK:
            raise HistoryError(f"the API answered {fetched.status}")
        if fetched.document is None:
            raise HistoryError("the API answered with no readable document")
        return fetched.document
