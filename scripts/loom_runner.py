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
from collections.abc import Mapping
from pathlib import Path
from typing import Annotated

from cyclopts import App, Parameter

from loom_discovery import (
    parse_cargo_messages,
    parse_listing,
    select_test_executable,
)
from loom_execution import run_model, settings_from_logs
from loom_manifest import (
    DiscoveryError,
    Manifest,
    load_manifest,
    validate_inventory,
)
from loom_process import (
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

    Returns
    -------
    Report
        One result per expected model, in execution order, with the settings,
        tool versions and commit the run observed.

    Raises
    ------
    DiscoveryError
        If the environment, manifest, build or inventory cannot be trusted. A
        failed summary naming the expected models and the refusal is written
        before the error propagates, so the uploaded report never omits the
        run that failed.
    """
    inherited = dict(os.environ if environment is None else environment)
    _reset_report(output_dir)
    try:
        return _execute_loom(
            repo, profile, manifest_path, output_dir, cargo, runner, inherited
        )
    except DiscoveryError as err:
        _write_failure_summary(
            repo, profile, manifest_path, output_dir, str(err), inherited
        )
        raise


def _execute_loom(
    repo: Path,
    profile: str,
    manifest_path: Path,
    output_dir: Path,
    cargo: str,
    runner: Runner,
    environment: Mapping[str, str],
) -> Report:
    """Build, discover and run the inventory after the report was cleared."""
    logs = output_dir / "logs"
    if rejected := rejected_variables(environment):
        raise DiscoveryError(
            "refusing to run with Loom limit variables set: " + ", ".join(rejected)
        )
    manifest: Manifest = load_manifest(manifest_path)
    if profile not in manifest.timeouts:
        raise DiscoveryError(f"unknown Loom profile {profile!r}")
    deadline = time.monotonic() + float(manifest.budgets[profile])

    build_started = time.monotonic()
    # A hung build would otherwise run past the whole-run budget and be killed
    # by the workflow step before `build.log` was written.
    build = runner(
        build_command(cargo),
        repo,
        build_environment(environment),
        max(deadline - build_started, 1.0),
    )
    build_seconds = time.monotonic() - build_started
    (output_dir / "build.log").write_text(
        build.stdout + build.stderr, encoding="utf-8"
    )
    if build.returncode != 0:
        raise DiscoveryError(
            f"the Loom test binary failed to build; see {output_dir / 'build.log'}"
        )
    executable = select_test_executable(parse_cargo_messages(build.stdout))

    listing = runner(
        [str(executable), "--list", "--ignored"], repo, environment, 120
    )
    if listing.returncode != 0:
        raise DiscoveryError("the test binary could not list its ignored tests")
    validate_inventory(manifest, parse_listing(listing.stdout), profile)

    model_environment_ = model_environment(environment, profile)
    ceiling = float(manifest.timeouts[profile])
    results = tuple(
        run_model(
            model,
            executable,
            profile,
            ceiling,
            deadline,
            repo,
            model_environment_,
            runner,
            logs,
        )
        for model in manifest.models
    )
    settings = settings_from_logs(logs, manifest.models)
    lockfile = (repo / "Cargo.lock").read_text(encoding="utf-8")
    return Report(
        commit=commit_under_test(repo, environment),
        profile=profile,
        settings=settings,
        tool_versions={
            "cargo": tool_version(runner, cargo, repo, environment),
            "rustc": tool_version(runner, "rustc", repo, environment),
            "loom": loom_version(lockfile),
        },
        build_seconds=build_seconds,
        models=results,
        reproduction=(
            f"make test-loom LOOM_PROFILE={profile} "
            f"LOOM_OUTPUT_DIR={output_dir}"
        ),
    )


def _expected_results(manifest_path: Path, reason: str) -> tuple[ModelResult, ...]:
    """Return every model the manifest expected, each marked as never run."""
    try:
        manifest = load_manifest(manifest_path)
    except DiscoveryError:
        return ()
    return tuple(
        ModelResult(
            name=model.name,
            suite=model.suite,
            spawned_threads=model.spawned_threads,
            context_threads=model.context_threads,
            outcome="incomplete",
            duration_seconds=0.0,
            exit_code=None,
            log="",
            failure_tail=reason,
        )
        for model in manifest.models
    )


def _write_failure_summary(
    repo: Path,
    profile: str,
    manifest_path: Path,
    output_dir: Path,
    reason: str,
    environment: Mapping[str, str],
) -> None:
    """Write the summary a refused run publishes.

    The issue contract covers refused runs too: the summary names the commit,
    the profile, the expected models and why none of them ran. The report
    directory was cleared before discovery, so this summary replaces any
    earlier success rather than sitting beside it.
    """
    report = Report(
        commit=commit_under_test(repo, environment),
        profile=profile,
        settings=EffectiveSettings(0, 0, None, "unknown", "unknown", "unknown"),
        tool_versions={},
        build_seconds=0.0,
        models=_expected_results(manifest_path, reason),
        reproduction=(
            f"make test-loom LOOM_PROFILE={profile} "
            f"LOOM_OUTPUT_DIR={output_dir}"
        ),
        notes=(f"the run was refused before every model could run: {reason}",),
    )
    write_summary(report, output_dir, environment)


def write_summary(report: Report, output_dir: Path, environment: Mapping[str, str]) -> None:
    """Write `summary.json` and `summary.md`, and append to the job summary.

    Parameters
    ----------
    report : Report
        The finished run to render.
    output_dir : Path
        The directory that receives both summaries.
    environment : Mapping[str, str]
        The environment whose `GITHUB_STEP_SUMMARY`, when set, receives the
        Markdown summary as well.

    Returns
    -------
    None
        The summaries are written as a side effect.
    """
    (output_dir / "summary.json").write_text(render_json(report), encoding="utf-8")
    markdown = render_markdown(report)
    (output_dir / "summary.md").write_text(markdown, encoding="utf-8")
    if step_summary := environment.get("GITHUB_STEP_SUMMARY"):
        with Path(step_summary).open("a", encoding="utf-8") as handle:
            handle.write(markdown + "\n")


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
