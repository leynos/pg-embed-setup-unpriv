"""Translate GitHub's run and job listings into the gate's own values.

This is the shape-translation layer beneath `loom_history`. It knows the JSON
GitHub returns and refuses anything else: a run listing supplies its runs, a
job listing yields its steps, and an answer that cannot be read raises
`HistoryError` rather than reporting a value that looks like data.

The distinction it protects is the one the gate's safety rests on. A readable
job listing that simply carries no model step is *data* -- the step was absent,
and `STEP_MISSING` says so. A listing that is not an object, carries no list,
or carries a malformed entry is *a fault* -- it raises, so a broken response
can never be mistaken for a run that executed nothing.

Examples
--------
>>> [run.identifier for run in parse_runs(
...     {"workflow_runs": [{"id": 7, "event": "schedule", "status": "completed",
...                         "conclusion": "success", "head_sha": "abc",
...                         "html_url": "u"}]},
...     "abc",
... )]
[7]
"""

from __future__ import annotations

import typing as typ
from dataclasses import dataclass

from loom_fetch import HistoryError

#: The event whose runs are the only ones that can prove anything.
SCHEDULE_EVENT: typ.Final = "schedule"

#: The step that proves model execution actually happened.
MODEL_STEP: typ.Final = "Run Loom models"

#: The step conclusion that proves the models ran and passed.
STEP_SUCCESS: typ.Final = "success"

#: The outcome reported for a step that has not finished.
STEP_INCOMPLETE: typ.Final = "incomplete"

#: The outcome reported when no job of a run carries the model step.
STEP_MISSING: typ.Final = "missing"

#: The name each listing gives the list it carries, for a readable refusal.
_ENTRY_NAME: typ.Final = {"workflow_runs": "run list", "jobs": "job list"}

#: The step conclusions GitHub reports. Anything else is read as unfinished.
KNOWN_CONCLUSIONS: typ.Final = frozenset(
    {"success", "failure", "cancelled", "skipped"}
)

__all__ = [
    "KNOWN_CONCLUSIONS",
    "MODEL_STEP",
    "SCHEDULE_EVENT",
    "STEP_INCOMPLETE",
    "STEP_MISSING",
    "STEP_SUCCESS",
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
    attempt : int
        The attempt the listing described. A re-run is a new attempt, so a
        job read must confirm it is looking at the same one.
    """

    identifier: int
    status: str
    conclusion: str | None
    link: str
    attempt: int = 1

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
    return _objects(document, "workflow_runs", "run listing")


def _objects(
    document: object, key: str, label: str
) -> list[typ.Mapping[str, object]]:
    """Return the list of object entries under `key`, or refuse the listing.

    Both listings are an object carrying a list of objects under one key; the
    run listing uses `workflow_runs` and the job listing uses `jobs`. Sharing
    the checks keeps their refusals identical, so neither listing can grow a
    looser reader than the other.

    Raises
    ------
    HistoryError
        If the document is not an object, `key` is not a list, or an entry is
        not an object. `label` names the listing in the message.
    """
    if not isinstance(document, dict):
        raise HistoryError(f"the {label} was not an object")
    listed = document.get(key)
    if not isinstance(listed, list):
        raise HistoryError(f"the {label} carried no {_ENTRY_NAME[key]}")
    if not all(isinstance(entry, dict) for entry in listed):
        raise HistoryError(f"the {label} carried an entry that is not an object")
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
    attempt = entry.get("run_attempt", 1)
    return Run(
        identifier=identifier,
        status=status,
        conclusion=conclusion if isinstance(conclusion, str) else None,
        link=link,
        attempt=attempt if isinstance(attempt, int) else 1,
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

    Examples
    --------
    A readable listing that carries no model step is absence, not failure:

    >>> model_step_outcome({"jobs": [{"steps": []}]})
    'missing'

    A step that ran and passed is the proof the gate is looking for:

    >>> model_step_outcome({"jobs": [{"steps": [
    ...     {"name": MODEL_STEP, "status": "completed", "conclusion": "success"}
    ... ]}]})
    'success'
    """
    step = _first_model_step(document)
    return STEP_MISSING if step is None else _step_outcome(step)


def _first_model_step(document: object) -> typ.Mapping[str, object] | None:
    """Return the first model step, after validating every job in the listing.

    The whole listing is read before the first match is returned. A
    short-circuit that stopped at the first matching job would accept a
    listing whose *later* jobs are malformed, so a response the reader would
    otherwise reject could become a skip.
    """
    steps = [step for job_steps in _job_steps(document) for step in job_steps]
    return next((step for step in steps if step.get("name") == MODEL_STEP), None)


def _jobs(document: object) -> list[typ.Mapping[str, object]]:
    """Return the job entries of a job listing response.

    Raises
    ------
    HistoryError
        If the document is not an object, its `jobs` value is not a list, or
        a job entry is not an object.
    """
    return _objects(document, "jobs", "job listing")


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


def job_attempt(document: object) -> int:
    """Return the attempt a job listing describes, or refuse the listing.

    The listing carries the attempt on each job. All jobs share one attempt,
    so the first usable value stands for the listing; a listing that names no
    attempt is refused rather than assumed to match.

    Raises
    ------
    HistoryError
        If the listing is unreadable, or no job carries a usable attempt.
    """
    for job in _jobs(document):
        attempt = job.get("run_attempt")
        if isinstance(attempt, int):
            return attempt
    raise HistoryError("the job listing carried no run attempt")


def _step_outcome(step: typ.Mapping[str, object]) -> str:
    """Return one step's outcome, from the conclusions the gate understands.

    A conclusion outside the four GitHub reports is treated as unfinished
    rather than passed through. Passing it through would let an unexpected
    word reach `is_proof` and the verdict text, so the reported state would
    name something the gate never reasoned about.
    """
    if step.get("status") != "completed":
        return STEP_INCOMPLETE
    conclusion = step.get("conclusion")
    if isinstance(conclusion, str) and conclusion in KNOWN_CONCLUSIONS:
        return conclusion
    return STEP_INCOMPLETE


def is_proof(outcome: str) -> bool:
    """Return whether a step outcome proves the models were executed.

    Examples
    --------
    >>> is_proof("success"), is_proof("skipped"), is_proof("cancelled")
    (True, False, False)
    """
    return outcome == STEP_SUCCESS
