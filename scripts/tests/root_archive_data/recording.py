"""Collect observable events from root archive command stand-ins.

The root archive harness configures the destination through ``RECORD``. Its
stand-ins call :func:`record` to append JSON Lines describing invocations and
contract failures, which the harness reads back as execution evidence.
"""

import json
import os
from typing import Any


def record(event: dict[str, Any]) -> None:
    """Append one stand-in event to the configured recording file.

    Parameters
    ----------
    event : dict[str, Any]
        JSON-serializable fields describing a command invocation.

    Returns
    -------
    None
        The event is appended as one JSON line.

    Raises
    ------
    KeyError
        If the recording file is absent from the environment.
    OSError
        If the event cannot be appended to the file.
    TypeError
        If the event contains a value JSON cannot encode.
    """
    with open(os.environ["RECORD"], "a", encoding="utf-8") as handle:
        handle.write(json.dumps(event) + "\n")
