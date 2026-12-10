"""Tests for the Cargo-message and libtest-listing discovery boundary.

The runner must find exactly one executable lib test artefact, built with the
`loom-tests` feature, and must refuse anything else rather than run a binary
that cannot contain the inventory. These cases name each refusal.
"""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

from loom_discovery import (  # noqa: E402
    LOOM_FEATURE,
    TEST_TARGET,
    parse_cargo_messages,
    parse_listing,
    select_test_executable,
)
from loom_manifest import DiscoveryError  # noqa: E402

EXECUTABLE = "/opt/loom-tests/bin"


def artefact(
    *,
    name: str = TEST_TARGET,
    kind: object = ("lib",),
    is_test: bool = True,
    features: object = (LOOM_FEATURE,),
    executable: object = EXECUTABLE,
) -> dict[str, object]:
    """Return one Cargo `compiler-artifact` message for a lib test target."""
    return {
        "reason": "compiler-artifact",
        "target": {"name": name, "kind": list(kind), "test": is_test},
        "features": list(features) if isinstance(features, tuple) else features,
        "executable": executable,
    }


def test_selects_the_one_executable_lib_test_artefact() -> None:
    """A complete artefact yields its executable path."""
    assert select_test_executable([artefact()]) == Path(EXECUTABLE)


def test_ignores_messages_that_are_not_compiler_artefacts() -> None:
    """Build progress and unrelated artefacts are not candidates."""
    messages = [
        {"reason": "build-finished", "success": True},
        {"reason": "compiler-artifact", "target": {"name": "other"}},
    ]

    with pytest.raises(DiscoveryError, match="no executable lib test artefact"):
        select_test_executable(messages)


def test_rejects_zero_candidates() -> None:
    """No artefact is refused rather than guessed."""
    with pytest.raises(DiscoveryError, match="was the loom-tests feature enabled"):
        select_test_executable([])


def test_rejects_more_than_one_candidate() -> None:
    """Two artefacts would make the chosen binary ambiguous."""
    second = artefact(executable="/opt/loom-tests/other")

    with pytest.raises(DiscoveryError, match="found 2"):
        select_test_executable([artefact(), second])


@pytest.mark.parametrize(
    "message",
    [
        pytest.param(artefact(name="another-target"), id="other-target"),
        pytest.param(artefact(kind=("bin",)), id="not-a-lib"),
        pytest.param(artefact(is_test=False), id="not-a-test"),
        pytest.param(artefact(executable=None), id="no-executable"),
    ],
)
def test_rejects_artefacts_that_cannot_be_the_inventory(
    message: dict[str, object],
) -> None:
    """A target that is not the executable lib test is not a candidate."""
    with pytest.raises(DiscoveryError, match="no executable lib test artefact"):
        select_test_executable([message])


def test_rejects_an_artefact_without_the_loom_feature() -> None:
    """A binary built without the feature cannot list the models."""
    with pytest.raises(DiscoveryError, match="built without the loom-tests feature"):
        select_test_executable([artefact(features=())])


def test_tolerates_a_missing_features_list() -> None:
    """Cargo omits `features` on some messages; that is not a feature match."""
    message = artefact()
    del message["features"]

    with pytest.raises(DiscoveryError, match="built without the loom-tests feature"):
        select_test_executable([message])


def test_parses_test_lines_and_ignores_benchmarks_and_summaries() -> None:
    """Only `name: test` lines are models."""
    listing = "a::loom_tests::one: test\na::bench: bench\n1 test, 1 benchmark\n"

    assert parse_listing(listing) == ["a::loom_tests::one"]


def test_parses_cargo_messages_and_skips_other_lines() -> None:
    """Cargo's progress and malformed JSON are skipped, not fatal."""
    text = '{"reason": "build-finished"}\nprogress\n[1, 2]\n'

    assert parse_cargo_messages(text) == [{"reason": "build-finished"}]