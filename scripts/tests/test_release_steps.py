"""Run the release workflow's steps against stand-ins, not just read them.

The workflow contracts pin which step runs where. These tests execute the
steps themselves, so a step that always succeeds, or checks the wrong thing,
fails here rather than on release day: the ancestry check against a real
repository, the consumer smoke build against stand-in `rustup` and `cargo`,
the tool installation through `make --dry-run`, and the rehearsal's report
check against a stand-in `make`.

Adapted from `tests/workflow_contracts/release_steps_test.py` in
`leynos/wireframe`.
"""

from __future__ import annotations

import json
import os
import shlex
import shutil
import subprocess
import tomllib
import typing as typ
from pathlib import Path

import pytest
from release_stand_ins import path_with, recorded, stand_in
from release_workflows import PACKAGE, RELEASE, REPOSITORY_ROOT, job, make_dry_run, position

SMOKE = REPOSITORY_ROOT / "scripts" / "release" / "consumer-smoke.sh"
GIT_IDENTITY = {
    "GIT_AUTHOR_NAME": "Release Test",
    "GIT_AUTHOR_EMAIL": "release-test@example.invalid",
    "GIT_COMMITTER_NAME": "Release Test",
    "GIT_COMMITTER_EMAIL": "release-test@example.invalid",
}


def _ancestry_command() -> str:
    """Return the command the `require-main` job runs."""
    (command,) = [step["run"] for step in job(RELEASE, "require-main")["steps"] if "run" in step]
    return command


def _git(cwd: Path, *arguments: str) -> str:
    """Run one Git command with a fixed identity and return its output."""
    environment = {"PATH": os.environ["PATH"], "HOME": str(cwd), **GIT_IDENTITY}
    return subprocess.run(
        ["git", *arguments],
        cwd=cwd,
        env=environment,
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()


class _Clone(typ.NamedTuple):
    """A clone whose `origin/main` is known, with one commit off it."""

    path: Path
    on_main: str
    off_main: str


@pytest.fixture(name="clone")
def clone_fixture(tmp_path: Path) -> _Clone:
    """Build an origin with two commits on `main` and a clone of it.

    The off-main commit branches from the first commit, as a release tagged on
    an unmerged branch would.
    """
    origin = tmp_path / "origin"
    origin.mkdir()
    _git(origin, "init", "--quiet", "--initial-branch=main")
    _git(origin, "commit", "--quiet", "--allow-empty", "-m", "first")
    first = _git(origin, "rev-parse", "HEAD")
    _git(origin, "commit", "--quiet", "--allow-empty", "-m", "second")
    on_main = _git(origin, "rev-parse", "HEAD")
    _git(origin, "switch", "--quiet", "--create", "feature", first)
    _git(origin, "commit", "--quiet", "--allow-empty", "-m", "unmerged")
    off_main = _git(origin, "rev-parse", "HEAD")
    _git(origin, "switch", "--quiet", "main")
    copy = tmp_path / "clone"
    _git(tmp_path, "clone", "--quiet", "--no-local", str(origin), str(copy))
    _git(copy, "fetch", "--quiet", "origin", "feature")
    return _Clone(copy, on_main, off_main)


@pytest.mark.parametrize(("commit", "expected"), [("on_main", 0), ("off_main", 1)])
def test_the_ancestry_step_accepts_only_a_commit_on_main(
    clone: _Clone, commit: str, expected: int
) -> None:
    """The step succeeds for a commit on `main` and fails for any other."""
    completed = subprocess.run(
        ["bash", "-c", _ancestry_command()],
        cwd=clone.path,
        env={"PATH": os.environ["PATH"], "GITHUB_SHA": getattr(clone, commit)},
        capture_output=True,
        text=True,
        check=False,
    )
    assert completed.returncode == expected, completed.stderr


class _Smoke(typ.NamedTuple):
    """The outcome of one smoke run, and the consumer it asked Cargo to check."""

    status: int
    output: str
    calls: list[str]
    manifest: str
    source: str


def _run_smoke(tmp_path: Path, manifest: str, *arguments: str, cargo_exit: int = 0) -> _Smoke:
    """Run a copy of the smoke script beside `manifest`, with stand-ins.

    The script finds `Cargo.toml` two directories above itself, so it is
    copied into a throwaway repository layout. The `cargo` stand-in saves the
    consumer it is asked to check, then exits with `cargo_exit`.
    """
    root = tmp_path / "repository"
    (root / "scripts" / "release").mkdir(parents=True)
    shutil.copy2(SMOKE, root / "scripts" / "release" / SMOKE.name)
    (root / "Cargo.toml").write_text(manifest, encoding="utf-8")
    bin_directory = tmp_path / "bin"
    bin_directory.mkdir()
    log = tmp_path / "calls"
    saved = tmp_path / "consumer"
    saved.mkdir()
    stand_in(bin_directory, "rustup", log)
    stand_in(
        bin_directory,
        "cargo",
        log,
        f'cp Cargo.toml src/lib.rs "{saved}"; exit {cargo_exit}',
    )
    completed = subprocess.run(
        [str(root / "scripts" / "release" / SMOKE.name), *arguments],
        env={"PATH": path_with(bin_directory)},
        capture_output=True,
        text=True,
        check=False,
    )

    def read(name: str) -> str:
        """Return a file the stand-in saved, or nothing when Cargo never ran."""
        path = saved / name
        return path.read_text(encoding="utf-8") if path.exists() else ""

    return _Smoke(
        completed.returncode,
        completed.stdout + completed.stderr,
        recorded(log),
        read("Cargo.toml"),
        read("lib.rs"),
    )


WITH_MSRV = '[package]\nname = "sample-crate"\nrust-version = "1.85"\n'
WITH_LIBRARY = f'{WITH_MSRV}\n[lib]\nname = "sample_library"\n\n[[bin]]\nname = "tool"\n'


def test_the_smoke_needs_exactly_one_version(tmp_path: Path) -> None:
    """A missing version is a usage error, before any toolchain is touched."""
    result = _run_smoke(tmp_path, WITH_MSRV)
    assert result.status == 2
    assert "usage" in result.output
    assert result.calls == []


@pytest.mark.parametrize(
    ("manifest", "missing"),
    [
        pytest.param('[package]\nname = "sample-crate"\n', "rust-version", id="no-msrv"),
        pytest.param('[package]\nrust-version = "1.85"\n', "package name", id="no-name"),
    ],
)
def test_the_smoke_refuses_a_manifest_it_cannot_read(
    tmp_path: Path, manifest: str, missing: str
) -> None:
    """Without a name or a declared MSRV the script fails before installing anything."""
    result = _run_smoke(tmp_path, manifest, "1.0.0")
    assert result.status == 1
    assert missing in result.output
    assert result.calls == []


@pytest.mark.parametrize(
    ("manifest", "library"),
    [
        pytest.param(WITH_MSRV, "sample_crate", id="library-named-after-the-package"),
        pytest.param(WITH_LIBRARY, "sample_library", id="library-named-by-the-manifest"),
    ],
)
def test_the_smoke_checks_the_exact_release_on_the_minimum_rust_version(
    tmp_path: Path, manifest: str, library: str
) -> None:
    """The consumer pins the crate exactly, uses its library, and builds on the MSRV."""
    result = _run_smoke(tmp_path, manifest, "1.0.0-alpha1")
    assert result.status == 0, result.output
    assert result.calls == [
        "rustup toolchain install 1.85 --profile minimal --no-self-update",
        "cargo +1.85 check",
    ]
    for line in ('sample-crate = "=1.0.0-alpha1"', 'rust-version = "1.85"'):
        assert line in result.manifest
    assert f"pub use {library};" in result.source


def test_the_smoke_reads_the_real_manifest_as_cargo_does(tmp_path: Path) -> None:
    """The script's line reader and a TOML parser agree about this repository.

    The script reads three values without a TOML parser, so a manifest edit it
    cannot follow (a reordered table, an inline comment) is caught here.
    """
    text = (REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8")
    manifest = tomllib.loads(text)
    package = manifest["package"]
    library = manifest.get("lib", {}).get("name", package["name"].replace("-", "_"))

    result = _run_smoke(tmp_path, text, "1.0.0")

    assert result.status == 0, result.output
    assert result.calls[0].startswith(f"rustup toolchain install {package['rust-version']} ")
    assert f'{package["name"]} = "=1.0.0"' in result.manifest
    assert f"pub use {library};" in result.source


def test_the_smoke_fails_when_the_consumer_does_not_build(tmp_path: Path) -> None:
    """A failing `cargo check` fails the smoke instead of reporting success."""
    result = _run_smoke(tmp_path, WITH_MSRV, "1.0.0", cargo_exit=101)
    assert result.status == 101
    assert "consumer smoke: sample-crate" not in result.output


def test_the_tool_is_installed_from_the_lock_without_running_it() -> None:
    """`install-lading` syncs the locked project and runs nothing else."""
    (command,) = make_dry_run("install-lading").stdout.splitlines()
    assert "sync --python 3.14 --project tools/lading --locked" in command
    assert " run " not in command


def test_the_upload_runs_only_what_was_installed() -> None:
    """`publish-crates` cannot sync, while `publish-check` stays locked."""
    upload = make_dry_run("publish-crates", "EXPECTED_DIGESTS=/candidate/digests").stdout
    assert "--project tools/lading --no-sync lading publish" in upload
    assert "--locked lading" not in upload
    rehearsal = make_dry_run("publish-check").stdout
    assert "--project tools/lading --locked lading publish" in rehearsal


def _uv_environment() -> dict[str, str]:
    """Return what the nested `uv` needs to find its cache and interpreters."""
    return {
        name: value
        for name, value in os.environ.items()
        if name == "HOME" or name.startswith("UV_")
    }


@pytest.mark.parametrize(
    ("lading_status", "outcome", "expected_error"),
    [
        pytest.param(0, "verified", "", id="verified"),
        pytest.param(7, "verified", "digest mismatch", id="lading-refuses-digest"),
        pytest.param(0, "mismatch", "rehearsal did not verify", id="report-refused"),
    ],
)
def test_the_rehearsal_checks_exit_status_and_report(
    tmp_path: Path, lading_status: int, outcome: str, expected_error: str
) -> None:
    """A mismatch from lading or from its printed report fails CI."""
    body = job(PACKAGE, "package")
    command = body["steps"][position(body, "make publish-check")]["run"]

    candidate = tmp_path / "release-candidate"
    candidate.mkdir()
    record = {
        "commit": "a" * 40,
        "tag": "",
        "crates": [{"name": "sample-crate", "version": "1.0.0", "sha256": "a" * 64}],
    }
    (candidate / "candidate.json").write_text(json.dumps(record), encoding="utf-8")

    calls = tmp_path / "calls"
    # Keep uv's interpreter selection. These contracts run on Python 3.13
    # while the release commands request Python 3.14.
    uv = shutil.which("uv")
    assert uv is not None, "running this workflow contract requires uv"
    stand_in(tmp_path, "uv", calls, f'exec {shlex.quote(uv)} "$@"')
    report = (
        "Archive checks against expected-digests:",
        f"- sample-crate 1.0.0: {outcome} (dry-run publish archive matches)",
    )
    print_report = "printf '%s\\n' " + " ".join(shlex.quote(line) for line in report)
    refuse = f"{print_report}\nprintf '%s\\n' 'digest mismatch' >&2\nexit {lading_status}"
    stand_in(tmp_path, "make", calls, refuse if lading_status else print_report)

    completed = subprocess.run(
        ["bash", "-c", command],
        cwd=REPOSITORY_ROOT,
        env={**_uv_environment(), "PATH": path_with(tmp_path), "RUNNER_TEMP": str(tmp_path)},
        capture_output=True,
        text=True,
        check=False,
    )

    if expected_error:
        assert completed.returncode != 0
        assert expected_error in completed.stderr
    else:
        assert completed.returncode == 0, completed.stderr
