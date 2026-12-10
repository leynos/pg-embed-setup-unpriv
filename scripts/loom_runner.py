#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.13"
# dependencies = [
#   "cyclopts==4.19.0",
# ]
# ///
"""Run the Loom model inventory under an explicit exploration profile.

The runner builds the library test binary once with the `loom-tests` feature,
reads the ignored test names it reports, checks them against
`.config/loom-models.toml`, and then runs each model on its own with an exact
name filter and a wall-clock deadline. Every model is classified exactly once
as `passed`, `failed`, `branch_limit`, `timeout` or `incomplete`, and the run
fails unless every expected model passed. A per-profile aggregate budget caps
the whole run below the workflow step ceiling, so even a pathological profile
still writes its summary.

A pass means the model explored completely within the stated bounds. It is not
a proof for schedules outside those bounds.

Example
-------
Run the pull-request profile and write the report under `target/loom-report`:

```
uv run --script scripts/loom_runner.py --profile pr
```

See Also
--------
`loom_manifest` parses the inventory, `loom_discovery` finds the compiled test
binary, `loom_execution` runs and classifies each model, `loom_process` starts
the children, and `loom_report` renders the summary.
"""

from __future__ import annotations

import os
import shutil
import sys
import time
import typing as typ
from collections.abc import Callable, Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Annotated

from cyclopts import App, Parameter

from loom_discovery import (
    parse_cargo_messages,
    parse_listing,
    select_test_executable,
)
from loom_execution import run_model
from loom_manifest import (
    DiscoveryError,
    Manifest,
    load_manifest,
    validate_inventory,
)
from loom_process import (
    Completed,
    Runner,
    build_command,
    build_environment,
    commit_under_test,
    loom_version,
    model_environment,
    rejected_variables,
    run_process,
    tool_version,
)
from loom_report import (
    EffectiveSettings,
    ModelResult,
    Report,
    render_json,
    render_markdown,
    write_summary,
)
from loom_run import (
    RunFacts,
    initial_facts,
    reproduction,
    write_failure_summary,
)

#: The default report directory, uploaded by the workflow.
DEFAULT_OUTPUT_DIR: typ.Final = Path("target/loom-report")

#: The files one run writes at the top level of the report directory.
REPORT_ARTEFACTS: typ.Final = ("summary.json", "summary.md", "build.log")


def _reset_report(output_dir: Path) -> Path:
    """Clear a previous run's report and return the log directory.

    Discovery can refuse a run before `write_summary` is reached. The
    workflow uploads the report directory even then, so a stale summary would
    be published beside a failing job and could still say the last run
    passed.
    """
    output_dir.mkdir(parents=True, exist_ok=True)
    for name in REPORT_ARTEFACTS:
        (output_dir / name).unlink(missing_ok=True)
    logs = output_dir / "logs"
    shutil.rmtree(logs, ignore_errors=True)
    logs.mkdir()
    return logs


def run_loom(
    repo: Path,
    profile: str,
    manifest_path: Path,
    output_dir: Path,
    cargo: str,
    runner: Runner = run_process,
    environment: Mapping[str, str] | None = None,
    clock: Callable[[], float] = time.monotonic,
) -> Report:
    """Build, discover, validate and run every model, returning the report.

    Parameters
    ----------
    repo : Path
        The repository root, used as the working directory of every child.
    profile : str
        The exploration profile, `pr` or `scheduled`.
    manifest_path : Path
        The model inventory to load.
    output_dir : Path
        The directory that receives `build.log`, the per-model logs and the
        summaries. Its previous contents are cleared before anything else, so
        a refused run cannot leave an earlier summary to be uploaded.
    cargo : str
        The Cargo executable.
    runner : Runner
        The process seam; the tests replace it with a fake.
    environment : Mapping[str, str] | None
        The inherited environment, or `None` to use `os.environ`.
    clock : Callable[[], float]
        The monotonic reading every deadline and duration uses.

    Returns
    -------
    Report
        One result per expected model, in execution order, with the settings,
        tool versions and commit the run observed.

    Raises
    ------
    DiscoveryError
        If the environment, manifest, build or inventory cannot be trusted, or
        a required child process cannot start. A failed summary naming the
        facts established so far and the refusal is written before the error
        propagates, so the uploaded report never omits the run that failed.
    """
    inherited = dict(os.environ if environment is None else environment)
    _reset_report(output_dir)
    return _execute_loom(
        repo,
        profile,
        manifest_path,
        output_dir,
        cargo,
        runner,
        inherited,
        clock,
    )


@dataclass(frozen=True)
class _Stage:
    """The inputs every stage of a run shares."""

    facts: RunFacts
    runner: Runner
    repo: Path
    environment: Mapping[str, str]
    deadline: float
    clock: Callable[[], float]


def _remaining(stage: _Stage, name: str) -> float:
    """Return the remaining whole-run budget, refusing a stage when spent."""
    remaining = stage.deadline - stage.clock()
    if remaining <= 0:
        raise DiscoveryError(f"the whole-run budget was exhausted before {name}")
    return remaining


def _build(stage: _Stage, cargo: str) -> Completed:
    """Build the test binary, recording how long the build took."""
    budget = _remaining(stage, "the build")
    started = stage.clock()
    build = stage.runner(
        build_command(cargo),
        stage.repo,
        build_environment(stage.environment),
        budget,
    )
    stage.facts.build_seconds = stage.clock() - started
    (stage.facts.output_dir / "build.log").write_text(
        build.stdout + build.stderr, encoding="utf-8"
    )
    return build


def _record_tool_versions(stage: _Stage, cargo: str) -> None:
    """Record each tool version as soon as the run observes it."""
    lockfile = (stage.repo / "Cargo.lock").read_text(encoding="utf-8")
    stage.facts.tool_versions["loom"] = loom_version(lockfile)
    for key, program in (("cargo", cargo), ("rustc", "rustc")):
        budget = _remaining(stage, f"the {key} version was read")
        stage.facts.tool_versions[key] = tool_version(
            stage.runner,
            program,
            stage.repo,
            stage.environment,
            min(budget, 60.0),
        )


def _discover(
    stage: _Stage, build: Completed, manifest: Manifest, profile: str
) -> Path:
    """Return the test executable after validating its ignored-test inventory."""
    if build.returncode != 0:
        raise DiscoveryError(
            "the Loom test binary failed to build; see "
            f"{stage.facts.output_dir / 'build.log'}"
        )
    executable = select_test_executable(parse_cargo_messages(build.stdout))
    budget = _remaining(stage, "discovery")
    listing = stage.runner(
        [str(executable), "--list", "--ignored"],
        stage.repo,
        stage.environment,
        min(budget, 120.0),
    )
    if listing.returncode != 0:
        raise DiscoveryError("the test binary could not list its ignored tests")
    validate_inventory(manifest, parse_listing(listing.stdout), profile)
    return executable


def _run_models(
    stage: _Stage, manifest: Manifest, executable: Path, profile: str
) -> tuple[ModelResult, ...]:
    """Run each model, recording its result and bounds as it finishes."""
    logs = stage.facts.output_dir / "logs"
    model_environment_ = model_environment(stage.environment, profile)
    ceiling = float(manifest.timeouts[profile])
    results: list[ModelResult] = []
    for index, model in enumerate(manifest.models):
        result, settings = run_model(
            model,
            executable,
            profile,
            ceiling,
            stage.deadline,
            stage.repo,
            model_environment_,
            stage.runner,
            logs,
            stage.clock,
        )
        results.append(result)
        # A later model that cannot start must not erase what the earlier ones
        # established, so both the results and the bounds they reported are
        # recorded as each model finishes.
        stage.facts.models = tuple(results) + stage.facts.models[index + 1 :]
        if settings is not None and stage.facts.settings is None:
            stage.facts.settings = settings
    return tuple(results)


def _execute_loom(
    repo: Path,
    profile: str,
    manifest_path: Path,
    output_dir: Path,
    cargo: str,
    runner: Runner,
    environment: Mapping[str, str],
    clock: Callable[[], float],
) -> Report:
    """Build, discover and run the inventory, summarising any refusal."""
    facts = initial_facts(
        repo, profile, manifest_path, output_dir, cargo, environment
    )
    try:
        if rejected := rejected_variables(environment):
            raise DiscoveryError(
                "refusing to run with Loom limit variables set: "
                + ", ".join(rejected)
            )
        manifest: Manifest = load_manifest(manifest_path)
        if profile not in manifest.timeouts:
            raise DiscoveryError(f"unknown Loom profile {profile!r}")
        stage = _Stage(
            facts=facts,
            runner=runner,
            repo=repo,
            environment=environment,
            deadline=clock() + float(manifest.budgets[profile]),
            clock=clock,
        )
        build = _build(stage, cargo)
        _record_tool_versions(stage, cargo)
        executable = _discover(stage, build, manifest, profile)
        results = _run_models(stage, manifest, executable, profile)
        return Report(
            commit=facts.commit,
            profile=profile,
            settings=facts.settings
            or EffectiveSettings(
                0, 0, None, "unknown", "unknown", "unknown", known=False
            ),
            tool_versions=facts.tool_versions,
            build_seconds=facts.build_seconds,
            models=results,
            reproduction=reproduction(profile, manifest_path, output_dir, cargo),
        )
    except DiscoveryError as err:
        write_failure_summary(output_dir, facts, str(err), environment)
        raise
    except OSError as err:
        reason = f"a required Loom step failed: {err}"
        write_failure_summary(output_dir, facts, reason, environment)
        raise DiscoveryError(reason) from err


app = App(help=__doc__)

_ProfileArg = Annotated[
    typ.Literal["pr", "scheduled"],
    Parameter(name="--profile", help="Exploration profile to run."),
]
_ManifestArg = Annotated[
    Path, Parameter(name="--manifest", help="Path to the model inventory.")
]
_OutputArg = Annotated[
    Path, Parameter(name="--output-dir", help="Directory for logs and summaries.")
]
_CargoArg = Annotated[str, Parameter(name="--cargo", help="Cargo executable.")]


@app.default
def main(
    *,
    profile: _ProfileArg = "pr",
    manifest: _ManifestArg = Path(".config/loom-models.toml"),
    output_dir: _OutputArg = DEFAULT_OUTPUT_DIR,
    cargo: _CargoArg = "cargo",
) -> int:
    """Run the Loom inventory and return the process exit code.

    Parameters
    ----------
    profile : str
        The exploration profile to run.
    manifest : Path
        The model inventory to load.
    output_dir : Path
        The directory that receives logs and summaries.
    cargo : str
        The Cargo executable.

    Returns
    -------
    int
        `0` when every expected model passed, `1` when none ran or one did
        not pass, and `2` when discovery refused the run.

    Examples
    --------
    >>> main(profile="pr")  # doctest: +SKIP
    """
    try:
        report = run_loom(Path.cwd(), profile, manifest, output_dir, cargo)
    except DiscoveryError as err:
        sys.stderr.write(f"loom_runner: {err}\n")
        return 2
    write_summary(report, output_dir, os.environ)
    if not report.models:
        sys.stderr.write("loom_runner: no models were executed\n")
        return 1
    if not report.is_success():
        sys.stderr.write("loom_runner: one or more models did not pass\n")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(app())
