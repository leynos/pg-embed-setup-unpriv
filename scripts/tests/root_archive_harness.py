"""Run the root archive CI step against recording command stand-ins.

install_stubs copies the programs from the adjacent root_archive_data
directory so run_root_script needs no root privileges, live Cargo or Rust
compilation. It returns a HarnessResult with the recorded events for
test_root_archive_execution.py to check. remove_created clears leftover
directories. The separate root_archive_judge.py checks the command contract.
"""

from __future__ import annotations

import json
import os
import shlex
import shutil
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any

_FIXTURES = Path(__file__).with_name("root_archive_data")


@dataclass(frozen=True)
class HarnessResult:
    """The script's result and the events its stand-ins recorded.

    Attributes
    ----------
    completed : subprocess.CompletedProcess
        Shell status and captured output.
    records : list[dict]
        Events in execution order.
    created_dirs : list[Path]
        Temporary paths to check for cleanup.
    """

    completed: subprocess.CompletedProcess[str]
    records: list[dict[str, Any]]
    created_dirs: list[Path]

    @property
    def commands(self) -> list[dict[str, Any]]:
        """Records made by cargo, make and sudo commands.

        Returns
        -------
        list[dict]
            Command events in invocation order, excluding directory creation.
        """
        return [
            record
            for record in self.records
            if record.get("cmd") in {"sudo", "cargo", "make"}
        ]


def install_stubs(bin_dir: Path) -> None:
    """Write recording stand-ins for mktemp, sudo, cargo and make.

    Parameters
    ----------
    bin_dir : Path
        Directory to create and populate with executable wrappers.

    Returns
    -------
    None
        The wrappers and their Python implementations are written in place.

    Raises
    ------
    OSError
        If a directory, script or executable permission cannot be written.
    """
    bin_dir.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(_FIXTURES / "recording.py", bin_dir / "recording.py")
    for name in ("mktemp", "sudo", "cargo", "make"):
        script = bin_dir / f"{name}.py"
        shutil.copyfile(_FIXTURES / f"{name}.py", script)
        executable = bin_dir / name
        wrapper = (
            "#!/bin/sh\n"
            'exec "$PYTHON_EXECUTABLE" '
            f'{shlex.quote(str(script))} "$@"\n'
        )
        executable.write_text(wrapper, encoding="utf-8")
        executable.chmod(0o755)


def run_root_script(
    script: str,
    tmp_path: Path,
    *,
    fail_command: str | None = None,
) -> HarnessResult:
    """Run a root step script with recording stand-ins in `tmp_path`.

    Parameters
    ----------
    script : str
        Shell script to execute with Bash's error and pipeline checks enabled.
    tmp_path : Path
        Existing working directory for the stub executables and event log.
    fail_command : str or None
        Optional command category for which a stand-in injects a failure.

    Returns
    -------
    HarnessResult
        Completed process, recorded events and created temporary directories.
        Shell failures are captured in the process result without raising.

    Raises
    ------
    OSError
        If setup, process launch or event-log reading fails.
    ValueError
        If an event-log line contains invalid JSON.
    """
    bin_dir = tmp_path / "bin"
    install_stubs(bin_dir)
    record = tmp_path / "events.jsonl"
    env = os.environ.copy()
    env.update(
        HOME=str(tmp_path),
        CARGO_HOME=str(tmp_path / "cargo-home"),
        RUSTUP_HOME=str(tmp_path / "rustup-home"),
        GITHUB_TOKEN="test-token",
        PYTHON_EXECUTABLE=sys.executable,
        PWD=str(tmp_path),
        RUSTC_WRAPPER="sccache",
        PATH=f"{bin_dir}:/usr/bin:/bin",
        RECORD=str(record),
        STUB_ROOT=str(tmp_path / "temp-dirs"),
    )
    if fail_command is not None:
        env["STUB_FAIL_COMMAND"] = fail_command
    completed = subprocess.run(
        ["bash", "-e", "-o", "pipefail", "-c", script],
        cwd=tmp_path,
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    records: list[dict[str, Any]] = []
    if record.exists():
        records = [
            json.loads(line)
            for line in record.read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
    created = [
        Path(str(record["path"]))
        for record in records
        if record.get("cmd") == "mktemp"
    ]
    return HarnessResult(completed, records, created)


def remove_created(result: HarnessResult) -> None:
    """Remove directories a mutated script may have left behind.

    Parameters
    ----------
    result : HarnessResult
        Execution result identifying the directories created by the script.

    Returns
    -------
    None
        Attempts to remove each recorded directory in place. Missing paths
        and filesystem removal errors are ignored during test cleanup.
    """
    for directory in result.created_dirs:
        shutil.rmtree(directory, ignore_errors=True)
