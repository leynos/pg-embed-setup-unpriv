"""Exercise the live root archive step from .github/workflows/ci.yml.

Use ROOT_STEP and root_faults from root_archive_judge.py to identify and
check the step, then run it through root_archive_harness.py to observe
commands and cleanup. Mutations of the independent root_archive_fixture.py
script check how the harness handles invalid invocations.
"""

from pathlib import Path
from typing import Any

import pytest
from root_archive_fixture import _changed
from root_archive_harness import HarnessResult, remove_created, run_root_script
from root_archive_judge import ROOT_STEP, root_faults
from workflow_reader import Workflow


def _commands(result: HarnessResult, command: str) -> list[dict[str, Any]]:
    """Return the recorded commands of one kind."""
    return [record for record in result.commands if record["cmd"] == command]


@pytest.fixture(scope="module")
def live_script() -> str:
    """Read the real step and check its invocation shape before recording it.

    Returns
    -------
    str
        The shell script from the root archive workflow step, after its parsed
        invocation shape has passed the root-step contract check.
    """
    path = ".github/workflows/ci.yml"
    text = (Path(__file__).resolve().parents[2] / path).read_text(encoding="utf-8")
    workflow = Workflow.parse(path, text)
    step = next(step for _, step in workflow.steps() if step.get("name") == ROOT_STEP)
    faults = root_faults(step)
    assert not faults, faults
    return str(step["run"])


@pytest.fixture
def root_result(tmp_path: Path, live_script: str) -> HarnessResult:
    """Run the permitted script once for each independent boundary assertion.

    Parameters
    ----------
    tmp_path : Path
        Isolated checkout for the recording commands and their event log.
    live_script : str
        Validated shell script from the root workflow step.

    Returns
    -------
    HarnessResult
        Successful execution with no contract violations in the command log.
    """
    result = run_root_script(live_script, tmp_path)
    assert result.completed.returncode == 0, result.completed.stderr
    assert not any(record.get("problems") for record in result.commands), result.commands
    return result


def test_wrapper_preserves_literal_paths(tmp_path: Path) -> None:
    """Shell expansion must not change the path to a recording program."""
    checkout = tmp_path / "runner's $HOME"
    checkout.mkdir()
    result = run_root_script("PG_EMBED_REQUIRE_LIVE=1 make test-doc", checkout)
    assert result.completed.returncode == 0, result.completed.stderr
    assert [event["args"] for event in result.commands] == [["test-doc"]]


def _cargo_commands(result: HarnessResult, args: list[str]) -> list[dict[str, Any]]:
    """Select Cargo records by their leading command arguments."""
    return [record for record in _commands(result, "cargo") if record["args"][:len(args)] == args]


def test_runner_builds_keep_sccache(root_result: HarnessResult) -> None:
    """The worker build runs as the runner with the inherited cache wrapper."""
    builds = _cargo_commands(root_result, ["build"])
    assert [(record["binary"], record["all_features"]) for record in builds] == [
        ("pg_worker", True),
    ], 'the worker must be built with all features'
    assert [(record["sudo"], record["wrapper"]) for record in builds] == [
        (False, "sccache"),
    ], 'the worker build must inherit sccache as the runner'


def test_archive_builds_keep_private_runner_paths(
    root_result: HarnessResult, tmp_path: Path,
) -> None:
    """Archive creation preserves runner ownership and private staging."""
    archives = _cargo_commands(root_result, ["nextest", "archive"])
    observed = [
        (record["sudo"], record["wrapper"], record["archive_parent_mode"],
         Path(str(record["root"])).resolve())
        for record in archives
    ]
    assert observed == [(False, "sccache", "0o700", tmp_path.resolve())] * 2, 'both archives must be built as the runner with sccache in private directories'


def test_root_runs_use_both_built_archives(root_result: HarnessResult) -> None:
    """Root executes each archive in build order."""
    archives = _cargo_commands(root_result, ["nextest", "archive"])
    runs = _cargo_commands(root_result, ["nextest", "run"])
    assert len(runs) == 2, 'exactly two root archive runs are required'
    assert [record["archive"] for record in runs] == [record["archive"] for record in archives], 'root must run the same archives in build order'


@pytest.mark.parametrize(
    ("field", "expected"),
    [
        ("sudo", True), ("wrapper", ""), ("live", "1"),
        ("archive_exists", True), ("archive_parent_mode", "0o700"),
        ("worker_exists", True),
        ("worker_parent_mode", "0o755"),
    ],
)
def test_root_runs_preserve_the_privilege_boundary(
    root_result: HarnessResult, field: str, expected: object,
) -> None:
    """Each root invocation receives the reviewed execution environment."""
    runs = _cargo_commands(root_result, ["nextest", "run"])
    assert [record[field] for record in runs] == [expected, expected], f'both root runs must preserve the expected value for {field}'


def test_root_runs_remap_the_workspace(root_result: HarnessResult, tmp_path: Path) -> None:
    """Both archives resolve workspace data in the current checkout."""
    runs = _cargo_commands(root_result, ["nextest", "run"])
    assert [Path(str(record["remap"])).resolve() for record in runs] == [tmp_path.resolve()] * 2, 'both root runs must remap to the current workspace'


def test_root_worker_uses_an_absolute_staging_path(root_result: HarnessResult) -> None:
    """The worker executable is staged at an absolute path."""
    run = _cargo_commands(root_result, ["nextest", "run"])[0]
    worker = Path(str(run["worker"]))
    assert worker.is_absolute(), 'the worker path must be absolute'
    assert worker.name == "pg_worker", 'the staged worker must retain its executable name'


def test_sudo_clears_the_wrapper(root_result: HarnessResult) -> None:
    """The privilege transition clears the runner-owned cache wrapper."""
    assert [record["wrapper"] for record in _commands(root_result, "sudo")] == ["", ""], 'both sudo invocations must clear the runner cache wrapper'


def test_doctests_follow_root_runs_as_runner(root_result: HarnessResult) -> None:
    """Doctests retain live checks and cache access after root suites complete."""
    make = _commands(root_result, "make")
    assert len(make) == 1, 'doctests must run exactly once'
    assert make[0]["args"] == ["test-doc"], 'the runner make command must select doctests'
    assert (make[0]["sudo"], make[0]["wrapper"], make[0]["live"]) == (False, "sccache", "1"), 'doctests must retain runner cache access and live checks'
    runs = _cargo_commands(root_result, ["nextest", "run"])
    assert root_result.commands.index(make[0]) > root_result.commands.index(runs[-1]), 'doctests must run after both root suites'


def test_successful_root_step_cleans_temporary_paths(root_result: HarnessResult) -> None:
    """Successful execution removes both staging directories."""
    assert len(root_result.created_dirs) == 2, 'the script must create both temporary directories'
    assert all(not directory.exists() for directory in root_result.created_dirs), 'successful execution must remove both temporary directories'


@pytest.mark.parametrize("fail_command", ["archive-dir", "root-run", "make"])
def test_root_step_cleans_up_when_a_command_fails(
    tmp_path: Path, fail_command: str, live_script: str
) -> None:
    """A failed allocation, root run or doctest still runs the EXIT cleanup trap."""
    result = run_root_script(live_script, tmp_path, fail_command=fail_command)
    assert result.completed.returncode != 0, 'the injected command failure must fail the script'
    assert result.created_dirs, "the script must have created staging directories"
    assert all(not directory.exists() for directory in result.created_dirs), 'failed execution must remove every allocated directory'


def test_a_cleanup_failure_after_a_command_error_is_visible(tmp_path: Path) -> None:
    """When the trap misses a directory, a failed command leaves it behind."""
    script = _changed(
        "trap 'rm -rf \"$exe_dir\" \"$archive_dir\"' EXIT",
        "trap 'rm -rf \"$archive_dir\"' EXIT",
    )
    result = run_root_script(script, tmp_path, fail_command="root-run")
    try:
        assert result.completed.returncode != 0, 'the injected root command failure must fail the script'
        assert any(directory.exists() for directory in result.created_dirs), 'a deliberately incomplete trap must leave its directory visible'
    finally:
        remove_created(result)


@pytest.mark.parametrize(
    ("old", "new", "fragment"),
    [
        ("--bin pg_worker", "pg_worker --bin", "unsupported build"),
        ('chmod 755 "$exe_dir"\n', "", "worker directory is not traversable"),
        (
            'install -m 755 "$PWD/target/debug/pg_worker"',
            'install -m 644 "$PWD/target/debug/pg_worker"',
            "worker is not executable",
        ),
        (
            'chmod 755 "$exe_dir"\n',
            'chmod 755 "$exe_dir"\nchmod 755 "$archive_dir"\n',
            "archive directory is not private",
        ),
        (
            "cargo build --bin pg_worker --all-features",
            "RUSTC_WRAPPER= cargo build --bin pg_worker --all-features",
            "runner command lost the sccache wrapper",
        ),
    ],
    ids=["invalid-worker-option", "directory-mode", "install-mode", "archive-private", "runner-wrapper"],
)
def test_stubbed_root_step_rejects_unsafe_shapes(
    tmp_path: Path, old: str, new: str, fragment: str
) -> None:
    """The recorder harness observes inaccessible paths, public archives and lost wrappers."""
    result = run_root_script(_changed(old, new), tmp_path)
    remove_created(result)
    assert result.completed.returncode != 0, 'the unsafe script mutation must fail execution'
    problems = [
        problem
        for record in result.records
        for problem in (record.get("problems") or [])
    ]
    assert any(fragment in problem for problem in problems), problems
