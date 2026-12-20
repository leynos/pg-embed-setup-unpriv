"""Validate the reviewed root archive command sequence.

The runtime recorder tests cover permissions, environment and cleanup. This
contract bounds which commands CI may execute and the order of the privilege
transition. Ignore indentation and standalone comments while retaining
quotes, which determine whether Bash expands variables.
"""

from __future__ import annotations

from root_archive_fixture import _ROOT_SCRIPT

ROOT_STEP = "Build and run nextest archives (root)"


def _invocations(script: str) -> list[str]:
    """Preserve shell syntax, including the quotes around forwarded arguments."""
    commands = []
    continued = False
    for raw in script.splitlines():
        line = raw.lstrip()
        standalone_comment = not line or line.startswith("#")
        if continued or not standalone_comment:
            commands.append(line)
            continued = line.endswith("\\")
    return commands


def _sequence_faults(script: str) -> list[str]:
    """Reject commands outside the reviewed sequence, including reordered doctests."""
    if _invocations(script) == _invocations(_ROOT_SCRIPT):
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
