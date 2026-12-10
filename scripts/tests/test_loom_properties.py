"""Properties of Loom marker parsing and marker agreement.

The examples in the behavioural tests pin the spellings the Rust runner
emits. These properties generate the surrounding text and field sets those
examples do not: libtest's `--nocapture` progress prefix, trailing junk, and
field dictionaries the runner never wrote. A parser that only handled the
exact sample line would pass those examples and fail here.
"""

from __future__ import annotations

import shlex
import sys
from pathlib import Path

from hypothesis import assume, given
import pytest
from hypothesis import strategies as st

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

from loom_discovery import parse_listing  # noqa: E402
from loom_execution import classify, markers_agree  # noqa: E402
from loom_manifest import DiscoveryError, parse_manifest  # noqa: E402
from loom_process import log_name  # noqa: E402
from loom_report import (  # noqa: E402
    BRANCH_LIMIT_TEXT,
    COMPLETE_MARKER,
    START_MARKER,
    parse_marker,
)
from loom_run import reproduction  # noqa: E402

#: Letters, digits and spaces, which cannot spell either marker word (they
#: contain a hyphen), so generated text never contains a marker and trailing
#: text can never form a `key=value` field of its own.
PLAIN_TEXT = st.text(alphabet="abcdefghijklmnopqrstuvwxyz0123456789 ", max_size=30)

#: A field key the parser may write; `kind` is reserved for the marker type.
FIELD_KEY = st.from_regex(r"[a-z][a-z_]{0,10}", fullmatch=True).filter(
    lambda key: key != "kind"
)

#: A field value with no whitespace, which is what the markers promise.
FIELD_VALUE = st.from_regex(r"[A-Za-z0-9_.:/-]{1,20}", fullmatch=True)

#: A libtest test name.
TEST_NAME = st.from_regex(r"[a-z][a-z0-9_:]{0,20}", fullmatch=True)

#: A profile the runner can select.
PROFILE = st.sampled_from(["pr", "scheduled"])


@given(
    prefix=PLAIN_TEXT,
    suffix=PLAIN_TEXT,
    word=st.sampled_from([START_MARKER, COMPLETE_MARKER]),
    fields=st.dictionaries(FIELD_KEY, FIELD_VALUE, max_size=4),
)
def test_parse_marker_finds_a_marker_anywhere_in_the_line(
    prefix: str, suffix: str, word: str, fields: dict[str, str]
) -> None:
    """A marker after arbitrary text is found with all of its fields."""
    tokens = [f"{key}={value}" for key, value in fields.items()]
    parsed = parse_marker(" ".join([prefix, word, *tokens, suffix]))

    assert parsed is not None, "the embedded marker must be found"
    expected_kind = "start" if word == START_MARKER else "complete"
    assert parsed["kind"] == expected_kind
    for key, value in fields.items():
        assert parsed[key] == value


@given(text=PLAIN_TEXT)
def test_parse_marker_ignores_text_without_a_marker(text: str) -> None:
    """Text that cannot contain a marker word parses as unrelated output."""
    assert parse_marker(text) is None


@given(name=TEST_NAME, profile=PROFILE)
def test_markers_agree_on_a_matching_pair(name: str, profile: str) -> None:
    """A start marker followed by a complete marker for the same run agrees."""
    output = "\n".join(
        [
            f"{START_MARKER} profile={profile} test={name}",
            f"{COMPLETE_MARKER} profile={profile} test={name}",
        ]
    )

    assert markers_agree(output, name, profile)


@given(name=TEST_NAME, other=TEST_NAME, profile=PROFILE)
def test_markers_disagree_when_the_test_differs(
    name: str, other: str, profile: str
) -> None:
    """A complete marker naming another test cannot complete this one."""
    assume(name != other)
    output = "\n".join(
        [
            f"{START_MARKER} profile={profile} test={name}",
            f"{COMPLETE_MARKER} profile={profile} test={other}",
        ]
    )

    assert not markers_agree(output, name, profile)


@given(name=TEST_NAME, profile=PROFILE, other=PROFILE)
def test_markers_disagree_when_the_profile_differs(
    name: str, profile: str, other: str
) -> None:
    """Both markers must repeat the profile the runner asked for."""
    assume(profile != other)
    output = "\n".join(
        [
            f"{START_MARKER} profile={profile} test={name}",
            f"{COMPLETE_MARKER} profile={other} test={name}",
        ]
    )

    assert not markers_agree(output, name, profile)


@given(name=TEST_NAME, profile=PROFILE)
def test_a_missing_complete_marker_does_not_agree(name: str, profile: str) -> None:
    """A start marker alone is an incomplete run, not a finished one."""
    output = f"{START_MARKER} profile={profile} test={name}"

    assert not markers_agree(output, name, profile)


@given(
    output=st.text(max_size=200),
    exit_code=st.integers(min_value=-128, max_value=255),
    name=TEST_NAME,
    profile=PROFILE,
)
def test_a_deadline_always_wins(
    output: str, exit_code: int, name: str, profile: str
) -> None:
    """A killed model is a timeout whatever its output and exit code say."""
    assert classify(output, exit_code, True, name, profile) == "timeout"


@given(
    output=st.text(max_size=200).filter(lambda text: BRANCH_LIMIT_TEXT not in text),
    exit_code=st.integers(min_value=-128, max_value=255).filter(
        lambda code: code != 0
    ),
    name=TEST_NAME,
    profile=PROFILE,
)
def test_a_nonzero_exit_is_failed_before_incomplete(
    output: str, exit_code: int, name: str, profile: str
) -> None:
    """Without a branch-limit message, a failing exit is `failed`."""
    assert classify(output, exit_code, False, name, profile) == "failed"


@given(name=TEST_NAME)
def test_a_log_name_is_safe_and_flat(name: str) -> None:
    """A model's log name has no module separator and ends in `.log`."""
    log = log_name(name)

    assert "::" not in log
    assert log.endswith(".log")


@given(name=TEST_NAME, other=TEST_NAME)
def test_distinct_models_get_distinct_logs(name: str, other: str) -> None:
    """Two different models cannot share one log file."""
    assume(name != other)

    assert log_name(name) != log_name(other)


@given(name=TEST_NAME, profile=PROFILE)
def test_the_reproduction_round_trips_through_the_shell(
    name: str, profile: str
) -> None:
    """The recorded command splits back into the inputs it names."""
    command = reproduction(profile, Path(f"{name}.toml"), Path("out"), "cargo")

    tokens = shlex.split(command)
    assert tokens[:2] == ["make", "test-loom"]
    assert f"LOOM_PROFILE={profile}" in tokens
    assert f"LOOM_MANIFEST={name}.toml" in tokens
    assert "LOOM_OUTPUT_DIR=out" in tokens
    assert "CARGO=cargo" in tokens


@given(names=st.lists(TEST_NAME, max_size=5, unique=True))
def test_a_listing_round_trips(names: list[str]) -> None:
    """Every `name: test` line is read back, in order."""
    text = "".join(f"{name}: test\n" for name in names) + "0 tests\n"

    assert parse_listing(text) == names


@given(
    timeout=st.integers(min_value=1, max_value=10**6),
    budget=st.integers(min_value=1, max_value=10**6),
)
def test_positive_profile_limits_are_accepted(timeout: int, budget: int) -> None:
    """Any positive per-model timeout and run budget is a valid manifest."""
    document = f"""
[profiles.pr]
model_timeout_seconds = {timeout}
run_budget_seconds = {budget}

[profiles.scheduled]
model_timeout_seconds = {timeout}
run_budget_seconds = {budget}

[[models]]
name = "a::loom_tests::one"
suite = "a"
spawned_threads = 0
context_threads = 1
"""

    manifest = parse_manifest(document)

    assert manifest.timeouts == {"pr": timeout, "scheduled": timeout}
    assert manifest.budgets == {"pr": budget, "scheduled": budget}


@given(
    spawned=st.integers(min_value=0, max_value=10),
    context=st.integers(min_value=0, max_value=10),
)
def test_a_context_below_the_participants_is_rejected(
    spawned: int, context: int
) -> None:
    """The context count must include the execution thread."""
    assume(context < spawned + 1)
    document = f"""
[profiles.pr]
model_timeout_seconds = 10
run_budget_seconds = 100

[profiles.scheduled]
model_timeout_seconds = 20
run_budget_seconds = 200

[[models]]
name = "a::loom_tests::one"
suite = "a"
spawned_threads = {spawned}
context_threads = {context}
"""

    with pytest.raises(DiscoveryError, match="must include the execution thread"):
        parse_manifest(document)
