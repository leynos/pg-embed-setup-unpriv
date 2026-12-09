"""Run the Loom processes and describe the environment they see.

Every external effect the runner needs lives here: starting a child with a
deadline, composing the commands, overlaying the profile, and reading the
facts the summary records. Keeping the seam in one module lets the behavioural
tests replace it with a fake and assert the exact commands and environments.

Examples
--------
>>> build_command("cargo")[:3]
['cargo', 'test', '--locked']
>>> model_command(Path("/tmp/t"), "a::b")[1:3]
['a::b', '--exact']
"""

from __future__ import annotations

import os
import signal
import subprocess
import tomllib
import typing as typ
from collections.abc import Callable, Mapping
from dataclasses import dataclass
from pathlib import Path

from loom_discovery import LOOM_FEATURE

#: Variables that would silently change Loom's exploration bounds.
REJECTED_VARIABLES: typ.Final = (
    "LOOM_MAX_BRANCHES",
    "LOOM_MAX_PERMUTATIONS",
    "LOOM_MAX_DURATION",
    "LOOM_MAX_PREEMPTIONS",
    "LOOM_CHECKPOINT_FILE",
    "LOOM_CHECKPOINT_INTERVAL",
)

#: The variable the Rust model runner reads to select a profile.
PROFILE_VARIABLE: typ.Final = "PG_EMBED_LOOM_PROFILE"


@dataclass(frozen=True)
class Completed:
    """The result of one child process.

    Attributes
    ----------
    returncode : int
        The exit code, negative when a signal ended the process.
    stdout : str
        The captured standard output.
    stderr : str
        The captured standard error.
    timed_out : bool
        Whether the deadline killed the process.
    reaped : bool
        Whether the child was reaped. A process stuck in uninterruptible I/O
        cannot be, and the run must not wait on it without a bound.
    """

    returncode: int
    stdout: str
    stderr: str
    timed_out: bool = False
    reaped: bool = True


#: Signature of the function that runs one child process.
type Runner = Callable[[list[str], Path, Mapping[str, str], float | None], Completed]

#: How long reaping may wait after the deadline killed the process group.
REAP_SECONDS: typ.Final = 5.0


def _kill_process_group(process: subprocess.Popen[str]) -> None:
    """Kill the child and the processes it started, tolerating an exit race.

    The child leads its own session, so a signal to its process group reaches
    descendants that inherited the output pipes. Killing only the direct child
    would leave such a descendant running and `communicate` waiting on the open
    pipe, past the deadline the caller asked for.
    """
    kill_group = getattr(os, "killpg", None)
    if kill_group is not None:
        try:
            kill_group(process.pid, signal.SIGKILL)
            return
        except (ProcessLookupError, PermissionError):
            pass
    process.kill()


def reap_killed_process(process: subprocess.Popen[str]) -> tuple[str, str, bool]:
    """Collect a killed child's output, bounding the final wait.

    Returns
    -------
    tuple[str, str, bool]
        The remaining standard output and error, and whether the child was
        reaped. A child stuck in uninterruptible I/O is reported as unreaped
        rather than blocking the run past its budget.

    Examples
    --------
    Reaping is exercised against real processes in the behavioural tests;
    this helper needs a live child, so it has no inline example.
    """
    try:
        stdout, stderr = process.communicate(timeout=REAP_SECONDS)
        return stdout, stderr, True
    except subprocess.TimeoutExpired:
        process.kill()
        try:
            process.wait(timeout=REAP_SECONDS)
        except subprocess.TimeoutExpired:
            return "", "", False
        return "", "", True


def run_process(
    command: list[str],
    cwd: Path,
    environment: Mapping[str, str],
    timeout: float | None = None,
) -> Completed:
    """Run `command` in `cwd`, killing and reaping its process group at `timeout`.

    Examples
    --------
    >>> run_process(["true"], Path.cwd(), {}).returncode
    0
    """
    # The argv is composed by this module and never passes through a shell.
    # `start_new_session` makes the child the leader of a new process group,
    # so a deadline can terminate everything it starts, not just itself.
    process = subprocess.Popen(  # noqa: S603
        command,
        cwd=cwd,
        env=dict(environment),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        start_new_session=True,
    )
    try:
        stdout, stderr = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        _kill_process_group(process)
        stdout, stderr, reaped = reap_killed_process(process)
        returncode = process.returncode if process.returncode is not None else -1
        return Completed(
            returncode, stdout, stderr, timed_out=True, reaped=reaped
        )
    return Completed(process.returncode, stdout, stderr)


def rejected_variables(environment: Mapping[str, str]) -> list[str]:
    """Return the Loom limit variables present in `environment`.

    Examples
    --------
    >>> rejected_variables({"LOOM_MAX_BRANCHES": "1", "LOOM_LOG": "1"})
    ['LOOM_MAX_BRANCHES']
    """
    return sorted(name for name in REJECTED_VARIABLES if name in environment)


def build_command(cargo: str) -> list[str]:
    """Return the command that builds the test binary once.

    Examples
    --------
    >>> build_command("cargo")[:3]
    ['cargo', 'test', '--locked']
    """
    return [
        cargo,
        "test",
        "--locked",
        "--features",
        LOOM_FEATURE,
        "--lib",
        "--no-run",
        "--message-format=json",
    ]


def model_command(executable: Path, name: str) -> list[str]:
    """Return the command that runs exactly one model.

    Examples
    --------
    >>> model_command(Path("/tmp/t"), "a::b")[1:3]
    ['a::b', '--exact']
    """
    return [
        str(executable),
        name,
        "--exact",
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ]


def build_environment(inherited: Mapping[str, str]) -> dict[str, str]:
    """Return the build environment, forwarding `RUSTFLAGS` as an overlay.

    The Makefile composes the repository's standard flags into `RUSTFLAGS`
    before invoking this script, so the value is forwarded explicitly rather
    than left to inheritance.

    Examples
    --------
    >>> build_environment({"RUSTFLAGS": "-Zthreads=8"})["RUSTFLAGS"]
    '-Zthreads=8'
    """
    environment = dict(inherited)
    if "RUSTFLAGS" in inherited:
        environment["RUSTFLAGS"] = inherited["RUSTFLAGS"]
    return environment


def model_environment(
    inherited: Mapping[str, str], profile: str
) -> dict[str, str]:
    """Return the environment one model runs in.

    Examples
    --------
    >>> model_environment({}, "scheduled")["PG_EMBED_LOOM_PROFILE"]
    'scheduled'
    """
    return {**inherited, PROFILE_VARIABLE: profile}


def loom_version(lockfile: str) -> str:
    """Return the `loom` version pinned in a `Cargo.lock` document.

    Examples
    --------
    >>> loom_version('[[package]]\\nname = "loom"\\nversion = "0.7.2"\\n')
    '0.7.2'
    >>> loom_version("")
    'unknown'
    """
    try:
        document = tomllib.loads(lockfile)
    except tomllib.TOMLDecodeError:
        return "unknown"
    packages = document.get("package")
    if not isinstance(packages, list):
        return "unknown"
    for package in packages:
        if isinstance(package, dict) and package.get("name") == "loom":
            version = package.get("version")
            return version if isinstance(version, str) else "unknown"
    return "unknown"


def tool_version(
    runner: Runner,
    program: str,
    repo: Path,
    environment: Mapping[str, str],
    timeout: float = 60.0,
) -> str:
    """Return the first line of `program --version`, or `unknown`."""
    completed = runner([program, "--version"], repo, environment, timeout)
    first = completed.stdout.strip().splitlines()
    return first[0] if completed.returncode == 0 and first else "unknown"


def log_name(name: str) -> str:
    """Return a filesystem-safe log name for a model."""
    return name.replace("::", "__") + ".log"


def commit_under_test(repo: Path, environment: Mapping[str, str]) -> str:
    """Return the commit under test."""
    if sha := environment.get("GITHUB_SHA"):
        return sha
    try:
        # Fixed argv, no shell; `git` resolves through PATH by design.
        completed = subprocess.run(  # noqa: S603
            ["git", "rev-parse", "HEAD"],  # noqa: S607
            cwd=repo,
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError:
        return "unknown"
    return completed.stdout.strip() or "unknown"
