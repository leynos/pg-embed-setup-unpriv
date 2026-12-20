"""Run a root archive CI step against recording command stand-ins."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any

_HEADER = """import json
import os
import stat
import sys
import tempfile
from pathlib import Path


def record(event):
    with open(os.environ["RECORD"], "a", encoding="utf-8") as handle:
        handle.write(json.dumps(event) + "\\n")
"""

_MKTEMP = """
args = sys.argv[1:]
root = Path(os.environ["STUB_ROOT"])
root.mkdir(parents=True, exist_ok=True)
created = Path(tempfile.mkdtemp(prefix="mktemp-", dir=str(root)))
created.chmod(0o700)
record({"cmd": "mktemp", "args": args, "path": str(created)})
print(created)
"""

_SUDO = """
args = sys.argv[1:]
if args[:2] != ["-E", "env"]:
    sys.exit(2)
environment = os.environ.copy()
index = 2
while index < len(args) and "=" in args[index] and not args[index].startswith("-"):
    name, value = args[index].split("=", 1)
    environment[name] = value
    index += 1
command = args[index:]
environment["STUB_VIA_SUDO"] = "1"
record(
    {
        "cmd": "sudo",
        "args": args,
        "wrapper": environment.get("RUSTC_WRAPPER"),
    }
)
os.execvpe(command[0], command, environment)
"""

_CARGO = """
args = sys.argv[1:]
event = {
    "cmd": "cargo",
    "args": args,
    "sudo": os.environ.get("STUB_VIA_SUDO") == "1",
    "wrapper": os.environ.get("RUSTC_WRAPPER"),
    "live": os.environ.get("PG_EMBED_REQUIRE_LIVE"),
    "worker": os.environ.get("PG_EMBEDDED_WORKER"),
    "playbook": os.environ.get("PGTESTKIT_TEST_ROOT_PLAYBOOK_BIN"),
}
problems = []
cwd = Path.cwd()
is_runner_command = args[:1] == ["build"] or args[:2] == ["nextest", "archive"]
if is_runner_command and os.environ.get("RUSTC_WRAPPER") != "sccache":
    problems.append("runner command lost the sccache wrapper")
if args[:1] == ["build"]:
    if "--bin" in args and "pg_worker" in args:
        target = cwd / "target" / "debug" / "pg_worker"
    elif "--example" in args and "root_playbook_cluster" in args:
        target = cwd / "target" / "debug" / "examples" / "root_playbook_cluster"
    else:
        record(event | {"problems": ["unsupported build"]})
        sys.exit(2)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("#!/bin/sh\\nexit 0\\n", encoding="utf-8")
    target.chmod(0o755)
elif args[:2] == ["nextest", "archive"]:
    archive = Path(args[args.index("--archive-file") + 1])
    archive.write_text("archive", encoding="utf-8")
    event["archive"] = str(archive)
    event["archive_parent_mode"] = oct(
        stat.S_IMODE(archive.parent.stat().st_mode)
    )
    event["root"] = str(cwd)
elif args[:2] == ["nextest", "run"]:
    archive = Path(args[args.index("--archive-file") + 1])
    remap = Path(args[args.index("--workspace-remap") + 1])
    worker = Path(os.environ.get("PG_EMBEDDED_WORKER", ""))
    playbook = Path(os.environ.get("PGTESTKIT_TEST_ROOT_PLAYBOOK_BIN", ""))
    event.update(
        {
            "archive": str(archive),
            "remap": str(remap),
            "archive_exists": archive.is_file(),
            "archive_parent_mode": oct(stat.S_IMODE(archive.parent.stat().st_mode))
            if archive.parent.exists()
            else None,
            "worker_exists": worker.is_file() and os.access(worker, os.X_OK),
            "playbook_exists": playbook.is_file() and os.access(playbook, os.X_OK),
            "worker_parent_mode": oct(stat.S_IMODE(worker.parent.stat().st_mode))
            if worker.is_absolute() and worker.parent.exists()
            else None,
            "playbook_parent_mode": oct(stat.S_IMODE(playbook.parent.stat().st_mode))
            if playbook.is_absolute() and playbook.parent.exists()
            else None,
        }
    )
    if not event["archive_exists"]:
        problems.append("archive is missing")
    if event["archive_parent_mode"] != "0o700":
        problems.append("archive directory is not private")
    if Path(str(event["remap"])).resolve() != cwd.resolve():
        problems.append("workspace remap does not name the checkout")
    if os.environ.get("STUB_VIA_SUDO") != "1":
        problems.append("root run was not invoked through sudo")
    if os.environ.get("RUSTC_WRAPPER") != "":
        problems.append("root run inherited a wrapper")
    if os.environ.get("PG_EMBED_REQUIRE_LIVE") != "1":
        problems.append("root run lost live-test enforcement")
    for name, path, exists_key in (
        ("worker", worker, "worker_exists"),
        ("playbook", playbook, "playbook_exists"),
    ):
        if not path.is_absolute():
            problems.append(f"{name} path is not absolute")
        if not event[exists_key]:
            problems.append(f"{name} is not executable")
        parent = path.parent
        if not parent.exists() or stat.S_IMODE(parent.stat().st_mode) != 0o755:
            problems.append(f"{name} directory is not traversable")
    if os.environ.get("STUB_FAIL_COMMAND") == "root-run":
        record(event | {"problems": problems + ["injected failure"]})
        sys.exit(5)
else:
    problems.append("unsupported cargo command")
record(event | {"problems": problems})
if problems:
    sys.exit(3)
"""

_MAKE = """
args = sys.argv[1:]
event = {
    "cmd": "make",
    "args": args,
    "sudo": os.environ.get("STUB_VIA_SUDO") == "1",
    "wrapper": os.environ.get("RUSTC_WRAPPER"),
    "live": os.environ.get("PG_EMBED_REQUIRE_LIVE"),
}
problems = []
if args != ["test-doc"]:
    problems.append("unexpected make command")
if event["sudo"]:
    problems.append("make test-doc ran as root")
if event["wrapper"] != "sccache":
    problems.append("make test-doc lost the sccache wrapper")
if event["live"] != "1":
    problems.append("make test-doc lost live-test enforcement")
if os.environ.get("STUB_FAIL_COMMAND") == "make":
    problems.append("injected failure")
record(event | {"problems": problems})
if problems:
    sys.exit(4)
"""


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
    for name, body in (
        ("mktemp", _MKTEMP),
        ("sudo", _SUDO),
        ("cargo", _CARGO),
        ("make", _MAKE),
    ):
        script = bin_dir / f"{name}.py"
        script.write_text(_HEADER + body, encoding="utf-8")
        executable = bin_dir / name
        wrapper = (
            "#!/bin/sh\n"
            'exec "$PYTHON_EXECUTABLE" '
            f'"{script}" "$@"\n'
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
