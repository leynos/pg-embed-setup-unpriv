"""Hold the release workflows to the boundaries that make publishing safe.

An upload to crates.io cannot be undone, and a release runs rarely enough that
drift would be found by the release it breaks. These contracts pin who can start
a publication, which job holds a credential and for how long, what must succeed
before each irreversible step, and the commands the steps reach.

Adapted from `tests/workflow_contracts/release_workflow_test.py` in
`leynos/wireframe`. `test_release_workflow_contract.py` holds the binary
archive half of the same workflow.
"""

from __future__ import annotations

import re

import pytest
from release_workflows import (
    DRY_RUN,
    PACKAGE,
    RELEASE,
    RELEASE_WORKFLOWS,
    ancestors,
    job,
    jobs,
    make_dry_run,
    needs,
    position,
    workflow,
    workflow_text,
)

#: An action named by owner, path and a full commit.
PINNED_ACTION = re.compile(r"[\w.-]+/[\w./-]+@[0-9a-f]{40}")

#: The jobs that create, fill, read or publish the draft GitHub release. A
#: draft is invisible to a read-scoped token, so even the audit needs write.
DRAFT_RELEASE_JOBS = (
    "create-release",
    "build-assets",
    "audit-draft-assets",
    "publish-release",
)

#: Everything that can be undone, which must finish before the upload.
REVERSIBLE_JOBS = {
    "package",
    "require-main",
    "create-release",
    "build-assets",
    "audit-draft-assets",
}


def test_only_a_version_tag_starts_a_release() -> None:
    """No caller, schedule, or dispatch can reach the publishing job."""
    assert workflow(RELEASE).triggers == {"push": {"tags": ["v*"]}}


def test_a_release_is_never_cancelled() -> None:
    """A second run of a tag waits rather than abandoning a publication."""
    concurrency = workflow(RELEASE).document["concurrency"]
    assert concurrency["cancel-in-progress"] is False
    assert "github.ref" in concurrency["group"]


@pytest.mark.parametrize("name", RELEASE_WORKFLOWS)
def test_every_job_states_its_permissions(name: str) -> None:
    """The default token grant is denied, and each job names what it needs."""
    assert workflow(name).document["permissions"] == {}
    unstated = [job_id for job_id, body in jobs(name).items() if "permissions" not in body]
    assert not unstated, f"{name}: {unstated} state no permissions"


def test_one_job_holds_each_write_authority() -> None:
    """Only publication may use OIDC, and only the draft-release jobs may write."""
    granted = {
        (name, job_id): {
            scope for scope, access in body["permissions"].items() if access == "write"
        }
        for name in RELEASE_WORKFLOWS
        for job_id, body in jobs(name).items()
    }
    writers = {key: scopes for key, scopes in granted.items() if scopes}
    assert writers == {
        (RELEASE, "publish-crates-io"): {"id-token"},
        **{(RELEASE, job_id): {"contents"} for job_id in DRAFT_RELEASE_JOBS},
    }


def test_the_rehearsal_reaches_only_the_packaging_workflow() -> None:
    """PR and manual rehearsals use the same job with no secrets, inputs or tag."""
    assert workflow(DRY_RUN).triggers == {
        "pull_request": None,
        "workflow_dispatch": None,
    }, "the rehearsal must expose exactly pull_request and workflow_dispatch"
    (body,) = jobs(DRY_RUN).values()
    assert body == {
        "permissions": {"contents": "read"},
        "uses": f"./.github/workflows/{PACKAGE}",
    }


def test_the_reusable_workflow_cannot_publish() -> None:
    """Nothing a caller can reach holds a credential or uploads a crate."""
    assert set(workflow(PACKAGE).triggers) == {"workflow_call"}
    text = workflow_text(PACKAGE)
    for forbidden in ("secrets.", "crates-io-auth-action", "publish-crates", "id-token"):
        assert forbidden not in text, f"{PACKAGE} must not mention {forbidden}"


@pytest.mark.parametrize("name", RELEASE_WORKFLOWS)
def test_every_action_is_pinned_to_a_commit(name: str) -> None:
    """A moved tag cannot change what a release runs.

    An action in this repository (`./...`) is pinned by the commit that is
    checked out, so it needs no reference of its own.
    """
    uses = [step["uses"] for _, step in workflow(name).steps() if "uses" in step]
    unpinned = [
        action
        for action in uses
        if not action.startswith("./") and not PINNED_ACTION.fullmatch(action)
    ]
    assert not unpinned, f"{name} uses unpinned actions: {unpinned}"


@pytest.mark.parametrize("name", RELEASE_WORKFLOWS)
def test_no_long_lived_secret_is_used(name: str) -> None:
    """The only registry credential is the exchanged one.

    The run's own token is read as `github.token`, so any `secrets.` reference
    is a stored secret, and none belongs here.
    """
    assert "secrets." not in workflow_text(name)


@pytest.mark.parametrize("name", [RELEASE, PACKAGE])
def test_every_checkout_takes_the_commit_the_run_started_with(name: str) -> None:
    """Moving a branch or tag cannot change the commit a run packages."""
    checkouts = [
        (job_id, step)
        for job_id, step in workflow(name).steps()
        if step.get("uses", "").startswith("actions/checkout@")
    ]
    assert checkouts, "the release workflow checks nothing out"
    for job_id, step in checkouts:
        assert step["with"]["ref"] == "${{ github.sha }}", f"{job_id} checks out another ref"
        assert step["with"]["persist-credentials"] is False, (
            f"{job_id} leaves its token in the checkout"
        )


def test_the_publishing_job_is_gated_and_declared_here() -> None:
    """crates.io trusts this file and this environment, so both are fixed."""
    body = job(RELEASE, "publish-crates-io")
    assert "uses" not in body, "a reusable workflow would present its own file name"
    assert body["environment"] == "crates-io"
    assert needs(body) == ["package", "require-main", "audit-draft-assets"]
    assert body["if"] == "needs.package.outputs.action == 'publish'"


def test_every_reversible_job_precedes_the_upload() -> None:
    """Nothing that can still fail harmlessly is left until after the upload."""
    assert ancestors(RELEASE, "publish-crates-io") >= REVERSIBLE_JOBS
    for reversible in REVERSIBLE_JOBS:
        assert "publish-crates-io" not in ancestors(RELEASE, reversible)


def test_every_later_job_requires_a_commit_on_main() -> None:
    """The ancestry check runs unconditionally, before anything is built.

    It sits in its own job because publication is skipped when the crate is
    already on crates.io, and verification would then announce an off-main
    commit that was published by hand.
    """
    body = job(RELEASE, "require-main")
    assert "if" not in body and "needs" not in body
    assert body["permissions"] == {"contents": "read"}
    assert body["steps"][0]["with"]["fetch-depth"] == 0
    command = body["steps"][position(body, "git merge-base --is-ancestor")]["run"]
    assert command == 'git merge-base --is-ancestor "$GITHUB_SHA" origin/main'
    for dependent in ("create-release", "publish-crates-io", "verify-crates-io"):
        assert "require-main" in needs(job(RELEASE, dependent))
    for later in set(jobs(RELEASE)) - {"prepare", "package", "require-main"}:
        assert "require-main" in ancestors(RELEASE, later), f"{later} can run off main"


def test_the_credential_exists_only_around_the_upload() -> None:
    """Every check and download precedes the exchange; only the upload follows."""
    body = job(RELEASE, "publish-crates-io")
    ordered = [
        position(body, fragment)
        for fragment in (
            "release_workspace_cli.py check",
            "release_workspace_cli.py digests",
            "make install-lading",
            "crates-io-auth-action",
            "make publish-crates",
        )
    ]
    assert ordered == sorted(ordered)
    assert ordered[-1] == len(body["steps"]) - 1, "nothing may run after the upload"
    assert ordered[-1] == ordered[-2] + 1, "nothing may run between the two"
    holders = [step for step in body["steps"] if "CARGO_REGISTRY_TOKEN" in step.get("env", {})]
    assert holders == [body["steps"][-1]], "only the upload may see the token"
    assert "CARGO_REGISTRY_TOKEN" not in body.get("env", {})


def test_the_publishing_job_reproduces_the_candidate_it_was_given() -> None:
    """The check repackages here and compares with this run's commit and tag."""
    body = job(RELEASE, "publish-crates-io")
    command = body["steps"][position(body, "release_workspace_cli.py check")]["run"]
    assert command.index("make package-crates") < command.index("release_workspace_cli")
    for argument in ('--commit "$GITHUB_SHA"', '--tag "$GITHUB_REF_NAME"'):
        assert argument in command
    assert command.startswith("set -euo pipefail")


def test_the_candidate_stays_outside_the_checkout() -> None:
    """An untracked file in the checkout would become part of the package.

    Every job reads and writes the candidate under the runner's temporary
    directory. The one exception is the upload, which takes a copy staged in
    the Git-ignored `target` directory once packaging has finished: CV-005
    refuses an upload path it cannot prove free of the coverage report, and
    an expression is unprovable.
    """
    paths = [
        step["with"]["path"]
        for name in (RELEASE, PACKAGE)
        for _, step in workflow(name).steps()
        if step.get("with", {}).get("name") == "release-candidate"
    ]
    downloads = "${{ runner.temp }}/release-candidate"
    assert sorted(paths) == [downloads] * 3 + ["target/release-candidate"]
    packaging = job(PACKAGE, "package")
    assert position(packaging, "make package-crates") < position(packaging, "cp -R")
    assert position(packaging, "check-rehearsal") < position(packaging, "cp -R")


def test_verification_follows_publication_or_a_completed_one() -> None:
    """A failed or unexpected skip of the publisher stops the release."""
    body = job(RELEASE, "verify-crates-io")
    assert needs(body) == [
        "package",
        "require-main",
        "audit-draft-assets",
        "publish-crates-io",
    ]
    assert " ".join(body["if"].split()) == (
        "!cancelled() && needs.package.result == 'success' && "
        "needs.require-main.result == 'success' && "
        "needs.audit-draft-assets.result == 'success' && "
        "(needs.publish-crates-io.result == 'success' || "
        "(needs.publish-crates-io.result == 'skipped' && "
        "needs.package.outputs.action == 'skip'))"
    )
    position(body, "release_workspace_cli.py verify")
    position(body, "scripts/release/consumer-smoke.sh")


def test_the_announcement_comes_last() -> None:
    """The GitHub release becomes public only once crates.io is verified."""
    body = job(RELEASE, "publish-release")
    assert needs(body) == ["prepare", "verify-crates-io"]
    assert "needs.verify-crates-io.result == 'success'" in body["if"]
    command = body["steps"][position(body, "scripts/release/github-release.sh")]["run"]
    assert command == (
        'scripts/release/github-release.sh "$TAG" "$RUNNER_TEMP/release-candidate"'
    )
    undrafting = [
        job_id
        for job_id, step in workflow(RELEASE).steps()
        if "--draft=false" in step.get("run", "") or "github-release.sh" in step.get("run", "")
    ]
    assert undrafting == ["publish-release"], "one step alone makes the release public"
    audit = job(RELEASE, "verify-published-assets")
    assert needs(audit) == ["prepare", "publish-release"]
    assert "needs.publish-release.result == 'success'" in audit["if"]


def test_the_packaging_workflow_surveys_before_it_rehearses() -> None:
    """lading rehearses exactly when crates.io lacks the version."""
    body = job(PACKAGE, "package")
    ordered = [
        position(body, fragment)
        for fragment in (
            "make package-crates",
            "release_workspace_cli.py record",
            "release_workspace_cli.py survey",
            "make publish-check",
            "actions/upload-artifact",
        )
    ]
    assert ordered == sorted(ordered)
    rehearsal = body["steps"][ordered[3]]
    assert rehearsal["if"] == "steps.survey.outputs.action == 'publish'"
    assert rehearsal["env"] == {"LADING_SKIP_PREFLIGHT": "true"}
    assert not any(step.get("continue-on-error") for step in body["steps"])


def test_a_tag_is_compared_with_the_manifest() -> None:
    """The version check runs before packaging, for releases and rehearsals."""
    body = job(PACKAGE, "package")
    check = body["steps"][position(body, "ensure-cargo-version")]
    assert position(body, "ensure-cargo-version") < position(body, "make package-crates")
    assert "if" not in check
    assert check["with"] == {
        "manifests": "Cargo.toml",
        "check-tag": "${{ inputs.release-tag != '' }}",
    }
    assert job(RELEASE, "package")["with"] == {"release-tag": "${{ github.ref_name }}"}


def test_the_upload_runs_the_installed_tool_live() -> None:
    """The target publishes from a clean tree, installs nothing, and checks bytes."""
    result = make_dry_run("publish-crates", "EXPECTED_DIGESTS=/candidate/digests")
    assert result.returncode == 0, result.stderr
    for argument in (
        "--no-sync",
        "--live",
        "--forbid-dirty",
        "--skip-preflight",
        '--expect-digests "/candidate/digests"',
    ):
        assert argument in result.stdout


def test_an_upload_without_the_candidate_digests_is_refused() -> None:
    """`publish-crates` stops before lading starts when no digests are given."""
    result = make_dry_run("publish-crates")
    assert result.returncode != 0
    assert "EXPECTED_DIGESTS" in result.stderr
    assert "lading" not in result.stdout


def test_lading_checks_the_bytes_the_candidate_fixed() -> None:
    """Both lading runs receive digests written from the checked record.

    The publishing job writes them after its check and before the token
    exists, and the upload reads that same file. The rehearsal writes them
    from the record it has just made.
    """
    digests = '--output "$RUNNER_TEMP/expected-digests"'
    passed = 'EXPECTED_DIGESTS="$RUNNER_TEMP/expected-digests"'
    publisher = job(RELEASE, "publish-crates-io")
    writer = publisher["steps"][position(publisher, "release_workspace_cli.py digests")]
    assert '--candidate "$RUNNER_TEMP/release-candidate/candidate.json"' in writer["run"]
    assert digests in writer["run"]
    upload = publisher["steps"][position(publisher, "make publish-crates")]
    assert upload["run"] == f"make publish-crates {passed}"
    rehearsal = job(PACKAGE, "package")
    command = rehearsal["steps"][position(rehearsal, "make publish-check")]["run"]
    assert command.index("release_workspace_cli.py digests") < command.index(passed)
    assert digests in command
