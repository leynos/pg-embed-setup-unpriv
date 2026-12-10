"""Real-process tests for the Loom runner command line.

The behavioural tests call the runner in-process. These start the script the
way a developer does, so a Cyclopts option that stops validating, or a script
that fails to start, is caught before a Loom run.
"""

from __future__ import annotations

import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "scripts" / "loom_runner.py"


def test_an_unknown_profile_is_rejected_before_anything_is_built() -> None:
    """Cyclopts refuses a profile outside the two the runner defines."""
    result = subprocess.run(
        [sys.executable, str(SCRIPT), "--profile", "nope"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )

    output = result.stdout + result.stderr
    assert result.returncode != 0, "an unknown profile must fail the command"
    assert "Invalid value" in output, output


def test_the_help_text_is_available() -> None:
    """The script starts and describes its options without a repository build."""
    result = subprocess.run(
        [sys.executable, str(SCRIPT), "--help"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )

    output = result.stdout + result.stderr
    assert result.returncode == 0, output
    assert "--profile" in output
    assert "--manifest" in output
