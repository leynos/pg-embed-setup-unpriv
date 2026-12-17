"""Read the three release workflows for the publishing contracts.

`release.yml` publishes, `release-package.yml` packages a candidate, and
`release-dry-run.yml` calls it for pull requests and manual rehearsals. The
contracts that hold them share these readers, so each reads the files through
the strict `workflow_reader` loader, which refuses a duplicate key that
`yaml.safe_load` would silently drop.

Examples
--------
>>> workflow(RELEASE).document["name"]
'Release'
>>> "runs-on" in job(RELEASE, "require-main")
True
"""

from __future__ import annotations

import subprocess
import typing as typ
from pathlib import Path

from workflow_reader import WORKFLOW_PREFIX, Workflow

REPOSITORY_ROOT: typ.Final = Path(__file__).resolve().parents[2]
WORKFLOWS: typ.Final = REPOSITORY_ROOT / WORKFLOW_PREFIX

#: The workflow crates.io trusts: the only file that declares a publishing job.
RELEASE: typ.Final = "release.yml"
#: The reusable, read-only packaging workflow.
PACKAGE: typ.Final = "release-package.yml"
#: The pull-request caller of the packaging workflow.
DRY_RUN: typ.Final = "release-dry-run.yml"
RELEASE_WORKFLOWS: typ.Final = (RELEASE, PACKAGE, DRY_RUN)


def workflow_text(name: str) -> str:
    """Return one workflow file's text.

    Parameters
    ----------
    name : str
        The file name under `.github/workflows`.

    Returns
    -------
    str
        The file's contents.
    """
    return (WORKFLOWS / name).read_text(encoding="utf-8")


def workflow(name: str) -> Workflow:
    """Parse one workflow through the strict loader.

    Parameters
    ----------
    name : str
        The file name under `.github/workflows`.

    Returns
    -------
    Workflow
        The parsed workflow, with its triggers.
    """
    return Workflow.parse(f"{WORKFLOW_PREFIX}{name}", workflow_text(name))


def jobs(name: str) -> dict[str, dict[str, typ.Any]]:
    """Return every job of one workflow, by identifier.

    Parameters
    ----------
    name : str
        The file name under `.github/workflows`.

    Returns
    -------
    dict[str, dict[str, typing.Any]]
        Job identifier to job mapping, in file order.
    """
    return dict(workflow(name).jobs())


def job(name: str, job_id: str) -> dict[str, typ.Any]:
    """Return one job, failing when the workflow has none of that name.

    Parameters
    ----------
    name : str
        The file name under `.github/workflows`.
    job_id : str
        The job's identifier.

    Returns
    -------
    dict[str, typing.Any]
        The job mapping.
    """
    found = jobs(name)
    assert job_id in found, f"{name} has no job named {job_id}"
    return found[job_id]


def position(body: dict[str, typ.Any], fragment: str) -> int:
    """Return the index of the one step whose command or action has `fragment`.

    Parameters
    ----------
    body : dict[str, typing.Any]
        A job mapping.
    fragment : str
        Text to find in a step's `run` or `uses`.

    Returns
    -------
    int
        The step's index in the job.

    Examples
    --------
    >>> position({"steps": [{"run": "true"}, {"uses": "a/b@c"}]}, "a/b")
    1
    """
    matching = [
        index
        for index, step in enumerate(body["steps"])
        if fragment in step.get("run", "") or fragment in step.get("uses", "")
    ]
    assert len(matching) == 1, f"expected one step for {fragment!r}, saw {matching}"
    return matching[0]


def needs(body: dict[str, typ.Any]) -> list[str]:
    """Return the jobs a job names in `needs`, whichever way it is written.

    Parameters
    ----------
    body : dict[str, typing.Any]
        A job mapping.

    Returns
    -------
    list[str]
        The needed job identifiers, in declared order.

    Examples
    --------
    >>> needs({"needs": "a"}), needs({"needs": ["a", "b"]}), needs({})
    (['a'], ['a', 'b'], [])
    """
    declared = body.get("needs", [])
    return [declared] if isinstance(declared, str) else list(declared)


def ancestors(name: str, job_id: str) -> set[str]:
    """Return every job that must finish before `job_id` may start.

    Parameters
    ----------
    name : str
        The file name under `.github/workflows`.
    job_id : str
        The job whose transitive `needs` are wanted.

    Returns
    -------
    set[str]
        The identifiers of every job reachable through `needs`.
    """
    graph = {identifier: needs(body) for identifier, body in jobs(name).items()}
    found: set[str] = set()
    pending = list(graph[job_id])
    while pending:
        current = pending.pop()
        if current not in found:
            found.add(current)
            pending.extend(graph[current])
    return found


def make_dry_run(*arguments: str) -> subprocess.CompletedProcess[str]:
    """Return what `make --dry-run` would do, without checking its status.

    Parameters
    ----------
    *arguments : str
        The target, then any `NAME=value` variable assignments.

    Returns
    -------
    subprocess.CompletedProcess[str]
        The finished process, with its captured output.
    """
    return subprocess.run(
        ["make", "--no-print-directory", "--dry-run", *arguments],
        cwd=REPOSITORY_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
