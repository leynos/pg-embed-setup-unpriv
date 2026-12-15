"""End-to-end coverage for the schedule gate's real boundaries.

The other suites replace the HTTP seam with a canned fetcher. These tests
exercise the parts that stand-in never touches: the `urllib` request path,
the subprocess command line, and the files the gate writes. A local
`ThreadingHTTPServer` answers with GitHub-shaped JSON, so the gate is driven
exactly as the workflow drives it, without a token, a network, or Loom.

Also covered: `HttpFetcher`'s mapping of refused and failed requests, which
the decision tests never reach because they stub the seam above it.
"""

from __future__ import annotations

import json
import subprocess
import sys
import threading
import typing as typ
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = REPO_ROOT / "scripts"
GATE = SCRIPTS / "loom_schedule_gate.py"
sys.path.insert(0, str(SCRIPTS))

import loom_fetch  # noqa: E402
from loom_fetch import FetchError, HttpFetcher  # noqa: E402

SHA = "8b98fd498004d565c487700d39141edfd6b7dfba"
MODEL_STEP = "Run Loom models"
#: A token that must never reach the local server's log.
SECRET_TOKEN = "dummy-token-not-a-secret"


def _run_listing(*entries: dict[str, object]) -> dict[str, object]:
    """Return a GitHub-shaped run listing."""
    return {"workflow_runs": list(entries)}


def _run_entry(identifier: int = 49142636086, sha: str = SHA) -> dict[str, object]:
    """Return one scheduled, successful run entry for `sha`."""
    return {
        "id": identifier,
        "event": "schedule",
        "head_sha": sha,
        "status": "completed",
        "conclusion": "success",
        "run_attempt": 1,
        "html_url": f"https://example.test/actions/runs/{identifier}",
    }


def _job_listing(conclusion: str = "success") -> dict[str, object]:
    """Return a job listing whose model step concluded as asked."""
    return {
        "jobs": [
            {
                "run_attempt": 1,
                "steps": [
                    {
                        "name": MODEL_STEP,
                        "status": "completed",
                        "conclusion": conclusion,
                    }
                ],
            }
        ]
    }


@dataclass
class _Answers:
    """The documents one server answers with, plus what it was asked for.

    Attributes
    ----------
    runs : tuple[dict, int]
        The run listing and the status to serve it under.
    jobs : tuple[dict, int]
        The job listing and the status to serve it under.
    requests : list[tuple[str, str | None]]
        Every `(path, authorization)` the server saw, in order.
    """

    runs: tuple[dict[str, object], int]
    jobs: tuple[dict[str, object], int]
    requests: list[tuple[str, str | None]] = field(default_factory=list)


class _Handler(BaseHTTPRequestHandler):
    """Serve the test's canned listings and record each request."""

    answers: _Answers

    def do_GET(self) -> None:  # noqa: N802 - the base class names it
        """Route a runs or jobs path to its canned answer, recording the call."""
        path = self.path.split("?", 1)[0]
        self.answers.requests.append(
            (path, self.headers.get("Authorization"))
        )
        document, status = (
            self.answers.jobs if "/jobs" in path else self.answers.runs
        )
        body = json.dumps(document).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt: str, *args: object) -> None:
        """Stay silent: the test asserts on recorded calls, not stderr."""


@dataclass
class _Server:
    """A running local GitHub stand-in and the base URL to reach it.

    Attributes
    ----------
    api : str
        The `http://127.0.0.1:<port>` base the gate is pointed at.
    answers : _Answers
        The canned listings and the recorded calls.
    """

    api: str
    answers: _Answers


@pytest.fixture
def server() -> typ.Iterator[_Server]:
    """Start a local server whose answers a test may still adjust.

    Yields
    ------
    _Server
        The base URL and the mutable answer table, so a test can set the run
        and job listings (and their statuses) before invoking the gate.
    """
    answers = _Answers(runs=({"workflow_runs": []}, 200), jobs=({}, 200))
    _Handler.answers = answers
    httpd = ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    try:
        yield _Server(f"http://127.0.0.1:{httpd.server_address[1]}", answers)
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join(timeout=5)


def _invoke(
    api: str, event: str, tmp_path: Path, sha: str = SHA
) -> tuple[int, str, str, str, str]:
    """Run the gate as a subprocess and return its code and its four texts.

    Returns
    -------
    tuple[int, str, str, str, str]
        The exit code, the `$GITHUB_OUTPUT` text, the step summary, the
        `gate.md` the run wrote, and the process's own stdout and stderr.
        The last exists so a test can prove the token never reaches a log.
    """
    output = tmp_path / "output"
    summary = tmp_path / "summary"
    report = tmp_path / "report"
    result = subprocess.run(
        [
            sys.executable,
            str(GATE),
            "--event",
            event,
            "--api",
            api,
            "--repository",
            "loey/pg",
            "--sha",
            sha,
            "--output",
            str(output),
            "--summary",
            str(summary),
            "--report-dir",
            str(report),
        ],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=False,
        env={"GITHUB_TOKEN": SECRET_TOKEN, "PATH": "/usr/bin:/bin"},
    )
    return (
        result.returncode,
        output.read_text(encoding="utf-8") if output.exists() else "",
        summary.read_text(encoding="utf-8") if summary.exists() else "",
        (report / "gate.md").read_text(encoding="utf-8")
        if (report / "gate.md").exists()
        else "",
        result.stdout + result.stderr,
    )


def test_a_proven_sha_skips_end_to_end(server: _Server, tmp_path: Path) -> None:
    """The whole no-op path, over a real socket, writes `explore=false`."""
    server.answers.runs = (_run_listing(_run_entry()), 200)
    server.answers.jobs = (_job_listing(), 200)

    code, output, summary, gate, _log = _invoke(server.api, "schedule", tmp_path)

    assert code == 0, "a skip must still exit zero"
    assert "explore=false" in output, "the skip must reach $GITHUB_OUTPUT"
    assert SHA in output, "the output must name the commit"
    assert "skipping" in summary and "skipping" in gate, (
        "the skip must reach the summary and the uploaded artefact"
    )


def test_the_token_is_sent_as_a_header_and_never_logged(
    server: _Server, tmp_path: Path
) -> None:
    """The bearer token travels in a header; it never appears in the output."""
    server.answers.runs = (_run_listing(_run_entry()), 200)
    server.answers.jobs = (_job_listing(), 200)

    _, output, summary, gate, log = _invoke(server.api, "schedule", tmp_path)

    sent = [auth for _, auth in server.answers.requests]
    assert sent and all(auth == f"Bearer {SECRET_TOKEN}" for auth in sent), (
        "every request must carry the token as a bearer header"
    )
    assert SECRET_TOKEN not in (output + summary + gate), (
        "the token must never reach a published text"
    )
    assert SECRET_TOKEN not in log, (
        "the token must never reach the workflow log either, so a regression "
        "that printed the request or an exception carrying its headers would "
        "be caught here rather than on a public run page"
    )


@pytest.mark.parametrize("status", [401, 500])
def test_a_refused_api_explores_end_to_end(
    server: _Server, tmp_path: Path, status: int
) -> None:
    """A refused history is reported and the lane explores, exit 0."""
    server.answers.runs = (_run_listing(), status)

    code, output, _, _, _ = _invoke(server.api, "schedule", tmp_path)

    assert code == 0, "a refusal must not fail the lane"
    assert "explore=true" in output, "a refusal must explore"
    assert str(status) in output, "the reason must name the status"


def test_a_closed_port_explores_end_to_end(tmp_path: Path) -> None:
    """A connection that cannot be made is a reported explore, not a crash."""
    code, output, _, _, _ = _invoke("http://127.0.0.1:9", "schedule", tmp_path)

    assert code == 0, "an unreachable API must not fail the lane"
    assert "explore=true" in output, "an unreachable API must explore"
    assert "unavailable or ambiguous" in output, (
        "the reason must say the check could not be trusted"
    )


def test_a_pull_request_makes_no_request_end_to_end(
    server: _Server, tmp_path: Path
) -> None:
    """A pull request explores without consulting the history at all."""
    server.answers.runs = (_run_listing(_run_entry()), 200)

    code, output, _, _, _ = _invoke(server.api, "pull_request", tmp_path)

    assert code == 0, "a pull request must not fail the lane"
    assert "explore=true" in output, "a pull request must explore"
    assert server.answers.requests == [], (
        "an unchanged trigger must not spend a request"
    )


def test_a_green_run_whose_model_step_failed_explores_end_to_end(
    server: _Server, tmp_path: Path
) -> None:
    """The issue's sharpest case, over the wire: green run, failed step."""
    server.answers.runs = (_run_listing(_run_entry()), 200)
    server.answers.jobs = (_job_listing("failure"), 200)

    _, output, _, _, _ = _invoke(server.api, "schedule", tmp_path)

    assert "explore=true" in output, (
        "a green run whose model step failed executed nothing and must explore"
    )


# --- HttpFetcher's error mapping ------------------------------------------


def test_http_error_becomes_a_refusal_answer(monkeypatch: pytest.MonkeyPatch) -> None:
    """A refused request is a `Fetched` with the status, not an exception."""

    def refuse(request: object, timeout: float) -> object:
        """Refuse the request the way `urlopen` reports a 403."""
        raise urllib.error.HTTPError(
            "https://api.github.com/x", 403, "Forbidden", {}, None
        )

    monkeypatch.setattr(loom_fetch, "send", refuse)

    fetched = HttpFetcher("token")(("https://api.github.com/x"))

    assert fetched.status == 403, "the refusal is reported as an answer"
    assert fetched.document is None, "no body is kept from a refusal"


@pytest.mark.parametrize(
    "failure",
    [
        pytest.param(urllib.error.URLError("refused"), id="url-error"),
        pytest.param(TimeoutError("timed out"), id="timeout"),
    ],
)
def test_a_failed_request_raises_fetch_error(
    monkeypatch: pytest.MonkeyPatch, failure: BaseException
) -> None:
    """A request that never produced a status raises the documented error."""

    def fail(request: object, timeout: float) -> object:
        """Fail without producing a status, as a transport fault does."""
        raise failure

    monkeypatch.setattr(loom_fetch, "send", fail)

    with pytest.raises(FetchError) as caught:
        HttpFetcher("token")("https://api.github.com/repos/o/r/runs?event=schedule")

    assert "https://api.github.com/repos/o/r/runs" in str(caught.value), (
        "the error names the endpoint, without the query"
    )


@pytest.mark.parametrize(
    "url",
    [
        pytest.param("http://api.github.com/repos/o/r/runs", id="remote-http"),
        pytest.param("file:///etc/passwd", id="file-scheme"),
        pytest.param("ftp://example.test/x", id="ftp-scheme"),
    ],
)
def test_a_url_the_token_may_not_reach_is_refused_before_any_request(
    monkeypatch: pytest.MonkeyPatch, url: str
) -> None:
    """The bearer token must not travel to an unsafe scheme or a remote host.

    Plain HTTP would send the token in cleartext, and `urlopen` would happily
    follow `file://` or `ftp://`. The scheme and host are checked before the
    request is built, so no such call reaches the network.
    """

    def forbidden(request: object, timeout: float) -> object:
        """Fail if any request is built, so an unsafe URL never is."""
        raise AssertionError("no request may be built for an unsafe URL")

    monkeypatch.setattr(loom_fetch, "send", forbidden)

    with pytest.raises(FetchError):
        HttpFetcher("secret-token")(url)


def test_the_opener_refuses_redirects() -> None:
    """The module's opener carries a handler that returns no redirect request."""
    handler = loom_fetch._RefuseRedirects()
    request = urllib.request.Request("https://api.github.com/x")

    redirect = handler.redirect_request(
        request, None, 302, "Found", {}, "http://evil.test/x"
    )

    assert redirect is None, (
        "refusing the redirect is what keeps the token off the other host"
    )
