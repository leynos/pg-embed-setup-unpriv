"""Stand-in programs for the tests that run a release step for real.

A release step shells out to `gh`, `cargo`, `rustup`, `make` or `uv`. The tests
put a recording stand-in first on `PATH`, run the step's own command, and read
back what it called, so a step is exercised without a registry, a toolchain
download or a GitHub release.

Examples
--------
>>> import tempfile
>>> with tempfile.TemporaryDirectory() as directory:
...     log = Path(directory) / "calls"
...     stand_in(Path(directory), "tool", log, "exit 3")
...     path_with(Path(directory)).split(os.pathsep)[0] == directory
True
"""

from __future__ import annotations

import os
import stat
from pathlib import Path


def stand_in(directory: Path, name: str, log: Path, body: str = "") -> None:
    """Write an executable that records its arguments, then runs `body`.

    Parameters
    ----------
    directory : Path
        Where to write the program; the caller puts it on `PATH`.
    name : str
        The program's name, which prefixes each line it records.
    log : Path
        The file each call is appended to, as `<name> <arguments>`.
    body : str
        Bash to run after recording, for example `exit 1`.
    """
    script = directory / name
    script.write_text(
        f'#!/usr/bin/env bash\nprintf "%s %s\\n" "{name}" "$*" >>"{log}"\n{body}\n',
        encoding="utf-8",
    )
    script.chmod(script.stat().st_mode | stat.S_IXUSR)


def path_with(directory: Path) -> str:
    """Return a `PATH` that finds the stand-ins in `directory` first.

    Parameters
    ----------
    directory : Path
        The directory holding the stand-ins.

    Returns
    -------
    str
        `directory` followed by the caller's own `PATH`.
    """
    return f"{directory}{os.pathsep}{os.environ['PATH']}"


def recorded(log: Path) -> list[str]:
    """Return the calls the stand-ins recorded, oldest first.

    Parameters
    ----------
    log : Path
        The file the stand-ins append to.

    Returns
    -------
    list[str]
        One `<name> <arguments>` line per call, or none when nothing ran.
    """
    return log.read_text(encoding="utf-8").splitlines() if log.exists() else []
