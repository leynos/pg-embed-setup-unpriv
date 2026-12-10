"""Track the facts a Loom run establishes and summarise a refusal.

The runner enrols one model at a time, and the issue's report contract covers
runs that never reach a model too. This module owns the facts a run can state
before and during execution, the reproduction command that names the inputs it
actually used, and the summary a refused run publishes. Keeping them here lets
`loom_runner` read as the sequence of stages, and keeps every module below the
repository's file-size limit.

Examples
--------
>>> reproduction("pr", Path("m.toml"), Path("out"), "cargo")
'make test-loom LOOM_PROFILE=pr LOOM_MANIFEST=m.toml LOOM_OUTPUT_DIR=out CARGO=cargo'
"""

from __future__ import annotations

import shlex
from collections.abc import Mapping
from dataclasses import dataclass, field, replace
from pathlib import Path

from loom_manifest import DiscoveryError, load_manifest
from loom_process import Runner, commit_under_test
from loom_report import EffectiveSettings, ModelResult, Report, write_summary


@dataclass
class RunFacts:
    """The facts a run has established, filled in as each stage completes."""

    commit: str
    profile: str
    manifest_path: Path
    output_dir: Path
    cargo: str
    models: tuple[ModelResult, ...]
    tool_versions: dict[str, str] = field(default_factory=dict)
    build_seconds: float = 0.0
    settings: EffectiveSettings | None = None


def initial_facts(
    repo: Path,
    profile: str,
    manifest_path: Path,
    output_dir: Path,
    cargo: str,
    environment: Mapping[str, str],
    runner: Runner,
) -> RunFacts:
    """Return the facts known before any stage runs."""
    return RunFacts(
        commit=commit_under_test(repo, environment, runner),
        profile=profile,
        manifest_path=manifest_path,
        output_dir=output_dir,
        cargo=cargo,
        models=expected_results(manifest_path),
    )


def expected_results(manifest_path: Path) -> tuple[ModelResult, ...]:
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
            started=False,
        )
        for model in manifest.models
    )


def reproduction(
    profile: str, manifest_path: Path, output_dir: Path, cargo: str
) -> str:
    """Return the command that repeats the run with the same inputs.

    The manifest and Cargo executable are part of the command because a run
    can be refused for either of them; omitting them would make such a
    refusal reproduce as a different, possibly successful, run.
    """
    assignments = [
        f"LOOM_PROFILE={profile}",
        f"LOOM_MANIFEST={manifest_path}",
        f"LOOM_OUTPUT_DIR={output_dir}",
        f"CARGO={cargo}",
    ]
    return " ".join(shlex.quote(part) for part in ["make", "test-loom", *assignments])


def write_failure_summary(
    output_dir: Path,
    facts: RunFacts,
    reason: str,
    environment: Mapping[str, str],
) -> None:
    """Write the summary a refused run publishes.

    The issue contract covers refused runs too: the summary names the facts
    the run had established, every expected model, and why none of them were
    executed. The report directory was cleared before discovery, so this
    summary replaces any earlier success rather than sitting beside it.
    """
    settings = facts.settings or EffectiveSettings(
        0, 0, None, "unknown", "unknown", "unknown", known=False
    )
    report = Report(
        commit=facts.commit,
        profile=facts.profile,
        settings=settings,
        tool_versions=facts.tool_versions,
        build_seconds=facts.build_seconds,
        models=tuple(
            model if model.log else replace(model, failure_tail=reason)
            for model in facts.models
        ),
        reproduction=reproduction(
            facts.profile, facts.manifest_path, facts.output_dir, facts.cargo
        ),
        notes=(f"the run was refused before every model could run: {reason}",),
    )
    write_summary(report, output_dir, environment)
