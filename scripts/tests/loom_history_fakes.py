"""Canned GitHub answers shared by the schedule-gate suites.

The gate is driven through an injected HTTP seam, so the tests need no token,
no network and no compilation. Keeping the fakes here lets the decision suite
state what proves a skip and the publishing suite state what a verdict writes,
without either file rebuilding the seam or repeating the payload shapes.

Every builder below produces the shape GitHub's API actually returns; the
module deliberately encodes no gate logic, so a change to the proof rule
cannot hide in a fake.

Examples
--------
>>> [run.identifier for run in parse_runs(
...     listing(run_entry(7)).document, SHA
... )]
[7]
"""

from __future__ import annotations

import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

# The scripts are not a package: they are importable only after the path
# insertion above, so these imports cannot precede it.
import loom_schedule_gate  # noqa: E402
from loom_fetch import Fetched, HistoryError  # noqa: E402
from loom_history import CHECK_SECONDS, History, parse_runs  # noqa: E402

__all__ = [
    "MODEL_STEP",
    "OTHER_SHA",
    "RUN_LINK",
    "SHA",
    "Canned",
    "HistoryError",
    "decide",
    "fetch",
    "history",
    "jobs",
    "listing",
    "model_step",
    "run_entry",
]

SHA = "8b98fd498004d565c487700d39141edfd6b7dfba"
OTHER_SHA = "7a99c522f5270000000000000000000000000000"
RUN_LINK = "https://github.com/loey/pg/actions/runs/49142636086"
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
    """Return a response carrying `document` under `status`."""
    return Fetched(status, document)


def listing(*entries: dict[str, object]) -> Fetched:
    """Return a run listing carrying `entries`."""
    return fetch({"workflow_runs": list(entries)})


def run_entry(
    identifier: int = 1,
    *,
    event: str = "schedule",
    sha: str = SHA,
    outcome: tuple[str, str | None] = ("completed", "success"),
) -> dict[str, object]:
    """Return one listing entry, scheduled and on `sha` unless told otherwise.

    ``outcome`` carries the run's ``(status, conclusion)`` pair. Grouping the
    two keeps this builder within the argument count the repository's code
    health gate allows, and the pair always travels together in the API.
    """
    status, conclusion = outcome
    return {
        "id": identifier,
        "event": event,
        "head_sha": sha,
        "status": status,
        "conclusion": conclusion,
        "html_url": f"https://github.com/loey/pg/actions/runs/{identifier}",
    }


def jobs(*steps: dict[str, object]) -> Fetched:
    """Return a job listing carrying one job with `steps` after a setup step."""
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
    return jobs({"name": MODEL_STEP, "status": status, "conclusion": conclusion})


def history(seam: Canned, deadline: float = CHECK_SECONDS + 1.0) -> History:
    """Return a history reading through `seam` with a fixed clock."""
    return History(
        fetcher=seam,
        api="https://api.github.com",
        repository="loey/pg",
        deadline=deadline,
        clock=lambda: 0.0,
    )


def decide(seam: Canned, sha: str = SHA) -> loom_schedule_gate.Verdict:
    """Return the gate's decision for a scheduled event over `seam`."""
    return loom_schedule_gate.guarded_decide(history(seam), sha, "schedule")
