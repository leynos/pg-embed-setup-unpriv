"""Error-branch tests for the Loom model manifest parser.

`parse_manifest` is the boundary that decides whether a Loom run may trust
its inventory. The runner tests exercise it indirectly through the sample
manifests they write; these tests name every refusal it can produce, so an
error branch that stops being reachable fails here rather than during a run.
"""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

from loom_manifest import (  # noqa: E402
    DiscoveryError,
    Manifest,
    Model,
    load_manifest,
    parse_manifest,
    validate_inventory,
)

PROFILES = '''
[profiles.pr]
model_timeout_seconds = 10
run_budget_seconds = 100

[profiles.scheduled]
model_timeout_seconds = 20
run_budget_seconds = 200
'''

MODELS = '''
[[models]]
name = "env::loom_tests::one"
suite = "env"
spawned_threads = 2
context_threads = 3
'''

VALID = PROFILES + MODELS

#: The value each profile key first carries in `VALID`.
FIRST_VALUE = {"model_timeout_seconds": "10", "run_budget_seconds": "100"}

#: The thread count each model field carries in `VALID`.
THREAD_VALUE = {"spawned_threads": "2", "context_threads": "3"}


def test_parses_a_valid_document() -> None:
    """The valid document is the baseline the refusals are derived from."""
    manifest = parse_manifest(VALID, "sample.toml")

    assert manifest.timeouts == {"pr": 10, "scheduled": 20}
    assert manifest.budgets == {"pr": 100, "scheduled": 200}
    assert [model.name for model in manifest.models] == ["env::loom_tests::one"]


def test_rejects_invalid_toml() -> None:
    """A document that is not TOML is refused with the parse error."""
    with pytest.raises(DiscoveryError, match="is not valid TOML"):
        parse_manifest("not toml [", "sample.toml")


def test_rejects_a_missing_profiles_table() -> None:
    """Profiles are the source of the wall-clock limits."""
    with pytest.raises(DiscoveryError, match=r"declares no \[profiles\] table"):
        parse_manifest(MODELS, "sample.toml")


@pytest.mark.parametrize("missing", ["pr", "scheduled"])
def test_rejects_each_missing_profile(missing: str) -> None:
    """Both profiles are required, not only the one a run selects."""
    other = "scheduled" if missing == "pr" else "pr"
    document = f'''
[profiles.{other}]
model_timeout_seconds = 10
run_budget_seconds = 100
''' + MODELS

    with pytest.raises(DiscoveryError, match=rf"declares no \[profiles\.{missing}\]"):
        parse_manifest(document, "sample.toml")


@pytest.mark.parametrize("key", ["model_timeout_seconds", "run_budget_seconds"])
@pytest.mark.parametrize("value", ["0", "-1", '"10"', "true", "false"])
def test_rejects_a_non_positive_profile_value(key: str, value: str) -> None:
    """A limit must be a positive integer, never zero, negative or text."""
    document = VALID.replace(
        f"{key} = {FIRST_VALUE[key]}\n", f"{key} = {value}\n", 1
    )

    with pytest.raises(DiscoveryError, match=rf"{key} must be a positive integer"):
        parse_manifest(document, "sample.toml")


@pytest.mark.parametrize("key", ["model_timeout_seconds", "run_budget_seconds"])
def test_rejects_a_missing_profile_value(key: str) -> None:
    """A missing limit is as fatal as a malformed one."""
    document = VALID.replace(f"{key} = {FIRST_VALUE[key]}\n", "", 1)

    with pytest.raises(DiscoveryError, match=rf"{key} must be a positive integer"):
        parse_manifest(document, "sample.toml")


def test_rejects_a_manifest_without_models() -> None:
    """An empty inventory would run nothing and pass vacuously."""
    with pytest.raises(DiscoveryError, match=r"declares no \[\[models\]\] entries"):
        parse_manifest(PROFILES, "sample.toml")


def test_rejects_models_that_are_not_tables() -> None:
    """A list of bare names is not an inventory of model tables."""
    document = 'models = ["env::loom_tests::one"]\n' + PROFILES

    with pytest.raises(DiscoveryError, match=r"models\[0\] is not a table"):
        parse_manifest(document, "sample.toml")


@pytest.mark.parametrize("field", ["name", "suite"])
def test_rejects_a_model_without_a_name_or_suite(field: str) -> None:
    """Both identifying fields must be non-empty text."""
    document = "\n".join(
        line for line in VALID.splitlines() if not line.startswith(f"{field} = ")
    )

    with pytest.raises(DiscoveryError, match=rf"needs a non-empty {field}"):
        parse_manifest(document, "sample.toml")


@pytest.mark.parametrize("field", ["spawned_threads", "context_threads"])
def test_rejects_negative_thread_counts(field: str) -> None:
    """A thread count below zero cannot describe a model."""
    document = VALID.replace(
        f"{field} = {THREAD_VALUE[field]}\n", f"{field} = -1\n"
    )

    with pytest.raises(DiscoveryError, match=rf"{field} must be a non-negative"):
        parse_manifest(document, "sample.toml")


def test_rejects_a_context_that_excludes_the_execution_thread() -> None:
    """The context count must include the libtest execution thread."""
    document = VALID.replace("spawned_threads = 2", "spawned_threads = 3")

    with pytest.raises(DiscoveryError, match="must include the execution thread"):
        parse_manifest(document, "sample.toml")


def test_rejects_a_duplicate_model() -> None:
    """A repeated model would run twice and be counted twice."""
    with pytest.raises(DiscoveryError, match="declares a model more than once"):
        parse_manifest(VALID + MODELS, "sample.toml")


def test_load_manifest_reports_a_missing_file(tmp_path: Path) -> None:
    """An unreadable manifest is a discovery error, not a traceback."""
    with pytest.raises(DiscoveryError, match="cannot read"):
        load_manifest(tmp_path / "missing.toml")


def test_load_manifest_rejects_a_file_that_is_not_utf8(tmp_path: Path) -> None:
    """A decode failure must not escape before a failure summary is written."""
    path = tmp_path / "loom-models.toml"
    path.write_bytes(b"\xff\xfe\x00\x00")

    with pytest.raises(DiscoveryError, match="cannot read"):
        load_manifest(path)


def test_validate_inventory_rejects_an_empty_inventory() -> None:
    """An empty expected set must not pass as a vacuous success."""
    manifest = Manifest(models=(), timeouts={"pr": 1}, budgets={"pr": 1})

    with pytest.raises(DiscoveryError, match="inventory is empty"):
        validate_inventory(manifest, [], "pr")


def test_validate_inventory_rejects_an_unknown_profile() -> None:
    """An unregistered profile cannot select limits."""
    model = Model("a::loom_tests::one", "a", 0, 1)
    manifest = Manifest(
        models=(model,), timeouts={"pr": 1}, budgets={"pr": 1}
    )

    with pytest.raises(DiscoveryError, match="unknown Loom profile"):
        validate_inventory(manifest, ["a::loom_tests::one"], "nope")
