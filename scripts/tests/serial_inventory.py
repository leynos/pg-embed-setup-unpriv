"""Discover the integration-test binaries that take the scenario lock.

``tests/support/serial.rs`` guards the shared PostgreSQL cache, the
installation directories and process-wide state with a cross-process file
lock. A binary whose own cases take ``serial_guard``, or hold a
``ScenarioSerialGuard``, contends for that lock, so the nextest ``serial``
group must hold it (#254). Discovery reads the sources rather than a list,
because a value pinned in a manually maintained list cannot notice a binary
nobody listed.

The module's own unit tests take the same lock, but the group covers them
with its embedded ``serial::tests::*`` term instead of whole-binary
membership. The files compiled under the module's own name are therefore
excluded here: counting their ``serial_guard`` uses would make every binary
that compiles the module a member, including the ones whose scenarios are
isolated behind ``local_serial_guard``. That over-approximation is what this
contract replaces. Membership exclusion follows the namespace the module
compiles rather than its directory, because a file that merely lives in
``support/serial/`` but is declared by a binary's crate root is named under
that binary and belongs to it. The declaration site, not the path alone,
decides: a file the module declares is exempt only when the binary reaches
it through the module, and a crate root that declares the same file itself
compiles a second copy whose tests are named under the binary. An orphan
fault asks the other question,
whether a lock use belongs to the lock module at all, so it keeps the
directory rule: a file there that no binary compiles has no tests for any
term to schedule.

Reading deliberately reuses :mod:`cluster_sources`, whose ``binary_sources``
resolves a crate root and the modules it declares, including a ``#[path]``
override into ``tests/support``. A lock use in a support module is thereby
attributed to the binary that compiles it, and a lock use no binary compiles
is reported rather than silently ignored.

The scan is lexical, so a reference in a comment counts. A false positive is
a prompt to review the binary rather than a defect in the reader.
"""

from __future__ import annotations

import collections.abc as cabc
import re
import typing as typ
from pathlib import Path

from cluster_sources import (
    TESTS_DIR,
    SourceLoadError,
    binary_own_sources,
    binary_sources,
    load_test_sources,
)

#: The API that takes the cross-process lock. ``local_serial_guard`` and
#: ``ScenarioLocalGuard`` are separate identifiers, so a word-boundary match
#: does not confuse the in-process guard with the shared one.
_LOCK_API: typ.Final[re.Pattern[str]] = re.compile(
    r"\b(?:serial_guard|ScenarioSerialGuard)\b"
)

#: The scenario-lock module, whose own uses the group's embedded term covers.
_LOCK_MODULE: typ.Final[Path] = Path("support") / "serial.rs"


def _lock_module(root: Path) -> Path:
    """Return the lock module's resolved path under ``root``."""
    return root / _LOCK_MODULE


def _in_lock_area(path: Path, root: Path) -> bool:
    """Return whether ``path`` lies in the lock module's own area.

    This answers a different question from membership: an orphan fault
    asks whether a lock use belongs to the lock module at all, while
    membership asks which tests a binary compiles. A file in
    this area that no binary compiles has no tests for any term to
    schedule, so it is not reported; a file the crate root declares
    itself is still a member, because its tests are named under the
    binary.

    Parameters
    ----------
    path : Path
        A resolved source path.
    root : Path
        The resolved directory holding the integration-test sources.

    Returns
    -------
    bool
        True for the module file and every file in its directory, and
        False for a path outside ``root``. A source reached through a
        symlink that leaves the test tree resolves outside ``root``, and
        an unanswerable question is not a reason to stop the scan.
    """
    if not path.is_relative_to(root):
        return False
    relative = path.relative_to(root)
    lock_directory = _LOCK_MODULE.parent / _LOCK_MODULE.stem
    return relative == _LOCK_MODULE or lock_directory in relative.parents


def _orphan_faults(
    sources: cabc.Mapping[Path, str],
    attributed: cabc.Set[Path],
    *,
    root: Path,
) -> list[str]:
    """Report a lock use that no test binary compiles.

    Parameters
    ----------
    sources : Mapping[Path, str]
        The loaded test sources, keyed by resolved path.
    attributed : Set[Path]
        Every source some binary compiles.
    root : Path
        The resolved directory holding the integration-test sources.

    Returns
    -------
    list[str]
        One fault naming the unattributed sources, or empty when every
        lock use belongs to a binary. A file in the lock module's own
        area is not reported, because it has no tests to schedule and the
        module's tests are covered by name rather than by a filter term.
    """
    orphans = sorted(
        source
        for source in sources
        if source not in attributed
        and not _in_lock_area(source, root)
        and _LOCK_API.search(sources[source])
    )
    if not orphans:
        return []
    return [
        "the scenario lock is taken outside any test binary, so no "
        "filter term can schedule it: "
        + ", ".join(str(source) for source in orphans)
    ]


def lock_consuming_binaries(
    sources: cabc.Mapping[Path, str], *, root: Path
) -> tuple[frozenset[str], list[str]]:
    """Classify loaded test sources by whether they take the lock.

    Parameters
    ----------
    sources : Mapping[Path, str]
        The loaded test sources, keyed by resolved path.
    root : Path
        The resolved directory holding the integration-test sources.

    Returns
    -------
    tuple
        The binaries whose own code takes the lock, and any faults. A
        source outside every binary that takes the lock is a fault,
        because no filter term can schedule it.
    """
    binaries = binary_sources(sources, root=root)
    lock_module = _lock_module(root)
    own = binary_own_sources(sources, root=root, barrier=lock_module)
    members = {
        name
        for name, compiled in own.items()
        if any(
            _LOCK_API.search(sources[source])
            for source in sorted(compiled - {lock_module})
        )
    }
    attributed = {
        source for compiled in binaries.values() for source in compiled
    }
    return frozenset(members), _orphan_faults(
        sources, attributed, root=root
    )


def _unresolvable_fault(tests_dir: Path, error: OSError | RuntimeError) -> str:
    """Report a test directory whose path cannot be resolved.

    Parameters
    ----------
    tests_dir : Path
        The directory the caller asked to scan.
    error : OSError or RuntimeError
        The failure :meth:`Path.resolve` raised.

    Returns
    -------
    str
        One fault naming the directory and the cause.
    """
    return f"cannot resolve the test directory {tests_dir}: {error}"


def scan_lock_consuming_binaries(
    tests_dir: Path = TESTS_DIR,
) -> tuple[frozenset[str], list[str]]:
    """Load the test tree and return the binaries that take the lock.

    Parameters
    ----------
    tests_dir : Path
        The directory holding the integration-test sources.

    Returns
    -------
    tuple
        The discovered binary names, and any faults. A tree that cannot
        be read is reported as a fault rather than raised, so the caller
        receives every way of drifting through one channel.

    Examples
    --------
    >>> members, faults = scan_lock_consuming_binaries()
    >>> isinstance(members, frozenset), faults
    (True, [])
    """
    try:
        # Non-strict resolution is deliberate: a missing directory still
        # reaches the loader, which reports it against the path a reader
        # can act on. Only a resolution that cannot complete at all, such
        # as a symlink loop, is reported here.
        root = tests_dir.resolve()
    except (OSError, RuntimeError) as error:
        return frozenset(), [_unresolvable_fault(tests_dir, error)]
    try:
        sources = load_test_sources(root)
    except SourceLoadError as error:
        return frozenset(), [str(error)]
    return lock_consuming_binaries(sources, root=root)