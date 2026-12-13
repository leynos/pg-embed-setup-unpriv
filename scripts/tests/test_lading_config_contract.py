"""Hold the release configuration to the crate this repository publishes.

A crate missing from `lading.toml` would not be published, and the release
scripts name the archive they record from that list, so a list that drifted
from the manifest would record nothing. The Makefile and the tool pin are
checked here too, because drift in either keeps working until release day.

Adapted from `tests/workflow_contracts/lading_config_test.py` in
`leynos/wireframe`, for one root package rather than a workspace.
"""

from __future__ import annotations

import re
import tomllib
import typing as typ

import pytest
from release_workflows import REPOSITORY_ROOT, make_dry_run

if typ.TYPE_CHECKING:
    from pathlib import Path

LADING_CONFIG = REPOSITORY_ROOT / "lading.toml"
MANIFEST = REPOSITORY_ROOT / "Cargo.toml"
TOOL_PROJECT = REPOSITORY_ROOT / "tools" / "lading"
LADING_GIT_URL = "https://github.com/leynos/lading"
LADING_COMMIT_PIN = re.compile(rf"lading @ git\+{re.escape(LADING_GIT_URL)}@([0-9a-f]{{40}})")
#: The targets that run Cargo for a release, directly or through lading.
RELEASE_TARGETS = ("package-crates", "publish-check", "publish-crates")


def _load(path: Path) -> dict[str, typ.Any]:
    """Parse one TOML file."""
    return tomllib.loads(path.read_text(encoding="utf-8"))


def _dry_run(target: str) -> str:
    """Return the commands `target` would run, given the digests it may need."""
    result = make_dry_run(target, "EXPECTED_DIGESTS=/candidate/digests")
    assert result.returncode == 0, result.stderr
    return result.stdout


def test_the_repository_is_one_publishable_package() -> None:
    """The release tooling assumes a root package and no workspace members.

    A workspace would need a release order and a version shared between its
    crates, which the contracts this one was adapted from hold. Fail here
    first, so that is noticed when a second crate appears.
    """
    manifest = _load(MANIFEST)
    assert "workspace" not in manifest, "a workspace needs an ordered release"
    assert manifest["package"].get("publish", True) is not False, (
        "the package must be publishable"
    )


def test_the_release_order_names_the_manifest_s_package() -> None:
    """The order names exactly the crate the manifest declares."""
    order = _load(LADING_CONFIG)["publish"]["order"]
    assert order == [_load(MANIFEST)["package"]["name"]], (
        "lading.toml must list the package Cargo.toml declares, and nothing else"
    )


def test_the_package_target_packages_the_root_package_from_the_lock() -> None:
    """`make package-crates` packages what the release publishes."""
    command = _dry_run("package-crates")
    assert "package --locked" in command
    assert not re.search(r"\s(-p|--package|--workspace)\b", command), (
        "the root package is the one crate, so no selection is needed"
    )


def test_the_rehearsal_uses_the_locked_tool_and_uploads_nothing() -> None:
    """`make publish-check` runs the locked lading, without `--live`."""
    command = _dry_run("publish-check")
    assert "--project tools/lading --locked lading publish" in command
    assert "--live" not in command


def test_the_tool_pin_is_exact_and_hash_locked() -> None:
    """Lock lading to one Git commit and hash its registry dependencies."""
    (requirement,) = _load(TOOL_PROJECT / "pyproject.toml")["project"]["dependencies"]
    # The next published lading beta can restore an exact registry pin.
    match = LADING_COMMIT_PIN.fullmatch(requirement)
    assert match, f"{requirement} must name a full lading commit"
    commit = match[1]
    locked = _load(TOOL_PROJECT / "uv.lock")["package"]
    (lading,) = (package for package in locked if package["name"] == "lading")
    assert lading["source"] == {"git": f"{LADING_GIT_URL}?rev={commit}#{commit}"}
    for package in locked:
        if package["name"] == "lading" or package["source"] == {"virtual": "."}:
            continue
        assert "registry" in package["source"], f"{package['name']} must come from a registry"
        files = [*package.get("wheels", []), *([package["sdist"]] if "sdist" in package else [])]
        assert files and all(entry["hash"].startswith("sha256:") for entry in files), (
            f"{package['name']} is not hash-locked"
        )


def test_the_bump_excludes_nothing() -> None:
    """A version bump rewrites the one package, so no crate is left out."""
    assert not _load(LADING_CONFIG).get("bump", {}).get("exclude")


def test_patches_are_stripped_per_crate() -> None:
    """The crate is published without any local patch of itself."""
    assert _load(LADING_CONFIG)["publish"]["strip_patches"] == "per-crate"


def test_release_staging_keeps_git_provenance() -> None:
    """Preserve the Git-based file selection and commit in Cargo archives."""
    assert _load(LADING_CONFIG)["publish"]["stage_exclude"] == []


def test_the_preflight_runs_the_unit_tests_only() -> None:
    """A workstation rehearsal runs the unit tests, not the whole suite."""
    assert _load(LADING_CONFIG)["preflight"]["unit_tests_only"] is True


def test_no_preflight_skip_is_configured_for_everyone() -> None:
    """Skipping the pre-flight belongs to the release step, never to the file.

    Any key naming a skip is refused, whatever its value, so a renamed or
    narrower skip cannot slip past a check for one spelling.
    """
    preflight = _load(LADING_CONFIG).get("preflight", {})
    skips = [key for key in preflight if "skip" in key.lower()]
    assert not skips, f"lading.toml configures {skips} for every run"


@pytest.mark.parametrize("target", RELEASE_TARGETS)
def test_release_builds_displace_the_development_rustflags(target: str) -> None:
    """Each release recipe assigns `RUSTFLAGS`, keeping only the caller's own.

    Any assignment displaces the `rustflags` in `.cargo/config.toml`, which
    name a linker that a release runner does not install, from the build that
    verifies the archive. The Rust build-standard contract reads the same
    assignment for `package-crates`; the lading targets print no Cargo command
    for it to read, so they are held here.
    """
    flags = re.search(r'RUSTFLAGS="([^"]*)"', _dry_run(target))
    assert flags, f"{target} does not set RUSTFLAGS"
    assert flags.group(1) == "${RUSTFLAGS-}", (
        f"{target} must pass the caller's RUSTFLAGS and add no development flag"
    )
