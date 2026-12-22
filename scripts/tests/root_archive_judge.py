"""Validate the reviewed root archive command sequence.

The runtime recorder tests cover permissions, environment and cleanup. This
contract bounds which commands CI may execute and the order of the privilege
transition. Ignore indentation and standalone comments while retaining
quotes, which determine whether Bash expands variables.
"""

from __future__ import annotations

import shlex

ROOT_STEP = "Build and run nextest archives (root)"


def _command(line: str) -> list[str]:
    """Parse arguments and compare file modes by their octal value."""
    args = shlex.split(line, comments=True)
    match args:
        case ["chmod", mode, path]:
            return ["chmod", oct(int(mode, 8)), path]
        case ["install", "-m", mode, *paths]:
            return ["install", "-m", oct(int(mode, 8)), *paths]
        case ["sudo", *rest]:
            # shlex alone cannot distinguish literal from expanded arguments.
            if not line.rstrip().endswith('"$@"'):
                raise ValueError("sudo must forward the original argument vector")
            return ["sudo", *rest]
        case _:
            return args


def _invocations(script: str) -> list[list[str]]:
    """Fold shell continuations before parsing each logical command."""
    logical = script.replace("\\\n", "")
    return [args for line in logical.splitlines() if (args := _command(line))]


def _selection(args: list[str]) -> set[str]:
    """Bind option values before comparing flags independently of order."""
    remaining = iter(args)
    options = set()
    for flag in remaining:
        if flag in {"--bin", "--features", "--workspace-remap"}:
            value = next(remaining, "")
            if not value or value.startswith("-"):
                raise ValueError(f"missing value for {flag}")
            flag = f"{flag}={value}"
        if flag in options:
            raise ValueError(f"duplicate option {flag}")
        options.add(flag)
    return options


def _archive_options(args: list[str]) -> tuple[str, set[str]]:
    """Extract the archive path without joining tokens across the option."""
    index = args.index("--archive-file")
    before = _selection(args[:index])
    after = _selection(args[index + 2 :])
    if before & after:
        raise ValueError("duplicate selection across archive path")
    return args[index + 1], before | after


def _require(actual: object, expected: object, message: str) -> None:
    """Identify the violated contract and the observed arguments."""
    if actual != expected:
        raise ValueError(f"{message}: got {actual!r}")


def _matching(commands: list[list[str]], name: str) -> list[list[str]]:
    """Select all invocations of a given command in execution order."""
    return [args for args in commands if args[0] == name]


def _archive_path(build: list[str], selection: set[str]) -> str:
    """Validate one Cargo selection and return its private output path."""
    _require(build[:3], ["cargo", "nextest", "archive"], "expected archive build")
    path, options = _archive_options(build[3:])
    _require(options, selection, "incorrect archive selection")
    if not path.startswith("$archive_dir/"):
        raise ValueError("archive must be private")
    return path


def _check_archives(commands: list[list[str]]) -> None:
    """Require two distinct private archives consumed in Makefile order."""
    _, full, worker = _matching(commands, "cargo")
    paths = [
        _archive_path(full, {"--all-features", "--all-targets"}),
        _archive_path(
            worker,
            {
                "--tests",
                "--workspace",
                "--no-default-features",
                "--features=dev-worker",
            },
        ),
    ]
    _require(len(set(paths)), 2, "expected separate archives")
    for path, run in zip(paths, _matching(commands, "run_as_root"), strict=True):
        _require(
            run[1:4], ["cargo", "nextest", "run"], "only nextest run may be privileged"
        )
        _require(
            _archive_options(run[4:]),
            (path, {"--workspace-remap=$PWD"}),
            "archive or workspace mismatch",
        )


def _check_privileges(commands: list[list[str]]) -> None:
    """Check the sudo boundary independently of environment assignment order."""
    (sudo,) = _matching(commands, "sudo")
    if sudo[:3] != ["sudo", "-E", "env"] or sudo[-1] != "$@":
        raise ValueError("expected sudo to forward the test command")
    required = {
        "HOME=$HOME",
        "RUSTUP_HOME=$RUSTUP_HOME",
        "CARGO_HOME=$CARGO_HOME",
        "GITHUB_TOKEN=$GITHUB_TOKEN",
        "PG_EMBEDDED_WORKER=$PG_EMBEDDED_WORKER",
        "PG_EMBED_REQUIRE_LIVE=1",
        "RUSTC_WRAPPER=",
        "PATH=$CARGO_HOME/bin:$PATH",
    }
    if set(sudo[3:-1]) != required:
        raise ValueError("incorrect sudo environment")


def _check_staging(commands: list[list[str]]) -> None:
    """Keep the archives private and clean both allocations on exit."""
    (mode,) = _matching(commands, "chmod")
    _require(mode[1:], ["0o755", "$exe_dir"], "worker directory access")
    (install,) = _matching(commands, "install")
    _require(install[1:3], ["-m", "0o755"], "worker must be executable")
    _require(install[-1], "$PG_EMBEDDED_WORKER", "worker destination")
    cleanup = _matching(commands, "trap")[-1]
    _require(cleanup[-1], "EXIT", "missing exit trap")
    _require(
        set(shlex.split(cleanup[1])),
        {"rm", "-rf", "$exe_dir", "$archive_dir"},
        "cleanup",
    )


def _check_commands(commands: list[list[str]]) -> None:
    """Reject extra shell commands, including prefixed builds and nested sudo."""
    permitted = {
        "trap",
        "chmod",
        "install",
        "export",
        "cargo",
        "run_as_root()",
        ":",
        "sudo",
        "}",
        "run_as_root",
    }
    for args in commands[:-1]:
        if args[0] not in permitted and not args[0].startswith(
            ("exe_dir=$(mktemp ", "archive_dir=$(mktemp ")
        ):
            raise ValueError(f"unrecognised operation {args[0]}")


def _check_order(commands: list[list[str]]) -> None:
    """Only order operations with dependencies on each other."""
    phases = [
        args[0] for args in commands if args[0] in {"cargo", "install", "run_as_root"}
    ]
    expected = ["cargo", "install", "cargo", "cargo", "run_as_root", "run_as_root"]
    _require(phases, expected, "unexpected build or run order")
    build = _matching(commands, "cargo")[0]
    _require(build[1], "build", "expected worker build")
    _require(
        _selection(build[2:]), {"--bin=pg_worker", "--all-features"}, "worker selection"
    )
    layout = ["export", "CARGO_UNSTABLE_BUILD_DIR_NEW_LAYOUT=false"]
    if commands.index(layout) > commands.index(build):
        raise ValueError("select the compatible layout before compiling")
    _require(
        commands[-1][-2:],
        ["make", "test-doc"],
        "make test-doc must not run before both archive runs finish",
    )
    _require(
        set(commands[-1][:-2]),
        {"RUSTFLAGS=", "PG_EMBED_REQUIRE_LIVE=1"},
        "doctest environment",
    )


def _sequence_faults(script: str) -> list[str]:
    """Judge privilege, ordering and staging without comparing fixture text."""
    try:
        commands = _invocations(script)
        _check_order(commands)
        _check_commands(commands)
        _check_archives(commands)
        _check_privileges(commands)
        _check_staging(commands)
    except (ValueError, IndexError) as error:
        return [f"invalid shell invocation: {error}"]
    return []


def root_faults(step: dict) -> list[str]:
    """Return faults against the root step's cache and privilege boundary.

    Parameters
    ----------
    step : dict
        The root step from the parsed build-test workflow.

    Returns
    -------
    list[str]
        Step-labelled diagnostics, empty for the permitted sequence.
    """
    faults = _sequence_faults(str(step.get("run", "")))
    environment = step.get("env") or {}
    if "RUSTC_WRAPPER" in environment:
        faults.append("overrides the inherited runner RUSTC_WRAPPER in its env")
    return [f"{ROOT_STEP}: {fault}" for fault in faults]
