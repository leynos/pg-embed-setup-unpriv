"""Read one bounded, read-only answer from the GitHub API, and nothing else.

The schedule gate asks GitHub a single question per run. This module owns the
request itself: it builds the URL the caller already assembled, carries the
workflow's read-only token in a header, decodes the JSON body and drops the
bytes. The token and the body never reach a message, so neither can reach a
log, which is what makes it safe to run before any cache or toolchain exists.

A status other than 200 is returned rather than raised: the gate reports it
and explores, which is the only safe answer to a refusal. A request that did
not complete at all is raised as `HistoryError`, because the caller must log a
reason before it explores.

Examples
--------
>>> decode(b'{"workflow_runs": []}')
{'workflow_runs': []}
>>> Fetched(404, None).status
404
"""

from __future__ import annotations

import json
import typing as typ
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass

#: How long one HTTP request may take.
REQUEST_SECONDS: typ.Final = 10.0

#: The only HTTP status the gate reads a document from.
OK: typ.Final = 200

#: The API version the request names, so a future default cannot change shape.
API_VERSION: typ.Final = "2022-11-28"

#: The client name sent with every request.
USER_AGENT: typ.Final = "pg-embed-setup-unpriv-loom-schedule-gate"


class _RefuseRedirects(urllib.request.HTTPRedirectHandler):
    """Refuse every redirect, so the token never follows a 3xx elsewhere.

    urllib follows redirects by default and re-sends the request headers,
    including `Authorization`. A 3xx from an https host to a plain-http one
    would carry the bearer token in cleartext, past the scheme check that only
    sees the first URL. The GitHub API needs no redirect for these reads, so
    refusing them closes the hole; a refused redirect surfaces as an
    `HTTPError`, which the caller reports and explores.
    """

    def redirect_request(self, *args: object) -> None:
        """Return None, so no redirect is followed.

        The positional arguments (`req`, `fp`, `code`, `msg`, `headers`,
        `newurl`) are fixed by `urllib.request.HTTPRedirectHandler`; they are
        accepted whole and ignored. Returning None is what tells urllib not
        to follow the redirect.
        """
        return None


#: An opener that refuses redirects, so the token travels only to the URL
#: whose scheme and host were checked.
_OPENER: typ.Final = urllib.request.build_opener(_RefuseRedirects)


def send(request: urllib.request.Request, timeout: float) -> Fetched:
    """Send one request through the non-redirecting opener.

    A separate function is the seam the tests replace: they provide a canned
    response or a fault without touching the private opener, and the real
    opener still refuses redirects.

    Parameters
    ----------
    request : urllib.request.Request
        The authenticated request to send.
    timeout : float
        The socket timeout, in seconds.

    Returns
    -------
    Fetched
        The status and, when it decoded, the JSON body.
    """
    # S310 is suppressed because the caller checks the scheme and host, and
    # the opener refuses redirects, so the token cannot follow a 3xx.
    with _OPENER.open(request, timeout=timeout) as response:  # noqa: S310
        return Fetched(int(response.status), decode(response.read()))


class HistoryError(Exception):
    """Raised when the scheduled history cannot be read or trusted."""


class FetchError(HistoryError):
    """Raised when one request did not complete.

    Attributes
    ----------
    endpoint : str
        The URL the request was made to, without its query.
    """

    def __init__(self, endpoint: str, reason: object) -> None:
        """Build the diagnosis for a request that never produced a status.

        Examples
        --------
        >>> str(FetchError("https://api.github.com/x", "timed out"))
        'the request to https://api.github.com/x failed: timed out'
        """
        self.endpoint = endpoint
        super().__init__(f"the request to {endpoint} failed: {reason}")


@dataclass(frozen=True)
class Fetched:
    """One API response, reduced to the parts the gate may look at.

    Attributes
    ----------
    status : int
        The HTTP status code.
    document : object
        The decoded JSON body, or `None` when the body was not JSON. The raw
        body is never kept, so it cannot reach a log by accident.
    """

    status: int
    document: object


class Fetcher(typ.Protocol):
    """Fetch one absolute GitHub API URL and return its response.

    Examples
    --------
    A canned fetcher stands in for the network in the tests:

    >>> class Canned:
    ...     def __call__(self, url: str) -> Fetched:
    ...         return Fetched(200, {"workflow_runs": []})
    >>> Canned()("https://api.github.com/repos/o/r/runs").document
    {'workflow_runs': []}
    """

    def __call__(self, url: str) -> Fetched:
        """Return the response for `url`, raising when the call did not finish."""


@dataclass(frozen=True)
class HttpFetcher:
    """Fetch GitHub API URLs under a bearer token, logging neither.

    Attributes
    ----------
    token : str
        The workflow's read-only token. It is written into the request header
        and never into a message.
    limit_seconds : float
        The socket timeout of one request.
    """

    token: str
    limit_seconds: float = REQUEST_SECONDS

    def __call__(self, url: str) -> Fetched:
        """Return the response for `url`.

        Parameters
        ----------
        url : str
            The absolute GitHub API URL to read.

        Returns
        -------
        Fetched
            The status and, when it decoded, the JSON body.

        Raises
        ------
        FetchError
            If the request did not complete. The message names the endpoint
            without its query and never carries the token or a body.

        Examples
        --------
        A refusal is a returned status; no response object is built:

        >>> Fetched(403, None).status
        403
        """
        if not _scheme_is_safe(url):
            # A bearer token must not travel in cleartext beyond loopback.
            # `urlopen` would also accept file:// and ftp://, which a caller
            # must never reach, so the scheme is checked before the request.
            raise FetchError(_endpoint(url), "a URL the token may not be sent to")
        request = self._request(url)
        try:
            return send(request, self.limit_seconds)
        except urllib.error.HTTPError as err:
            # A refusal is an answer: the gate reports the status and runs.
            return Fetched(int(err.code), None)
        except (urllib.error.URLError, TimeoutError, OSError) as err:
            raise FetchError(_endpoint(url), getattr(err, "reason", err)) from err

    def _request(self, url: str) -> urllib.request.Request:
        """Build the authenticated read-only request for `url`."""
        return urllib.request.Request(
            url,
            headers={
                "Accept": "application/vnd.github+json",
                "Authorization": f"Bearer {self.token}",
                "X-GitHub-Api-Version": API_VERSION,
                "User-Agent": USER_AGENT,
            },
        )


def decode(body: bytes) -> object:
    """Return the decoded JSON body, or `None` when it is not JSON.

    Examples
    --------
    >>> decode(b'{"a": 1}')
    {'a': 1}
    >>> decode(b'not json') is None
    True
    """
    try:
        return json.loads(body)
    except ValueError:
        # `json` reports bad UTF-8 and bad syntax with the same base class.
        return None


def _scheme_is_safe(url: str) -> bool:
    """Return whether the token may be sent to `url`.

    HTTPS is the only scheme that protects the bearer token in transit; plain
    HTTP is allowed only for a loopback host, which a local test server uses
    and which never leaves the machine. Anything else -- a remote `http://`,
    `file://`, `ftp://` -- is refused before the token is attached.

    Examples
    --------
    >>> _scheme_is_safe("https://api.github.com/x")
    True
    >>> _scheme_is_safe("http://127.0.0.1:8000/x")
    True
    >>> _scheme_is_safe("http://api.github.com/x")
    False
    """
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme == "https":
        return True
    if parsed.scheme != "http":
        return False
    host = parsed.hostname or ""
    return host in {"127.0.0.1", "::1", "localhost"}


def _endpoint(url: str) -> str:
    """Return a URL without its query, keeping a log line short and stable.

    Examples
    --------
    >>> _endpoint("https://api.github.com/repos/o/r/runs?event=schedule")
    'https://api.github.com/repos/o/r/runs'
    """
    return url.split("?", 1)[0]
