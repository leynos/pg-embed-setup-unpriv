"""Real-process tests for the Loom process seam.

The runner's behavioural tests replace the process seam with a fake. These
tests exercise the real `run_process` and its reaping helper, so a deadline
that only killed the direct child, or a final wait with no bound, would fail
here rather than in a Loom run.
"""

from __future__ import annotations

import os
import subprocess
import sys
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

# The scripts are not a package: they are importable only after the path
# insertion above, so these imports cannot precede it.
from loom_process import (  # noqa: E402
    REAP_SECONDS,
    reap_killed_process,
    run_process,
)


def test_run_process_kills_a_child_at_its_deadline(tmp_path: Path) -> None:
    """The real process seam kills and reaps a child that outlives its deadline."""
    started = time.monotonic()

    completed = run_process(["sleep", "30"], tmp_path, dict(os.environ), 0.2)

    elapsed = time.monotonic() - started
    assert completed.timed_out is True, "the deadline must be reported"
    assert completed.returncode is not None and completed.returncode < 0, (
        "the child must be killed by a signal"
    )
    assert elapsed < 5, "the deadline must not wait for the child"


class _StuckProcess:
    """A child that cannot be reaped within the bound."""

    returncode: int | None = None

    def __init__(self) -> None:
        """Record the waits the reaper asks for."""
        self.waits: list[float | None] = []

    def communicate(self, timeout: float | None = None) -> tuple[str, str]:
        """Report that the pipes never closed."""
        raise subprocess.TimeoutExpired("stuck", timeout)

    def kill(self) -> None:
        """Accept the kill the reaper sends."""

    def wait(self, timeout: float | None = None) -> int:
        """Report that the child did not exit inside the bound."""
        self.waits.append(timeout)
        raise subprocess.TimeoutExpired("stuck", timeout)


def test_reaping_a_stuck_child_is_bounded() -> None:
    """The final wait after SIGKILL never exceeds the reap bound."""
    process = _StuckProcess()

    stdout, stderr, reaped = reap_killed_process(process)

    assert (stdout, stderr, reaped) == ("", "", False), (
        "an unkillable child must be reported as unreaped"
    )
    assert process.waits == [REAP_SECONDS], "the wait must be bounded"


def test_run_process_kills_a_descendant_holding_the_pipes(tmp_path: Path) -> None:
    """A pipe-inheriting descendant cannot keep the deadline waiting."""
    script = (
        "import subprocess, sys, time; "
        "subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(10)']); "
        "time.sleep(10)"
    )
    started = time.monotonic()

    completed = run_process(
        [sys.executable, "-c", script], tmp_path, dict(os.environ), 0.3
    )

    elapsed = time.monotonic() - started
    assert completed.timed_out is True, "the deadline must be reported"
    assert elapsed < 5, "the deadline must bound the whole process tree"
