"""Contract for the dedicated Loom workflow.

Loom model checking has its own lane: a pull request runs the small profile,
the daily schedule runs the larger one, and a manual dispatch chooses. These
tests read `.github/workflows/loom.yml` as GitHub does and hold every trigger,
cache, step and exclusion in place, so a change that quietly folds Loom back
into the build lane or drops the report fails here.
"""

from __future__ import annotations

import tomllib
import typing as typ
from pathlib import Path

import pytest

from workflow_reader import Workflow, load_workflows

REPO_ROOT = Path(__file__).resolve().parents[2]
LOOM_PATH = REPO_ROOT / ".github" / "workflows" / "loom.yml"
CI_PATH = REPO_ROOT / ".github" / "workflows" / "ci.yml"
MANIFEST = REPO_ROOT / ".config" / "loom-models.toml"

CHECKOUT = "actions/checkout@"
CACHE = "actions/cache@"
SETUP_RUST = "leynos/shared-actions/.github/actions/setup-rust@"
SETUP_UV = "astral-sh/setup-uv@"
UPLOAD = "actions/upload-artifact@"

#: The step that decides whether the lane explores, and the condition that
#: every step paying for exploration carries.
GATE_ID = "gate"
GATE_SCRIPT = "python3 scripts/loom_schedule_gate.py"
EXPLORE_CONDITION = "${{ steps.gate.outputs.explore == 'true' }}"

#: The steps the gate may skip -- everything that restores a cache, installs a
#: toolchain or compiles and runs the models.
COSTING_STEP_NAMES = (
    "Cache Cargo registry and target",
    "Cache rustup toolchains",
    "Setup Rust",
    "Setup uv",
    "Run Loom models",
)


def loom() -> Workflow:
    """Return the parsed Loom workflow."""
    return Workflow.parse(LOOM_PATH.name, LOOM_PATH.read_text(encoding="utf-8"))


def steps_using(workflow: Workflow, prefix: str) -> list[dict[str, typ.Any]]:
    """Return the steps that use an action whose reference starts with `prefix`."""
    return [
        step
        for _, step in workflow.steps()
        if str(step.get("uses", "")).startswith(prefix)
    ]


def step_named(workflow: Workflow, name: str) -> dict[str, typ.Any]:
    """Return the step with `name`."""
    for _, step in workflow.steps():
        if step.get("name") == name:
            return step
    raise AssertionError(f"no step named {name!r}")


def test_the_workflow_answers_pull_requests_the_schedule_and_dispatch() -> None:
    """All three triggers are present, with the documented schedule and input."""
    triggers = loom().triggers

    assert triggers["pull_request"]["types"] == ["opened", "synchronize", "reopened"], (
        "a pull request must run the lane on open and on every push"
    )
    assert triggers["schedule"] == [{"cron": "45 17 * * *"}], (
        "the daily run must keep its documented schedule"
    )
    profile = triggers["workflow_dispatch"]["inputs"]["profile"]
    assert profile["type"] == "choice", "a manual dispatch must choose a profile"
    assert profile["options"] == ["pr", "scheduled"], (
        "a manual dispatch must offer exactly the two profiles"
    )
    assert profile["default"] == "scheduled", (
        "a manual dispatch must default to the scheduled profile"
    )


def test_the_workflow_reads_contents_and_actions_only() -> None:
    """The lane needs read access, and the gate needs Actions history.

    `contents` is what checkout reads; `actions: read` is what the schedule
    gate lists this workflow's own runs and jobs with. Nothing writes, so a
    write scope is a failure here.
    """
    permissions = loom().document["permissions"]

    assert permissions == {"contents": "read", "actions": "read"}, (
        "the lane must request exactly the read scopes it uses"
    )
    assert "write" not in permissions.values(), (
        "the lane must not request write access"
    )


def test_concurrency_cancels_only_pull_requests() -> None:
    """A newer pull request supersedes its own run; a scheduled run is kept."""
    concurrency = loom().document["concurrency"]

    assert concurrency["group"] == (
        "${{ github.workflow }}-${{ github.event_name }}-${{ github.ref }}"
    ), "the group must separate events and refs so a schedule is never shared"
    assert concurrency["cancel-in-progress"] == (
        "${{ github.event_name == 'pull_request' }}"
    ), "only a pull request may cancel its own superseded run"


def test_one_literal_hosted_job_with_a_ceiling_above_its_step() -> None:
    """The job needs no matrix or placement expression, and outlives its step."""
    jobs = loom().jobs()

    assert len(jobs) == 1, "the lane must stay a single job"
    _, job = jobs[0]
    assert "needs" not in job, "the lane must not depend on another job"
    assert job["runs-on"] == "ubuntu-latest", (
        "the lane must prefer the hosted default host"
    )
    run = step_named(loom(), "Run Loom models")
    assert job["timeout-minutes"] > run["timeout-minutes"], (
        "the job must outlive its run step so the upload still happens"
    )


@pytest.mark.parametrize("profile", ["pr", "scheduled"])
def test_each_run_budget_sits_below_the_run_step_ceiling(profile: str) -> None:
    """The runner must write its summary before the step is cancelled."""
    document = tomllib.loads(MANIFEST.read_text(encoding="utf-8"))
    ceiling = step_named(loom(), "Run Loom models")["timeout-minutes"] * 60

    budget = document["profiles"][profile]["run_budget_seconds"]

    assert budget < ceiling, (
        f"the {profile} run budget must sit below the step ceiling, "
        "or the summary would never be written"
    )


def test_the_steps_run_in_the_documented_order() -> None:
    """Checkout, the gate, caches, toolchains, then the run.

    The gate must sit after checkout -- it reads the event commit the checkout
    landed on -- and before every step it can skip. That ordering is the whole
    point of the gate, so it is asserted here rather than left to review.
    """
    steps = [step for _, step in loom().steps()]

    def position(predicate: typ.Callable[[dict[str, typ.Any]], bool]) -> int:
        """Return the index of the first step matching `predicate`."""
        return next(index for index, step in enumerate(steps) if predicate(step))

    positions = [
        position(lambda step: str(step.get("uses", "")).startswith(CHECKOUT)),
        position(lambda step: step.get("id") == GATE_ID),
        position(lambda step: "target" in str(step.get("with", {}).get("path", ""))),
        position(lambda step: "rustup" in str(step.get("with", {}).get("path", ""))),
        position(lambda step: str(step.get("uses", "")).startswith(SETUP_RUST)),
        position(lambda step: str(step.get("uses", "")).startswith(SETUP_UV)),
        position(lambda step: step.get("name") == "Run Loom models"),
    ]
    assert positions == sorted(positions), (
        "checkout, the gate, caches, toolchains and the run must keep their order"
    )


def test_checkout_keeps_no_credentials() -> None:
    """The lane never pushes, so the token is not persisted."""
    checkout = steps_using(loom(), CHECKOUT)

    assert len(checkout) == 1, "the lane must check out exactly once"
    assert checkout[0]["with"]["persist-credentials"] is False, (
        "the checkout must not persist the token"
    )


def test_the_cargo_cache_covers_registry_git_and_target() -> None:
    """The compile cache is keyed on the lockfile, not the runtime profile."""
    caches = steps_using(loom(), CACHE)
    cargo = next(step for step in caches if "target" in step["with"]["path"])

    assert "~/.cargo/registry" in cargo["with"]["path"], (
        "the cache must cover the registry"
    )
    assert "~/.cargo/git" in cargo["with"]["path"], "the cache must cover Git sources"
    assert "hashFiles('Cargo.lock'" in cargo["with"]["key"], (
        "the cache key must follow the lockfile"
    )
    assert "LOOM_PROFILE" not in cargo["with"]["key"], (
        "both profiles must share one compile cache"
    )


def test_the_cargo_cache_excludes_the_report() -> None:
    """A cached report would be uploaded beside a later failing run."""
    caches = steps_using(loom(), CACHE)
    cargo = next(step for step in caches if "target" in step["with"]["path"])

    assert "!target/loom-report" in cargo["with"]["path"], (
        "the report must not be restored from the compile cache"
    )


def test_the_rustup_cache_is_separate_and_keyed_on_the_toolchain() -> None:
    """A toolchain change invalidates only the toolchain cache."""
    caches = steps_using(loom(), CACHE)
    rustup = next(step for step in caches if "rustup" in step["with"]["path"])

    assert rustup["with"]["path"] == "~/.rustup/toolchains", (
        "the toolchain cache must not share the cargo cache's path"
    )
    assert "hashFiles('rust-toolchain.toml')" in rustup["with"]["key"], (
        "the toolchain cache key must follow the toolchain file"
    )


def test_setup_rust_installs_mold_and_setup_uv_follows() -> None:
    """The Linux linker is installed, and uv is available for the runner."""
    rust = steps_using(loom(), SETUP_RUST)

    assert len(rust) == 1, "the lane must set up Rust exactly once"
    assert rust[0]["with"]["install-mold"] == "true", (
        "the Linux link step must install mold"
    )
    assert len(steps_using(loom(), SETUP_UV)) == 1, (
        "the lane must set up uv exactly once for the runner"
    )


def test_the_profile_variable_maps_each_event_to_its_profile() -> None:
    """Pull requests run `pr`, the schedule runs `scheduled`, dispatch uses its input."""
    _, job = loom().jobs()[0]
    expression = " ".join(str(job["env"]["LOOM_PROFILE"]).split())

    assert expression == (
        "${{ github.event_name == 'pull_request' && 'pr' "
        "|| github.event_name == 'schedule' && 'scheduled' "
        "|| inputs.profile }}"
    ), "each event must select its documented profile"


def test_the_run_step_selects_the_profile_and_clears_the_wrapper() -> None:
    """The profile reaches the runner, and no local admission wrapper is used."""
    run = step_named(loom(), "Run Loom models")

    assert run["env"]["RUSTC_WRAPPER"] == "", (
        "the hosted runner must not use a local admission wrapper"
    )
    assert run["run"] == 'make test-loom LOOM_PROFILE="$LOOM_PROFILE"', (
        "the step must run the Makefile target with the mapped profile"
    )


def test_the_report_is_uploaded_even_after_a_failure() -> None:
    """A failed exploration still leaves its logs and summary."""
    uploads = steps_using(loom(), UPLOAD)

    assert len(uploads) == 1, "the lane must upload its report exactly once"
    assert uploads[0]["if"] == "always()", (
        "a failed run must still upload its report"
    )
    assert uploads[0]["with"]["path"] == "target/loom-report", (
        "the upload must point at the runner's report directory"
    )


@pytest.mark.parametrize(
    "excluded",
    [
        "nextest",
        "coverage",
        "postgres",
        "merman",
        "whitaker",
        "spelling",
        "markdownlint",
        "matrix",
    ],
)
def test_the_lane_carries_none_of_the_build_lane_concerns(excluded: str) -> None:
    """Loom is independent: no test runner, coverage, database or docs checks."""
    # The parsed jobs, not the file text: a comment may name a concern.
    structure = str(loom().jobs()).lower()

    assert excluded not in structure, (
        f"the Loom lane must not take on the {excluded} concern"
    )


def test_the_build_lane_no_longer_runs_loom() -> None:
    """The dedicated workflow is the only place Loom runs."""
    ci = Workflow.parse(CI_PATH.name, CI_PATH.read_text(encoding="utf-8"))

    assert all("loom" not in str(step).lower() for _, step in ci.steps()), (
        "the build lane must leave Loom to the dedicated workflow"
    )


def test_the_workflow_is_discovered_with_the_others() -> None:
    """The reader sees the file, so the other contracts judge it too."""
    paths = {workflow.path for workflow in load_workflows(REPO_ROOT)}

    assert ".github/workflows/loom.yml" in paths, (
        "the workflow reader must discover the Loom lane"
    )


def test_the_schedule_gate_runs_after_checkout_and_before_any_cost() -> None:
    """The gate is the first thing that can decide to skip, and it sees the SHA.

    Checkout is what lands on the event commit, so the gate must follow it. It
    must precede every cache, toolchain and model step, because those are the
    work a skip exists to avoid. The step is identified by its `id`, which is
    the anchor the conditions below hang from.
    """
    steps = [step for _, step in loom().steps()]
    gate = next(step for step in steps if step.get("id") == GATE_ID)
    checkout = next(
        step for step in steps if str(step.get("uses", "")).startswith(CHECKOUT)
    )

    assert steps.index(checkout) < steps.index(gate), (
        "the gate must read the event commit, so checkout must run first"
    )
    for name in COSTING_STEP_NAMES:
        position = next(
            index for index, step in enumerate(steps) if step.get("name") == name
        )
        assert position > steps.index(gate), (
            f"{name} pays for exploration and must not run before the gate"
        )


def test_the_gate_runs_the_script_with_the_event_identity() -> None:
    """The gate names the event SHA, the API and the repository; no moving branch.

    `github.sha` is the commit the run checked out. Looking the branch up
    again would race a push that advances `main`, and the skip could then name
    a commit this run never built.
    """
    gate = step_named(loom(), "Decide whether the schedule has work to do")
    run = " ".join(str(gate["run"]).split())

    assert GATE_SCRIPT in run, "the gate must run the schedule gate script"
    for flag, value in (
        ("--event", '"$GITHUB_EVENT_NAME"'),
        ("--api", '"$GITHUB_API_URL"'),
        ("--repository", '"$GITHUB_REPOSITORY"'),
        ("--sha", '"$GITHUB_SHA"'),
        ("--output", '"$GITHUB_OUTPUT"'),
        ("--summary", '"$GITHUB_STEP_SUMMARY"'),
        ("--report-dir", "target/loom-report"),
    ):
        assert f"{flag} {value}" in run, f"the gate must pass {flag} {value}"
    assert "github.head_ref" not in run and "origin/main" not in run, (
        "the gate must use the event SHA, never a fresh lookup of a branch"
    )
    assert gate["env"]["GITHUB_TOKEN"] == "${{ github.token }}", (
        "the gate reads history with the workflow's own read-only token"
    )


@pytest.mark.parametrize("name", COSTING_STEP_NAMES)
def test_every_costing_step_is_conditioned_on_the_gate(name: str) -> None:
    """A step that pays for exploration must not run when the gate skips.

    This is the acceptance the issue asks for: the no-op avoids caches,
    toolchain setup and model compilation, so every such step carries the
    gate's condition rather than running unconditionally.
    """
    step = step_named(loom(), name)

    assert step.get("if") == EXPLORE_CONDITION, (
        f"{name} must run only when the gate found work to do"
    )


def test_the_report_is_still_uploaded_when_the_gate_skips() -> None:
    """A skip still leaves the gate's verdict in the uploaded artefact.

    The upload keeps its unconditional `always()`: a skipped run wrote its
    verdict into the report directory, and dropping the upload would lose the
    only record a no-op produces.
    """
    upload = steps_using(loom(), UPLOAD)
    gate = step_named(loom(), "Decide whether the schedule has work to do")

    assert upload[0]["if"] == "always()", (
        "the skip's artefact must still be uploaded"
    )
    assert "--report-dir target/loom-report" in " ".join(str(gate["run"]).split()), (
        "the gate must write into the directory the upload reads"
    )