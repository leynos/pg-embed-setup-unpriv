"""Run the script that makes the GitHub release public, against a stand-in `gh`.

`scripts/release/github-release.sh` is the last irreversible step of a release:
it attaches the crate archive that crates.io now serves and removes the draft
flag. These tests execute it, so the order of its calls, its pre-release rule
and its behaviour on a repeated run are held by more than a reading.

Adapted from the `github-release.sh` tests of
`tests/workflow_contracts/release_workflow_test.py` in `leynos/wireframe`. The
script differs: here the draft already exists when it runs.
"""

from __future__ import annotations

import hashlib
import subprocess
import typing as typ

import pytest
from release_stand_ins import path_with, recorded, stand_in
from release_workflows import REPOSITORY_ROOT

if typ.TYPE_CHECKING:
    from pathlib import Path

SCRIPT = REPOSITORY_ROOT / "scripts" / "release" / "github-release.sh"
ARCHIVE = "sample-crate-1.0.0.crate"
#: What the stand-in `gh release view` does: print the draft flag, or fail.
A_DRAFT = "echo true"
A_PUBLIC_RELEASE = "echo false"
NO_RELEASE = "exit 1"


class _Gh(typ.NamedTuple):
    """Describe one scripted `gh`, what it recorded, and what was left behind."""

    status: int
    output: str
    calls: list[str]
    candidate: Path


def _run_github_release(tmp_path: Path, tag: str, view: str) -> _Gh:
    """Run the release script against a stand-in `gh`.

    `view` is the stand-in's answer to `gh release view`.
    """
    log = tmp_path / "calls"
    bin_directory = tmp_path / "bin"
    bin_directory.mkdir()
    stand_in(bin_directory, "gh", log, f'if [[ "$1 $2" == "release view" ]]; then {view}; fi')
    candidate = tmp_path / "candidate"
    candidate.mkdir()
    (candidate / ARCHIVE).write_bytes(b"crate")
    (candidate / "candidate.json").write_text("{}", encoding="utf-8")
    completed = subprocess.run(
        [str(SCRIPT), tag, str(candidate)],
        env={"PATH": path_with(bin_directory)},
        capture_output=True,
        text=True,
        check=False,
    )
    calls = [call.removeprefix("gh ") for call in recorded(log)]
    return _Gh(completed.returncode, completed.stdout + completed.stderr, calls, candidate)


@pytest.mark.parametrize(
    ("tag", "publication"),
    [
        pytest.param("v1.0.0", "--draft=false --prerelease=false --latest", id="stable"),
        pytest.param("v1.0.0-beta1", "--draft=false --prerelease", id="prerelease"),
    ],
)
def test_a_draft_is_filled_and_then_published(
    tmp_path: Path, tag: str, publication: str
) -> None:
    """Upload first, then publish, so a public release is never incomplete.

    A pre-release is published as one, so it never becomes "Latest", and a
    stable release is made the Latest one explicitly.
    """
    result = _run_github_release(tmp_path, tag, A_DRAFT)
    assert result.status == 0, result.output
    verbs = [" ".join(call.split()[:2]) for call in result.calls]
    assert verbs == ["release view", "release upload", "release edit"]
    upload = result.calls[1]
    assert f"{ARCHIVE} " in f"{upload} " and f"{ARCHIVE}.sha256" in upload
    assert "candidate.json" not in upload, "only the crate and its sidecar are assets"
    assert result.calls[2] == f"release edit {tag} {publication}"


def test_the_sidecar_is_a_sha256sum_line_for_the_archive(tmp_path: Path) -> None:
    """The crate's sidecar has the format the binary archives' sidecars use."""
    result = _run_github_release(tmp_path, "v1.0.0", A_DRAFT)
    assert result.status == 0, result.output
    digest = hashlib.sha256(b"crate").hexdigest()
    sidecar = result.candidate / f"{ARCHIVE}.sha256"
    assert sidecar.read_bytes() == f"{digest}  {ARCHIVE}\n".encode("ascii")


def test_a_public_release_is_left_alone(tmp_path: Path) -> None:
    """Published assets are never replaced, so a repeated run changes nothing."""
    result = _run_github_release(tmp_path, "v1.0.0", A_PUBLIC_RELEASE)
    assert result.status == 0, result.output
    assert [call.split()[1] for call in result.calls] == ["view"]


def test_a_missing_draft_is_refused(tmp_path: Path) -> None:
    """The script never creates a release: `create-release` owns the draft."""
    result = _run_github_release(tmp_path, "v1.0.0", NO_RELEASE)
    assert result.status == 1
    assert "no draft release" in result.output
    assert [call.split()[1] for call in result.calls] == ["view"]


@pytest.mark.parametrize("arguments", [(), ("v1.0.0",), ("v1.0.0", "a", "b")])
def test_the_script_needs_a_tag_and_a_candidate(arguments: tuple[str, ...]) -> None:
    """Any other argument count is a usage error, before `gh` is called."""
    completed = subprocess.run(
        [str(SCRIPT), *arguments], capture_output=True, text=True, check=False
    )
    assert completed.returncode == 2
    assert "usage" in completed.stderr
