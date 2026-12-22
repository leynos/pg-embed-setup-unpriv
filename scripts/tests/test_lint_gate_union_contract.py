"""Hold CI to running every goal of `make lint`, split across two jobs.

`make lint` is the local gate. CI runs its Rust goals in `build-test` and its
non-Rust goals in `non-rust-gates`, so neither job runs `make lint` itself. A
goal added to the target and run by neither job would pass locally and never
be checked in CI; this contract reads the goals each job runs and the
prerequisites of `lint`, and compares the two sets.
"""

from __future__ import annotations

import re
import shlex

from release_workflows import REPOSITORY_ROOT, job

CI = "ci.yml"


def _lint_prerequisites() -> set[str]:
    """Return the targets the Makefile's `lint` depends on."""
    makefile = (REPOSITORY_ROOT / "Makefile").read_text(encoding="utf-8")
    (line,) = re.findall(r"^lint:([^#\n]*)", makefile, flags=re.MULTILINE)
    return set(line.split())


def _goals_run(job_id: str) -> set[str]:
    """Return the Make goals the `run` steps of a `ci.yml` job name."""
    goals: set[str] = set()
    for step in job(CI, job_id)["steps"]:
        words = shlex.split(step.get("run", ""))
        if words[:1] in (["make"], ["/usr/bin/make"]):
            goals.update(word for word in words[1:] if not word.startswith("-") and "=" not in word)
    return goals


def test_the_two_jobs_together_run_every_goal_of_make_lint() -> None:
    """No prerequisite of `lint` is left for a job that does not exist."""
    run = _goals_run("build-test") | _goals_run("non-rust-gates")
    missing = _lint_prerequisites() - run
    assert not missing, f"no CI job runs these `make lint` goals: {sorted(missing)}"
