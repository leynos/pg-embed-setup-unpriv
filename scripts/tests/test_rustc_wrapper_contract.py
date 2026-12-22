"""Hold the two sccache-sensitive CI steps to the workflow.

A check run only over the real file passes whether or not it discriminates, so
each way of restoring the wrapper or breaking the archive split is driven
through the judge first and must fail, and the real `ci.yml` is judged last.
The permitted root sequence is also run through a recorder harness so its
wrapper, sudo status and staged paths are observable without a real runner.
"""

from __future__ import annotations

from pathlib import Path

import pytest
from hypothesis import given, strategies as st
from root_archive_judge import root_faults
from root_archive_fixture import _ROOT_SCRIPT, _changed
from rustc_wrapper import ROOT_STEP, UNPRIVILEGED_STEP, wrapper_faults
from workflow_reader import Workflow

REPOSITORY_ROOT = Path(__file__).resolve().parents[2]
CI = ".github/workflows/ci.yml"

UNPRIVILEGED_ENV = '        env:\n          RUSTC_WRAPPER: ""\n'
ROOT_ENV = (
    '        env:\n          RUSTFLAGS: "-D warnings -Zthreads=8 '
    '-Clink-arg=-fuse-ld=mold"\n'
)



def _indent(script: str) -> str:
    """Indent a workflow run block by ten spaces."""
    return "\n".join("          " + line if line else "" for line in script.splitlines()) + "\n"


def _workflow(
    root_script: str = _ROOT_SCRIPT,
    *,
    root_env: str = "",
    unprivileged_env: str = UNPRIVILEGED_ENV,
) -> Workflow:
    """Build a workflow fragment with the given root and unprivileged steps."""
    text = f"""
"on": pull_request
jobs:
  build-test:
    steps:
      - name: {UNPRIVILEGED_STEP}
{unprivileged_env}        run: cargo nextest run
      - name: {ROOT_STEP}
{root_env}        run: |
{_indent(root_script)}
"""
    return Workflow.parse(CI, text)


def _faults_for(root_script: str = _ROOT_SCRIPT, **kwargs: str) -> list[str]:
    """Judge a root script embedded in the reference workflow."""
    return wrapper_faults(_workflow(root_script, **kwargs))




def test_the_good_shape_has_no_fault() -> None:
    """Both steps empty the wrapper and the root step keeps the archive split."""
    faults = wrapper_faults(_workflow())
    assert faults == [], f"the reference workflow must be fault-free, got {faults}"


def test_the_real_ci_workflow_keeps_the_archive_wrapper_shape() -> None:
    """The repository's own `ci.yml` keeps plain and archived test shapes."""
    text = (REPOSITORY_ROOT / CI).read_text(encoding="utf-8")
    faults = wrapper_faults(Workflow.parse(CI, text))
    assert faults == [], f"ci.yml must keep the archive wrapper shape, got {faults}"


@pytest.mark.parametrize(
    ("old", "new"),
    [
        ('          RUSTC_WRAPPER: ""\n', ""),
        ('RUSTC_WRAPPER: ""', "RUSTC_WRAPPER: sccache"),
    ],
    ids=["unprivileged-unset", "unprivileged-sccache"],
)
def test_restoring_the_wrapper_in_the_unprivileged_step_is_a_fault(old: str, new: str) -> None:
    """Each way of letting the wrapper back into the unprivileged step names it."""
    assert old in UNPRIVILEGED_ENV, f"missing mutation target {old!r}"
    faults = wrapper_faults(_workflow(unprivileged_env=UNPRIVILEGED_ENV.replace(old, new)))
    assert faults, f"replacing {old!r} with {new!r} must be reported"
    assert all(UNPRIVILEGED_STEP in fault for fault in faults), faults


@pytest.mark.parametrize(
    ("old", "new"),
    [
        ("    RUSTC_WRAPPER= \\\n", ""),
        ("    RUSTC_WRAPPER= \\\n", "    RUSTC_WRAPPER=sccache \\\n"),
        (
            "cargo build --bin pg_worker --all-features",
            "RUSTC_WRAPPER= cargo build --bin pg_worker --all-features",
        ),
    ],
    ids=["root-dropped", "root-sccache", "runner-cleared"],
)
def test_broken_root_wrapper_is_a_fault(old: str, new: str) -> None:
    """Each way of getting wrapper handling wrong in the root step names it."""
    faults = _faults_for(_changed(old, new))
    assert faults, f"replacing {old!r} with {new!r} must be reported"
    assert all(ROOT_STEP in fault for fault in faults), faults


def test_root_step_environment_must_not_clear_the_runner_wrapper() -> None:
    """The runner builds inherit the sccache wrapper from the job environment."""
    faults = _faults_for(root_env='        env:\n          RUSTC_WRAPPER: ""\n')
    assert faults, "clearing RUSTC_WRAPPER in the root step env must be reported"
    assert all(ROOT_STEP in fault for fault in faults), faults


def test_an_assignment_after_the_command_does_not_count() -> None:
    """An unrelated `RUSTC_WRAPPER=` line after the archive runs is not the sudo guard."""
    dropped = _changed("    RUSTC_WRAPPER= \\\n", "")
    assert dropped != _ROOT_SCRIPT, "sudo wrapper assignment must be removed"
    misplaced = dropped.replace(
        "RUSTFLAGS='' PG_EMBED_REQUIRE_LIVE=1 make test-doc\n",
        "RUSTFLAGS='' PG_EMBED_REQUIRE_LIVE=1 make test-doc\nRUSTC_WRAPPER= \\\n",
    )
    faults = wrapper_faults(_workflow(misplaced))
    assert faults, "an assignment outside the sudo env arguments must be reported"
    assert all(ROOT_STEP in fault for fault in faults), faults


@pytest.mark.parametrize(
    ("old", "new"),
    [
        ("--bin pg_worker", "pg_worker --bin"),
        ('--workspace-remap "$PWD"', '"$PWD" --workspace-remap'),
        ("RUSTFLAGS='' PG_EMBED_REQUIRE_LIVE=1", "PG_EMBED_REQUIRE_LIVE=1"),
        ("export CARGO_UNSTABLE_BUILD_DIR_NEW_LAYOUT=false", ""),
        ('"$@"', "'$@'"),
        (
            'run_as_root cargo nextest run \\\n'
            '  --archive-file "$archive_dir/all-features.tar.zst" \\\n'
            '  --workspace-remap "$PWD"',
            "run_as_root cargo build --bin pg_worker --all-features",
        ),
        (
            'run_as_root cargo nextest run \\\n'
            '  --archive-file "$archive_dir/all-features.tar.zst" \\\n'
            '  --workspace-remap "$PWD"',
            "run_as_root make test",
        ),
        (
            "cargo nextest archive --tests --workspace --no-default-features \\\n"
            '  --features dev-worker --archive-file "$archive_dir/dev-worker.tar.zst"\n',
            "",
        ),
        (
            '  --archive-file "$archive_dir/all-features.tar.zst" \\\n'
            '  --workspace-remap "$PWD"\n'
            "run_as_root cargo nextest run \\\n"
            '  --archive-file "$archive_dir/dev-worker.tar.zst" \\',
            '  --archive-file "$archive_dir/dev-worker.tar.zst" \\\n'
            '  --workspace-remap "$PWD"\n'
            "run_as_root cargo nextest run \\\n"
            '  --archive-file "$archive_dir/dev-worker.tar.zst" \\',
        ),
        ("    PG_EMBED_REQUIRE_LIVE=1 \\\n", ""),
        ("    PG_EMBEDDED_WORKER=\"$PG_EMBEDDED_WORKER\" \\\n", ""),
        ("RUSTFLAGS='' PG_EMBED_REQUIRE_LIVE=1 make test-doc\n", "PG_EMBED_REQUIRE_LIVE=1 make test\n"),
        ('chmod 755 "$exe_dir"\n', ""),
        ('chmod 755 "$exe_dir"\n', 'chmod 755 "$exe_dir"\nchmod 755 "$archive_dir"\n'),
        (
            'install -m 755 "$PWD/target/debug/pg_worker"',
            'install -m 644 "$PWD/target/debug/pg_worker"',
        ),
        ("RUSTFLAGS='' PG_EMBED_REQUIRE_LIVE=1 make test-doc\n", ""),
        ("trap 'rm -rf \"$exe_dir\" \"$archive_dir\"' EXIT\n", ""),
        ("trap 'rm -rf \"$exe_dir\" \"$archive_dir\"' EXIT", "trap 'rm -rf \"$exe_dir\"' EXIT"),
        (
            "trap 'rm -rf \"$exe_dir\" \"$archive_dir\"' EXIT",
            "trap 'rm -rf \"$exe_dir\" \"$archive_dir\"' ERR",
        ),
    ],
    ids=[
        "detached-worker-name",
        "detached-workspace",
        "duplicate-doctest-flags",
        "incompatible-build-layout",
        "literal-forwarded-arguments",
        "privileged-build",
        "privileged-plain-test",
        "missing-archive",
        "mispaired-archive",
        "missing-live-root",
        "missing-worker-env",
        "runner-plain-test",
        "inaccessible-executable",
        "private-archive-granted",
        "wrong-install-mode",
        "missing-doctest",
        "missing-cleanup",
        "partial-cleanup",
        "cleanup-not-on-exit",
    ],
)
def test_broken_root_sequence_is_a_fault(old: str, new: str) -> None:
    """Each missing or unsafe piece of the root step is reported against it."""
    faults = _faults_for(_changed(old, new))
    assert faults, f"replacing {old!r} with {new!r} must be reported"
    assert all(ROOT_STEP in fault for fault in faults), faults


def test_the_real_root_step_passes_the_permitted_sequence_judgement() -> None:
    """The live workflow's build, staging and archive order satisfies the judge."""
    text = (REPOSITORY_ROOT / CI).read_text(encoding="utf-8")
    workflow = Workflow.parse(CI, text)
    step = next(step for _, step in workflow.steps() if step.get("name") == ROOT_STEP)
    faults = _faults_for(str(step["run"]), root_env=ROOT_ENV)
    assert not faults, faults


@pytest.mark.parametrize("interruption", ["", "# interrupted"])
def test_continued_command_cannot_be_interrupted(interruption: str) -> None:
    """A blank or comment after a backslash ends the shell command early."""
    text = (REPOSITORY_ROOT / CI).read_text(encoding="utf-8")
    target = '            --workspace-remap "$PWD"'
    changed = _changed(target, f"            {interruption}\n{target}", source=text)
    faults = wrapper_faults(Workflow.parse(CI, changed))
    assert any(ROOT_STEP in fault for fault in faults), faults


@pytest.mark.parametrize("run_index", [0, 1], ids=["before-first", "between-runs"])
def test_doctests_must_follow_both_archive_runs(run_index: int) -> None:
    """Running doctests before either privileged archive finishes is a fault.

    Parameters
    ----------
    run_index : int
        Index of the privileged archive run before which doctests are inserted:
        zero places them before the first run, and one between the runs.
    """
    doctest = "RUSTFLAGS='' PG_EMBED_REQUIRE_LIVE=1 make test-doc\n"
    lines = _changed(doctest, "").splitlines(keepends=True)
    runs = [i for i, line in enumerate(lines) if line.startswith("run_as_root cargo nextest run")]
    assert len(runs) == 2, "the reference must contain both archive runs"
    lines.insert(runs[run_index], doctest)
    before = "".join(lines)
    faults = wrapper_faults(_workflow(before))
    assert any("before both archive runs finish" in fault for fault in faults), faults
    assert all(ROOT_STEP in fault for fault in faults), faults


@given(
    boundary=st.integers(min_value=1, max_value=len(_ROOT_SCRIPT.splitlines()) - 1),
    padding=st.integers(min_value=0, max_value=12),
    inserted=st.sampled_from(["", "# standalone comment"]),
)
def test_shell_layout_preserves_only_complete_commands(
    boundary: int, padding: int, inserted: str
) -> None:
    """Whitespace and comments are harmless only between complete commands.

    Parameters
    ----------
    boundary : int
        One-based insertion point between lines in the reference root script.
    padding : int
        Number of leading spaces added to the inserted line.
    inserted : str
        Empty text or a standalone comment inserted at the boundary.
    """
    lines = _ROOT_SCRIPT.splitlines()
    continued = lines[boundary - 1].endswith("\\")
    lines.insert(boundary, " " * padding + inserted)
    faults = root_faults({"run": "\n".join(lines)})
    assert bool(faults) == continued, (boundary, faults)


@given(order=st.permutations(["build", "archive", "run", "doctest"]))
def test_only_the_original_privilege_sequence_is_permitted(order: list[str]) -> None:
    """Any permutation of build, archive, execution and doctest must preserve order.

    Parameters
    ----------
    order : list[str]
        Permutation of the four workflow stages: build, archive, run and
        doctest.
    """
    markers = ["cargo build", "cargo nextest archive", "run_as_root cargo", "RUSTFLAGS="]
    offsets = [_ROOT_SCRIPT.index(marker) for marker in markers] + [len(_ROOT_SCRIPT)]
    stages = ["build", "archive", "run", "doctest"]
    blocks = {
        stage: _ROOT_SCRIPT[offsets[i] : offsets[i + 1]] for i, stage in enumerate(stages)
    }
    script = _ROOT_SCRIPT[:offsets[0]] + "".join(blocks[stage] for stage in order)
    assert bool(root_faults({"run": script})) == (list(order) != stages), order


@given(
    line_index=st.integers(min_value=0, max_value=len(_ROOT_SCRIPT.splitlines()) - 1),
    indent=st.text(alphabet=" \t", max_size=16),
)
def test_command_reindentation_preserves_the_sequence(line_index: int, indent: str) -> None:
    """Changing leading whitespace on an existing line preserves the judgement.

    Parameters
    ----------
    line_index : int
        Zero-based index of the reference script line to reindent.
    indent : str
        Replacement leading spaces or tabs for that line.
    """
    lines = _ROOT_SCRIPT.splitlines()
    lines[line_index] = indent + lines[line_index].lstrip()
    faults = root_faults({"run": "\n".join(lines)})
    assert not faults, (line_index, faults)


@pytest.mark.parametrize(
    ("old", "new"),
    [
        ("--bin pg_worker --all-features", "--all-features --bin pg_worker"),
        ("chmod 755", "chmod 0755"),
        ("--all-targets --all-features", "--all-features --all-targets"),
        ("install -m 755", "install -m 0755"),
        ("cargo build", "cargo   build"),
    ],
)
def test_equivalent_invocations_are_accepted(old: str, new: str) -> None:
    """Mode spelling and argument spacing do not change the invocation.

    Parameters
    ----------
    old : str
        Existing invocation fragment to replace in the root script.
    new : str
        Equivalent invocation fragment substituted for ``old``.
    """
    faults = _faults_for(_changed(old, new))
    assert not faults, faults
