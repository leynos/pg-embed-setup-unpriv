#!/usr/bin/env python3
"""Decide whether a scheduled Loom run has any exploration left to pay for.

The daily trigger is a cheap check; the `scheduled` profile is not. This gate
runs immediately after checkout and before any cache is restored or toolchain
installed. It asks GitHub one bounded question: has an earlier `schedule` run
of this workflow on this exact commit already completed the model step
successfully? Only then does it publish `explore=false`, and every step that
restores a cache, installs a toolchain or runs the models is conditioned on
that output.

The commit is the workflow's own event SHA, never a fresh lookup of a moving
branch, so a skip can only ever name the commit this run checked out. A pull
request, a manual dispatch -- including one that chose the deeper profile -- a
green run whose model step was skipped, and a failed, cancelled or unfinished
attempt are each reported as no proof, in writing, before the lane explores
exactly as it always did.

Standard library only, and no Cyclopts: the gate must run before `setup-uv`,
which is what makes `uv run --script` available to the other scripts here.
Nothing in this module can stop the lane. An unexpected fault still publishes
`explore=true` and says so, because a gate that fails closed would silently
retire the daily check.

Outputs
-------
`$GITHUB_OUTPUT` receives `explore` (`true` or `false`) and `reason`. The step
summary receives the same sentence, so a skip names the commit and the run
that qualified without anyone opening the log.

Example
-------
```
python3 scripts/loom_schedule_gate.py --event "$GITHUB_EVENT_NAME" \\
    --api "$GITHUB_API_URL" --repository "$GITHUB_REPOSITORY" \\
    --sha "$GITHUB_SHA" --output "$GITHUB_OUTPUT" \\
    --summary "$GITHUB_STEP_SUMMARY"
```

See Also
--------
`loom_history` reads and validates the run listing this gate trusts.
"""

from __future__ import annotations

import argparse
import os
import sys
import time
import typing as typ
from dataclasses import dataclass
from pathlib import Path

from loom_fetch import HistoryError, HttpFetcher
from loom_history import (
    CHECK_SECONDS,
    MAX_RUNS,
    SCHEDULE_EVENT,
    History,
    is_proof,
)

#: The output that decides whether the rest of the lane runs.
EXPLORE_OUTPUT: typ.Final = "explore"

#: The output that says why, in one sentence, for the log and the summary.
REASON_OUTPUT: typ.Final = "reason"

#: The prefix every line this gate prints carries.
PREFIX: typ.Final = "loom-schedule-gate:"


@dataclass(frozen=True)
class Verdict:
    """The decision the gate reaches, and the sentence that explains it.

    Attributes
    ----------
    explore : bool
        Whether the lane must run the models.
    reason : str
        One sentence naming the proof, or why there is none.
    """

    explore: bool
    reason: str

    def line(self) -> str:
        """Return the verdict as a single log line.

        Examples
        --------
        >>> Verdict(True, "no earlier run").line()
        'loom-schedule-gate: exploring: no earlier run'
        >>> Verdict(False, "proved").line()
        'loom-schedule-gate: skipping: proved'
        """
        action = "exploring" if self.explore else "skipping"
        return f"{PREFIX} {action}: {self.reason}"


def decide(history: History, sha: str) -> Verdict:
    """Return whether `sha` still needs exploration.

    Every scheduled run the listing reports for `sha` is considered, newest
    first. A run is proof only when the run itself completed successfully
    *and* its model step finished successfully. The run's own conclusion is
    required as well as the step's, because a run that failed after the models
    passed is still a failed attempt, and the issue says to explore after one.
    A run that reads green while its model step was skipped executed nothing
    and is not proof either. The first run that satisfies both wins, and its
    page is named so the skip can be audited.

    Parameters
    ----------
    history : History
        The bounded, read-only view of the workflow's own history.
    sha : str
        The commit this run checked out.

    Returns
    -------
    Verdict
        The decision and the sentence that explains it.
    """
    runs = history.scheduled_runs(sha)
    if not runs:
        return Verdict(True, f"no earlier schedule run is recorded for {sha}")
    for run in runs[:MAX_RUNS]:
        if not run.green:
            continue
        if is_proof(history.model_outcome(run)):
            return Verdict(
                False,
                f"{sha} already completed the scheduled model run in {run.link}",
            )
    return Verdict(
        True,
        f"no earlier schedule run on {sha} completed the model step successfully",
    )


def guarded_decide(
    history: History, sha: str, event: str
) -> Verdict:
    """Return `decide`'s verdict, exploring whenever nothing proves a skip.

    Only a `schedule` event consults the history at all: a pull request and a
    manual dispatch keep the behaviour they have always had. An unavailable or
    ambiguous answer is reported before it is acted on, and the lane explores.
    Silence would turn an API fault into a silent skip, which is the one
    failure this gate must not have.

    Parameters
    ----------
    history : History
        The bounded, read-only view of the workflow's own history.
    sha : str
        The commit this run checked out.
    event : str
        The workflow's event name.

    Returns
    -------
    Verdict
        The decision, never an exception.
    """
    if event != SCHEDULE_EVENT:
        return Verdict(True, f"the {event} trigger explores as it always has")
    try:
        return decide(history, sha)
    except HistoryError as err:
        return Verdict(
            True, f"the history check was unavailable or ambiguous: {err}"
        )


def publish(
    verdict: Verdict,
    output: Path | None,
    summary: Path | None,
    report_dir: Path | None = None,
) -> None:
    """Record the verdict in the log, in `$GITHUB_OUTPUT`, in the summary.

    The report directory is written too, when the lane gives one: a skipped
    run produces no `summary.json`, so the uploaded artefact would otherwise
    be empty, and the verdict is the only thing there is to preserve.

    Parameters
    ----------
    verdict : Verdict
        The decision to publish.
    output : Path or None
        The step's output file, or `None` when the gate runs by hand.
    summary : Path or None
        The step summary file, or `None` when the gate runs by hand.
    report_dir : Path or None
        The directory the lane uploads, or `None` when nothing is uploaded.
    """
    print(verdict.line())
    if output is not None:
        with output.open("a", encoding="utf-8") as handle:
            handle.write(f"{EXPLORE_OUTPUT}={str(verdict.explore).lower()}\n")
            handle.write(f"{REASON_OUTPUT}={verdict.reason}\n")
    if summary is not None:
        with summary.open("a", encoding="utf-8") as handle:
            handle.write(f"### Loom schedule gate\n\n{verdict.line()}\n")
    if report_dir is not None:
        report_dir.mkdir(parents=True, exist_ok=True)
        (report_dir / "gate.md").write_text(
            f"# Loom schedule gate\n\n{verdict.line()}\n", encoding="utf-8"
        )


def parse_arguments(arguments: typ.Sequence[str]) -> argparse.Namespace:
    """Return the gate's arguments, each of which the lane supplies."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--event", required=True, help="The workflow's event.")
    parser.add_argument("--api", required=True, help="GitHub API base URL.")
    parser.add_argument("--repository", required=True, help="The owner/name.")
    parser.add_argument("--sha", required=True, help="The event commit.")
    parser.add_argument("--output", type=Path, help="The step output file.")
    parser.add_argument("--summary", type=Path, help="The step summary file.")
    parser.add_argument(
        "--report-dir",
        type=Path,
        help="The directory the lane uploads; receives the verdict.",
    )
    parser.add_argument(
        "--timeout",
        type=float,
        default=float(CHECK_SECONDS),
        help="Seconds the whole history check may take.",
    )
    return parser.parse_args(arguments)


def main(arguments: typ.Sequence[str] | None = None) -> int:
    """Run the gate and return the exit code that always allows the lane.

    The gate decides *whether* to explore, never whether the run may continue.
    It returns `0` in every case, including that of a fault it did not expect:
    a crashed gate would otherwise fail the step before the models were
    reached, which silently retires the daily check instead of running it.
    """
    options = parse_arguments(sys.argv[1:] if arguments is None else arguments)
    verdict = _verdict(options)
    publish(verdict, options.output, options.summary, options.report_dir)
    return 0


def _verdict(options: argparse.Namespace) -> Verdict:
    """Return the verdict, turning any unexpected fault into exploration.

    The broad catch is deliberate and documented: this gate's only safe
    failure mode is to explore, so a bug here must cost a run, not the lane.
    """
    try:
        history = History(
            fetcher=HttpFetcher(os.environ.get("GITHUB_TOKEN", "")),
            api=options.api.rstrip("/"),
            repository=options.repository,
            deadline=time.monotonic() + options.timeout,
        )
        return guarded_decide(history, options.sha, options.event)
    except Exception as err:  # noqa: BLE001 - the only safe failure is to run
        return Verdict(
            True, f"the gate failed unexpectedly and will not skip: {err!r}"
        )


if __name__ == "__main__":
    raise SystemExit(main())
