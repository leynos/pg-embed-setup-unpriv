"""Drive what the schedule gate publishes, and how it reads GitHub.

A verdict is only useful if it reaches the workflow: the output conditions
every later step, the summary tells a reader why a day was skipped, and the
report directory keeps the verdict in the uploaded artefact. The HTTP seam and
the listing parser are held here too, so the token stays in a header and an
unusable answer becomes a refusal rather than a skip.

The version check on the outbound request is deliberately not asserted beyond
its presence: the pinned `X-GitHub-Api-Version` is a contract with GitHub, and
the test's job is to prove the request is authenticated and bounded, not to
restate the API's lifetime.
"""

from __future__ import annotations

import sys
import typing as typ
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))

# The scripts are not a package: they are importable only after the path
# insertion above, so these imports cannot precede it.
import loom_schedule_gate  # noqa: E402
from loom_fetch import FetchError, Fetched, HistoryError, HttpFetcher  # noqa: E402
from loom_history import parse_runs  # noqa: E402

from loom_history_fakes import (  # noqa: E402
    OTHER_SHA,
    SHA,
    Canned,
    listing,
    model_step,
    run_entry,
)

def test_the_verdict_is_written_to_the_output_and_the_upload(tmp_path: Path) -> None:
    """A skip is published for the workflow, the summary and the artefact."""
    output = tmp_path / "output"
    summary = tmp_path / "summary"
    report = tmp_path / "report"

    loom_schedule_gate.publish(
        loom_schedule_gate.Verdict(False, f"{SHA} passed"),
        output,
        summary,
        report,
    )

    assert "explore=false" in output.read_text(encoding="utf-8"), (
        "the output must carry explore=false"
    )
    assert "reason=" in output.read_text(encoding="utf-8"), (
        "the output must carry the reason"
    )
    assert "skipping" in summary.read_text(encoding="utf-8"), (
        "the summary must say the run skipped"
    )
    assert "skipping" in (report / "gate.md").read_text(encoding="utf-8"), (
        "the uploaded artefact must say the run skipped"
    )


def test_a_pull_request_trigger_exits_zero_and_explores(tmp_path: Path) -> None:
    """A pull request never consults the history and always explores, exit 0."""
    output = tmp_path / "output"
    summary = tmp_path / "summary"

    code = loom_schedule_gate.main(
        [
            "--event",
            "pull_request",
            "--api",
            "https://api.github.com",
            "--repository",
            "loey/pg",
            "--sha",
            SHA,
            "--output",
            str(output),
            "--summary",
            str(summary),
        ]
    )

    assert code == 0, "a pull request must not fail the lane"
    assert "explore=true" in output.read_text(encoding="utf-8"), (
        "a pull request must explore"
    )


def test_the_gate_exits_zero_even_when_it_skips(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """A real skip still exits zero, so the lane reports success, not failure.

    This is the path the lane takes on a quiet day. It must publish
    ``explore=false`` *and* exit zero: a non-zero exit here would fail the
    workflow step and turn a no-op into a red build. A schedule event drives
    it through ``main`` with a proven history.
    """
    seam = Canned(
        {
            "/jobs": model_step("success"),
            "/runs?": listing(run_entry(49142636086)),
        }
    )
    monkeypatch.setattr(loom_schedule_gate, "HttpFetcher", lambda token: seam)
    output = tmp_path / "output"
    summary = tmp_path / "summary"

    code = loom_schedule_gate.main(
        [
            "--event",
            "schedule",
            "--api",
            "https://api.github.com",
            "--repository",
            "loey/pg",
            "--sha",
            SHA,
            "--output",
            str(output),
            "--summary",
            str(summary),
        ]
    )

    assert code == 0, "a skip must not fail the lane"
    assert "explore=false" in output.read_text(encoding="utf-8"), (
        "the skip must reach the output"
    )


def test_an_unexpected_fault_still_publishes_exploration(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """A defect the gate did not anticipate must still explore, not skip.

    The broad catch in `_verdict` is the whole guarantee: this gate's only
    safe failure is to run. A fetcher that raises something other than the
    documented `HistoryError` -- a plain bug -- must still leave `explore=true`
    in the output and exit zero, or a defect here would quietly retire the
    daily check. The test drives `main` end to end with such a fetcher rather
    than asserting the raise, so it proves the assurance the module claims.
    """

    class Exploding:
        """Raise anything but `HistoryError`, as a bug would."""

        def __call__(self, url: str) -> Fetched:
            """Fail as a defect would, not as a documented refusal does."""
            raise TypeError("a defect the gate did not anticipate")

    monkeypatch.setattr(loom_schedule_gate, "HttpFetcher", lambda token: Exploding())
    output = tmp_path / "output"
    summary = tmp_path / "summary"

    code = loom_schedule_gate.main(
        [
            "--event",
            "schedule",
            "--api",
            "https://api.github.com",
            "--repository",
            "loey/pg",
            "--sha",
            SHA,
            "--output",
            str(output),
            "--summary",
            str(summary),
        ]
    )

    assert code == 0, "a fault must not fail the lane"
    assert "explore=true" in output.read_text(encoding="utf-8"), (
        "an unexpected fault must still publish exploration"
    )
    assert "failed unexpectedly" in output.read_text(encoding="utf-8"), (
        "an unexpected fault must say so in the reason"
    )


def test_the_http_fetcher_sends_the_token_in_a_header(monkeypatch: pytest.MonkeyPatch) -> None:
    """The token is a header on the request, and the body is decoded, not kept."""
    captured: dict[str, object] = {}

    class Response:
        """Stand in for the object `urlopen` returns."""

        status = 200

        def read(self) -> bytes:
            """Return a body the fetcher can decode as JSON."""
            return b'{"workflow_runs": []}'

        def __enter__(self) -> Response:
            """Enter the context as `urlopen`'s own response does."""
            return self

        def __exit__(self, *exc: object) -> None:
            """Leave the context without suppressing anything."""

    def fake_urlopen(request: object, timeout: float) -> Response:
        """Record the request and timeout, and answer with a canned body."""
        captured["request"] = request
        captured["timeout"] = timeout
        return Response()

    monkeypatch.setattr("urllib.request.urlopen", fake_urlopen)

    fetched = HttpFetcher("secret-token", limit_seconds=3.0)(
        "https://api.github.com/repos/loey/pg/actions/workflows/loom.yml/runs"
    )

    request = captured["request"]
    header = request.get_header("Authorization")  # type: ignore[attr-defined]
    assert header == "Bearer secret-token", "the token must travel as a header"
    assert captured["timeout"] == 3.0, "the request must carry the bound"
    assert fetched.document == {"workflow_runs": []}, (
        "the body must be decoded, not discarded"
    )
    version = request.get_header("X-github-api-version")  # type: ignore[attr-defined]
    assert version == "2022-11-28", (
        "the request must pin the API version, or a new default could change "
        "the shape of the answer the gate reads"
    )


def test_parse_runs_drops_runs_of_another_commit() -> None:
    """The query is not trusted on its own; each entry is rechecked."""
    document = {
        "workflow_runs": [
            run_entry(1, sha=SHA),
            run_entry(2, sha=OTHER_SHA),
            run_entry(3, event="push"),
        ]
    }

    runs = parse_runs(document, SHA)

    assert [run.identifier for run in runs] == [1], (
        "only the run of this commit survives the filter"
    )


def test_a_listing_that_is_not_an_object_is_refused() -> None:
    """An ambiguous document raises, and the guarded caller explores."""
    with pytest.raises(HistoryError):
        parse_runs([], SHA)


def test_fetch_error_is_caught_as_history_error() -> None:
    """A transport fault is caught by the gate's one error type, not beside it.

    `guarded_decide` catches `HistoryError`. If `FetchError` were not a
    subclass, an unreachable API would escape the guard and crash the gate
    instead of exploring, so the relationship is load-bearing, not
    incidental.
    """
    assert issubclass(FetchError, HistoryError), (
        "a fetch failure must be the kind of failure the gate already handles"
    )


def test_a_failed_publication_does_not_fail_the_lane(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """A write fault is reported, and the gate still exits zero.

    The conditioned setup and model steps also carry GitHub's implicit
    `success()` guard, so a gate step that failed on a full disk would skip
    the models and silence the daily check. Each destination is written
    independently, so the output survives a later summary failure.
    """
    output = tmp_path / "output"
    summary = tmp_path / "summary"
    original_open = Path.open

    def deny_summary(self: Path, *args: object, **kwargs: object) -> typ.Any:
        """Refuse to open the summary, as a full disk would."""
        if self == summary:
            raise OSError("no space left on device")
        return original_open(self, *args, **kwargs)

    monkeypatch.setattr(Path, "open", deny_summary)

    code = loom_schedule_gate.main(
        [
            "--event",
            "pull_request",
            "--api",
            "https://api.github.com",
            "--repository",
            "loey/pg",
            "--sha",
            SHA,
            "--output",
            str(output),
            "--summary",
            str(summary),
        ]
    )

    assert code == 0, "a publication fault must not fail the lane"
    assert "explore=true" in output.read_text(encoding="utf-8"), (
        "the output was written before the summary failed, so it survives"
    )
