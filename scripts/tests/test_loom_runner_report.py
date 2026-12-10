"""Behavioural tests for the Loom runner's report writing.

The runner clears the report directory before it does anything else, then
writes `summary.json`, `summary.md` and the job summary once every model has
run. These tests hold two invariants: a refused or failed run publishes its
own failed summary instead of an earlier success, and a finished run always
publishes its own summary.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

# The scripts are not a package: they are importable only after the path
# insertion above, so these imports cannot precede it.
import loom_runner  # noqa: E402
from loom_report import EffectiveSettings, Report  # noqa: E402
from loom_discovery import DiscoveryError  # noqa: E402

from loom_runner_fakes import (  # noqa: E402
    FAKE_EXECUTABLE,
    MODELS,
    Completed,
    FakeAnswers,
    FakeRunner,
    run,
    seed_previous_report,
    write_manifest,
)


def test_writes_complete_summary_and_logs(tmp_path: Path) -> None:
    """The report names the commit, profile, bounds, tools and every model."""
    runner = FakeRunner()

    report = run(tmp_path, runner)
    loom_runner.write_summary(report, tmp_path / "report", {})

    document = json.loads((tmp_path / "report" / "summary.json").read_text())
    assert document["commit"] == "abc123", "the summary must name the commit"
    assert document["profile"] == "pr", "the summary must name the profile"
    assert document["settings"]["max_branches"] == 64, (
        "the summary must state the effective bounds"
    )
    assert document["tool_versions"]["loom"] == "0.7.2", "the summary must name Loom"
    assert document["counts"]["passed"] == 2, "both models must be counted as passed"
    assert document["success"] is True, "a passing inventory is a success"
    assert [model["name"] for model in document["models"]] == [
        name for name, *_ in MODELS
    ], "the summary must list every model in execution order"
    assert (tmp_path / "report" / "logs" / "env__loom_tests__first.log").exists(), (
        "each model must leave a log"
    )
    markdown = (tmp_path / "report" / "summary.md").read_text()
    assert "explored completely within the stated bounds" in markdown, (
        "the Markdown summary must state the bounds"
    )


def test_appends_to_the_job_summary_when_set(tmp_path: Path) -> None:
    """The Markdown summary reaches `GITHUB_STEP_SUMMARY` when it is set."""
    runner = FakeRunner()
    report = run(tmp_path, runner)
    step_summary = tmp_path / "step-summary.md"

    loom_runner.write_summary(
        report, tmp_path / "report", {"GITHUB_STEP_SUMMARY": str(step_summary)}
    )

    assert "## Loom model checking" in step_summary.read_text(), (
        "the job summary must receive the Markdown report"
    )


def test_clears_a_previous_report_before_running(tmp_path: Path) -> None:
    """An earlier run's artefacts never survive into the new report."""
    output = tmp_path / "report"
    seed_previous_report(output)
    runner = FakeRunner()

    report = run(tmp_path, runner)
    loom_runner.write_summary(report, output, {})

    document = json.loads((output / "summary.json").read_text())
    assert document["commit"] == "abc123", "the summary must describe this run"
    assert not (output / "logs" / "stale.log").exists(), (
        "a log from an earlier run must not be published with this one"
    )


def test_a_refused_run_publishes_a_failed_summary(tmp_path: Path) -> None:
    """A run refused before building replaces an earlier success with a failure."""
    output = tmp_path / "report"
    seed_previous_report(output)

    with pytest.raises(DiscoveryError, match="LOOM_MAX_BRANCHES"):
        run(tmp_path, FakeRunner(), environment={"LOOM_MAX_BRANCHES": "1"})

    document = json.loads((output / "summary.json").read_text())
    assert document["success"] is False, "a refused run must not publish a success"
    assert document["counts"]["incomplete"] == len(MODELS), (
        "every expected model must be recorded as not run"
    )
    assert any("LOOM_MAX_BRANCHES" in note for note in document["notes"]), (
        "the summary must state why the run was refused"
    )
    assert not (output / "logs" / "stale.log").exists(), (
        "the earlier run's logs must be cleared too"
    )


class _MissingCargo(FakeRunner):
    """A seam whose Cargo executable cannot be started."""

    def __call__(
        self,
        command: list[str],
        cwd: Path,
        environment: dict[str, str],
        timeout: float | None = None,
    ) -> Completed:
        """Fail the build the way a missing executable does."""
        if command[0] == "cargo" and "--version" not in command:
            raise FileNotFoundError(2, "No such file or directory", command[0])
        return super().__call__(command, cwd, environment, timeout)


def test_a_missing_cargo_still_publishes_a_failed_summary(tmp_path: Path) -> None:
    """A build that cannot start leaves a failed summary, not an empty report."""
    with pytest.raises(DiscoveryError, match="required Loom step failed"):
        run(tmp_path, _MissingCargo())

    document = json.loads((tmp_path / "report" / "summary.json").read_text())
    assert document["success"] is False, "a missing Cargo must not pass"
    assert document["counts"]["incomplete"] == len(MODELS), (
        "every expected model must be recorded as not run"
    )
    assert any("No such file" in note for note in document["notes"]), (
        "the summary must name the process that could not start"
    )


def _is_second_model(command: list[str]) -> bool:
    """Return whether `command` runs the second model, not the build or listing."""
    return (
        command[0] == FAKE_EXECUTABLE
        and "--list" not in command
        and command[1] == MODELS[1][0]
    )


class _FailingSecondModel(FakeRunner):
    """A seam whose second model cannot start."""

    def __call__(
        self,
        command: list[str],
        cwd: Path,
        environment: dict[str, str],
        timeout: float | None = None,
    ) -> Completed:
        """Fail the second model the way an unstartable process does."""
        if _is_second_model(command):
            raise OSError(5, "Input/output error")
        return super().__call__(command, cwd, environment, timeout)


def test_a_later_failure_keeps_the_earlier_results(tmp_path: Path) -> None:
    """A process that cannot start does not erase the models that already ran."""
    with pytest.raises(DiscoveryError, match="required Loom step failed"):
        run(tmp_path, _FailingSecondModel())

    document = json.loads((tmp_path / "report" / "summary.json").read_text())
    first, second = document["models"]
    assert first["outcome"] == "passed", "the completed model keeps its outcome"
    assert first["log"], "the completed model keeps its log"
    assert second["outcome"] == "incomplete", "the model that could not start is not run"
    assert document["counts"] == {
        "passed": 1,
        "failed": 0,
        "branch_limit": 0,
        "timeout": 0,
        "incomplete": 1,
    }, "the counts must reflect the model that actually ran"
    assert document["settings"]["max_threads"] == 3, (
        "the bounds the completed model reported must survive"
    )


class _TickingClock:
    """A clock that advances half a second on every reading."""

    def __init__(self) -> None:
        """Start at zero."""
        self.now = 0.0

    def monotonic(self) -> float:
        """Advance and return the time."""
        self.now += 0.5
        return self.now


def test_a_failed_build_publishes_a_failed_summary(tmp_path: Path) -> None:
    """A build failure names the expected models and the build log."""
    clock = _TickingClock()
    runner = FakeRunner(answers=FakeAnswers(build_returncode=1))

    with pytest.raises(DiscoveryError, match="failed to build"):
        run(tmp_path, runner, clock=clock.monotonic)

    document = json.loads((tmp_path / "report" / "summary.json").read_text())
    assert document["success"] is False, "a failed build must not publish a success"
    assert document["counts"]["passed"] == 0, "no model ran"
    assert document["counts"]["incomplete"] == len(MODELS), (
        "every expected model must be recorded as not run"
    )
    assert any("build.log" in note for note in document["notes"]), (
        "the summary must point at the captured build output"
    )
    assert document["build_seconds"] > 0, "the measured build time must survive"
    assert document["tool_versions"]["loom"] == "0.7.2", (
        "the observed tool versions must survive"
    )
    markdown = (tmp_path / "report" / "summary.md").read_text()
    assert "not run" in markdown, "a model that never ran is not a killed process"


def test_the_reproduction_names_the_inputs_it_used(tmp_path: Path) -> None:
    """The recorded command repeats the run with the same manifest and Cargo."""
    report = run(tmp_path, FakeRunner())

    manifest = tmp_path / "loom-models.toml"
    assert f"LOOM_MANIFEST={manifest}" in report.reproduction, (
        "the reproduction must name the manifest that was read"
    )
    assert "LOOM_PROFILE=pr" in report.reproduction, "the profile must be named"
    assert "CARGO=cargo" in report.reproduction, "the Cargo executable must be named"


def test_a_reproduction_quotes_a_path_with_spaces(tmp_path: Path) -> None:
    """A path with spaces round-trips as one shell word."""
    root = tmp_path / "a dir"
    root.mkdir()
    (root / "Cargo.lock").write_text('[[package]]\nname = "loom"\nversion = "0.7.2"\n')

    report = loom_runner.run_loom(
        root,
        "pr",
        write_manifest(root),
        root / "report",
        "cargo",
        FakeRunner(),
        {"GITHUB_SHA": "abc123"},
    )

    assert f"'LOOM_MANIFEST={root}/loom-models.toml'" in report.reproduction, (
        "a path with spaces must be quoted"
    )


def test_a_refused_run_marks_unknown_bounds_and_unstarted_models(
    tmp_path: Path,
) -> None:
    """Unknown bounds and never-started models are not rendered as real values."""
    with pytest.raises(DiscoveryError, match="LOOM_MAX_BRANCHES"):
        run(tmp_path, FakeRunner(), environment={"LOOM_MAX_BRANCHES": "1"})

    markdown = (tmp_path / "report" / "summary.md").read_text()
    assert "unknown (no model reported its bounds)" in markdown, (
        "unknown bounds must not read as an unbounded setting"
    )
    assert "not run" in markdown, "a model that never started must not read as killed"


def test_a_compile_only_inventory_cannot_pass(tmp_path: Path) -> None:
    """An artefact with no discoverable models fails before any model runs."""
    runner = FakeRunner(answers=FakeAnswers(listing=[]))

    with pytest.raises(DiscoveryError, match="not discoverable"):
        run(tmp_path, runner)

    assert runner.model_calls() == [], "a compile-only run executes no model"
    document = json.loads((tmp_path / "report" / "summary.json").read_text())
    assert document["success"] is False, "compilation alone is not execution"
    assert document["counts"]["passed"] == 0, "no model may be reported as passed"


def test_survives_a_malformed_start_marker(tmp_path: Path) -> None:
    """A truncated marker leaves the bounds unknown instead of aborting."""
    malformed = "loom-model-start profile=pr"
    runner = FakeRunner(
        answers=FakeAnswers(
            outputs={name: Completed(0, malformed, "") for name, *_ in MODELS}
        )
    )

    report = run(tmp_path, runner)
    loom_runner.write_summary(report, tmp_path / "report", {})

    assert report.settings.max_threads == 0, "an unreadable marker leaves no bounds"
    assert report.settings.known is False, "unreadable bounds must read as unknown"
    document = json.loads((tmp_path / "report" / "summary.json").read_text())
    assert document["settings"]["known"] is False, (
        "the JSON summary must mark the bounds unknown"
    )
    markdown = (tmp_path / "report" / "summary.md").read_text()
    assert "unknown (no model reported its bounds)" in markdown, (
        "the Markdown summary must not present the sentinel as real bounds"
    )
    assert (tmp_path / "report" / "summary.json").exists(), (
        "the summary must be written even when a marker cannot be read"
    )


def test_main_returns_two_when_discovery_refuses(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A refused run through the CLI reports the discovery exit code."""

    def refuse(*args: object, **kwargs: object) -> None:
        """Raise the refusal the CLI must report as exit code 2."""
        raise DiscoveryError("refused by the test")

    monkeypatch.setattr(loom_runner, "run_loom", refuse)

    assert loom_runner.main(profile="pr") == 2


def test_main_fails_when_no_model_was_executed(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """An empty report is a failure, never a vacuous pass."""
    empty = Report(
        commit="abc",
        profile="pr",
        settings=EffectiveSettings(3, 64, 3, "none", "none", "none"),
        tool_versions={},
        build_seconds=0.0,
        models=(),
        reproduction="make test-loom",
    )
    monkeypatch.setattr(loom_runner, "run_loom", lambda *args, **kwargs: empty)
    monkeypatch.setattr(loom_runner, "write_summary", lambda *args, **kwargs: None)

    assert loom_runner.main(profile="pr") == 1, "an empty report must fail the run"