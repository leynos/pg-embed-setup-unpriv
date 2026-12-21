"""Validate the reviewed root archive command sequence.

The runtime recorder tests cover permissions, environment and cleanup. This
contract bounds which commands CI may execute and the order of the privilege
transition. Ignore indentation and standalone comments while retaining
quotes, which determine whether Bash expands variables.
"""

from __future__ import annotations

import shlex

from root_archive_fixture import _ROOT_SCRIPT

ROOT_STEP = "Build and run nextest archives (root)"


def _command(line: str) -> list[str]:
    """Parse arguments and compare file modes by their octal value."""
    args = shlex.split(line, comments=True)
    match args:
        case ["chmod", mode, path]:
            return ["chmod", oct(int(mode, 8)), path]
        case ["install", "-m", mode, *paths]:
            return ["install", "-m", oct(int(mode, 8)), *paths]
        case ["sudo", *rest]:
            # shlex alone cannot distinguish literal from expanded arguments.
            if not line.rstrip().endswith('"$@"'):
                raise ValueError("sudo must forward the original argument vector")
            return ["sudo", *rest]
        case _:
            return args


def _invocations(script: str) -> list[list[str]]:
    """Fold shell continuations before parsing each logical command."""
    logical = script.replace("\\\n", "")
    return [args for line in logical.splitlines() if (args := _command(line))]


def _sequence_faults(script: str) -> list[str]:
    """Reject commands outside the reviewed sequence, including reordered doctests."""
    try:
        actual = _invocations(script)
    except ValueError as error:
        return [f"invalid shell invocation: {error}"]
    if actual == _invocations(_ROOT_SCRIPT):
        return []
    return [
        "does not follow the permitted runner builds, staging and root archive runs; "
        "make test-doc must not run before both archive runs finish"
    ]


def root_faults(step: dict) -> list[str]:
    """Return faults against the root step's cache and privilege boundary.

    Parameters
    ----------
    step : dict
        The root step from the parsed build-test workflow.

    Returns
    -------
    list[str]
        Step-labelled diagnostics, empty for the permitted sequence.
    """
    faults = _sequence_faults(str(step.get("run", "")))
    environment = step.get("env") or {}
    if "RUSTC_WRAPPER" in environment:
        faults.append("overrides the inherited runner RUSTC_WRAPPER in its env")
    return [f"{ROOT_STEP}: {fault}" for fault in faults]
