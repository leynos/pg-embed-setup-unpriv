"""Hold CI and the local gate to testing the scripts a release depends on.

A release runs rarely, so a script that broke since the last one would be found
on release day. These contracts keep the scripts' tests in the blocking lane
and in `make all`.

Adapted from `tests/workflow_contracts/release_scripts_lane_test.py` in
`leynos/wireframe`.
"""

from __future__ import annotations

import re

from release_workflows import REPOSITORY_ROOT, job, make_dry_run

CI = "ci.yml"
COMMAND = "make test-release-scripts"
#: The leg of the privilege matrix that runs every gate that is not a test of
#: privilege itself.
GATE_LEG = "${{ matrix.privilege == 'unprivileged' }}"


def test_build_test_runs_the_release_script_tests() -> None:
    """Exactly one step runs them, on the gate leg, and a failure fails the job."""
    steps = job(CI, "build-test")["steps"]
    matching = [step for step in steps if step.get("run") == COMMAND]
    assert len(matching) == 1, f"build-test must run `{COMMAND}` exactly once"
    assert matching[0].get("if") == GATE_LEG, "the step must run on the gate leg alone"
    assert not matching[0].get("continue-on-error"), "a failure must fail the job"
    uv = next(index for index, step in enumerate(steps) if "setup-uv@" in step.get("uses", ""))
    assert uv < steps.index(matching[0]), "the target needs uv, which must be set up first"


def test_the_target_runs_every_test_and_doctest() -> None:
    """The target collects the whole directory, with doctests, on Python 3.14."""
    result = make_dry_run("test-release-scripts")
    assert result.returncode == 0, result.stderr
    command = " ".join(result.stdout.replace("\\\n", " ").split())
    assert "--python 3.14" in command
    assert command.endswith("--doctest-modules scripts/release")
    assert "PYTHONPATH=scripts/release:scripts/release/tests" in command


def test_the_commit_gate_runs_the_release_script_tests() -> None:
    """`make all` is the local gate, so the scripts' tests are part of it."""
    makefile = (REPOSITORY_ROOT / "Makefile").read_text(encoding="utf-8")
    (prerequisites,) = re.findall(r"^all:([^#\n]*)", makefile, flags=re.MULTILINE)
    assert "test-release-scripts" in prerequisites.split()
