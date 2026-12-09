"""Properties of Loom marker parsing and marker agreement.

The examples in the behavioural tests pin the spellings the Rust runner
emits. These properties generate the surrounding text and field sets those
examples do not: libtest's `--nocapture` progress prefix, trailing junk, and
field dictionaries the runner never wrote. A parser that only handled the
exact sample line would pass those examples and fail here.
"""

from __future__ import annotations

import sys
from pathlib import Path

from hypothesis import assume, given
from hypothesis import strategies as st

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

from loom_execution import markers_agree  # noqa: E402
from loom_report import (  # noqa: E402
    COMPLETE_MARKER,
    START_MARKER,
    parse_marker,
)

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
