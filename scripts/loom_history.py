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
run, a per-request timeout and a whole-check deadline. A response the reader
cannot read raises `HistoryError`, which the gate reports before exploring, so
an unexpected answer never becomes a silent skip. The HTTP seam and the token
live in `loom_fetch`, and the JSON shape translation lives in `loom_listing`;
this module owns only the bounded request and the named values it returns.

Examples
--------
>>> is_proof("success"), is_proof("skipped")
(True, False)
"""

from __future__ import annotations

import time
import typing as typ
import urllib.parse
from dataclasses import dataclass

from loom_fetch import OK, Fetched, Fetcher, HistoryError
from loom_listing import (
    KNOWN_CONCLUSIONS,
    MODEL_STEP,
    SCHEDULE_EVENT,
    STEP_INCOMPLETE,
    STEP_MISSING,
    STEP_SUCCESS,
    Run,
    is_proof,
    job_attempt,
    model_step_outcome,
    parse_runs,
)

#: The workflow file whose runs are read.
WORKFLOW_FILE: typ.Final = "loom.yml"

#: How many earlier runs one check may list, and read job listings for.
MAX_RUNS: typ.Final = 5

#: How long the whole history check may take.
CHECK_SECONDS: typ.Final = 30.0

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

        Parameters
        ----------
        sha : str
            The commit whose scheduled runs are wanted.

        Returns
        -------
        tuple[Run, ...]
            The scheduled runs of this workflow on `sha`.

        Raises
        ------
        HistoryError
            If the listing cannot be read or trusted.

        Examples
        --------
        A canned fetcher answers without a token; only the scheduled runs of
        the requested commit survive the filter:

        >>> entry = {"id": 1, "event": "schedule", "head_sha": "abc",
        ...          "status": "completed", "conclusion": "success",
        ...          "html_url": "u"}
        >>> canned = lambda url: Fetched(200, {"workflow_runs": [entry]})
        >>> history = History(canned, "https://api.github.com", "o/r", 1e9)
        >>> [run.identifier for run in history.scheduled_runs("abc")]
        [1]
        >>> history.scheduled_runs("other")
        ()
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

        Parameters
        ----------
        run : Run
            The run whose job listing is read.

        Returns
        -------
        str
            The model step's outcome for the run's own attempt.

        Raises
        ------
        HistoryError
            If the job listing cannot be read or trusted, or it describes a
            different attempt from the one the run listing reported. Combining
            a run's conclusion with another attempt's step would weigh two
            observations of different executions.

        Examples
        --------
        The job listing is translated into the one outcome the gate weighs:

        >>> jobs = {"jobs": [{"run_attempt": 1, "steps": [
        ...     {"name": MODEL_STEP, "status": "completed", "conclusion": "failure"}
        ... ]}]}
        >>> canned = lambda url: Fetched(200, jobs)
        >>> history = History(canned, "https://api.github.com", "o/r", 1e9)
        >>> history.model_outcome(Run(1, "completed", "success", "u"))
        'failure'
        """
        document = self._read(
            f"{self.api}/repos/{self.repository}/actions/runs"
            f"/{run.identifier}/attempts/{run.attempt}/jobs"
        )
        if job_attempt(document) != run.attempt:
            raise HistoryError(
                "the job listing described a different attempt from the run"
            )
        return model_step_outcome(document)

    def _read(self, url: str) -> object:
        """Return one response's document, refusing anything unusable.

        Parameters
        ----------
        url : str
            The absolute API URL to read.

        Returns
        -------
        object
            The decoded JSON body.

        Raises
        ------
        HistoryError
            If the check has spent its deadline, the API answered with a
            status other than 200, or the body was not JSON.
        """
        self._check_deadline()
        fetched: Fetched = self.fetcher(url)
        # The socket timeout bounds one call, not the whole check: recheck
        # after the fetch so a slow answer cannot extend past the deadline.
        self._check_deadline()
        return _document(fetched)

    def _check_deadline(self) -> None:
        """Raise when the check has spent its whole-run budget."""
        if self.deadline - self.clock() <= 0:
            raise HistoryError("the history check ran out of time")


def _document(fetched: Fetched) -> object:
    """Return a response's decoded body, refusing a refusal or empty body.

    Raises
    ------
    HistoryError
        If the API answered with a status other than 200, or no readable body.
    """
    if fetched.status != OK:
        raise HistoryError(f"the API answered {fetched.status}")
    if fetched.document is None:
        raise HistoryError("the API answered with no readable document")
    return fetched.document
