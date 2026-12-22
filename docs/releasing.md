# Releasing the crate

This guide describes how a release is prepared, checked, and published. One
version tag publishes two things:

- the `pgtestkit` crate, to [crates.io](https://crates.io/); and
- a GitHub release that carries the `cargo binstall` archives of the
  `pgtestkit` and `pg_worker` binaries, and the crate archive.

After the [first manual upload](#the-first-release-of-a-new-crate-name), the
workflow uses [Trusted Publishing](https://crates.io/docs/trusted-publishing)
without a stored registry token. The final release under the former name is
published manually from its own branch outside this workflow.

[ADR 007](adrs/adr-0007-publish-through-trusted-publishing.md) records why the
process has this shape.

## Release refs for v0.9.0

Only the reviewed `pgtestkit` landing commit on `main` is eligible for
`v0.9.0`. That tag starts the publishing workflow. Check the first-release
procedure below before creating it. The repository name used for the trusted
publisher must match the repository running the workflow.

Derive the final `pg-embed-setup-unpriv` 0.9.0 companion from that same source.
Its library and setup executable are both `pg_embedded_setup_unpriv`. Qualify
the companion by commit and keep it outside the tag workflow. Its registry
upload is a separate manual operation. Each binary archive needs the
`pg_worker` built alongside its setup executable. Later releases use only
`pgtestkit`.

On each clean release commit, run `cargo publish --dry-run --locked` and check
the package name, library, executables and guides inside the resulting crate.
Run `make release-archive TARGET=x86_64-unknown-linux-gnu` on Linux and verify
the versioned archive and checksum before using its worker for the smoke test.

### Compare the upload with the workflow archive

For each name, run the **Release dry run** workflow on a branch pointing at the
exact release commit. The pull request run packages GitHub’s temporary merge
commit, whose SHA changes the crate bytes. A manual run uses the selected
branch’s commit and calls only the read-only packaging workflow.

1. Run `gh workflow run release-dry-run.yml --ref <branch>`. Check that the
   run’s head SHA equals the intended release SHA. If the branch moved, select
   a branch still pointing at the intended commit and run again.
2. Download the successful run’s `release-candidate` artefact outside the
   checkout. Check the commit in `candidate.json` and the crate’s
   `.cargo_vcs_info.json`, along with the package name and version.
3. On the same commit, use the pinned toolchain to run `make package-crates`
   in a clean Linux clone. Compare the SHA-256 digest of the local
   `target/package/<name>-0.9.0.crate` with both the downloaded crate and the
   digest in `candidate.json`. Stop before uploading if any differ. Keep the
   run URL and digest with the release receipts.

## Tooling

[lading](https://github.com/leynos/lading) packages and publishes the crate.
Until the next lading beta, `tools/lading/pyproject.toml` pins the lading
commit that provides `publish --expect-digests`. The lockfile records that
commit and the hashes of its registry dependencies. To move the pin, edit
`pyproject.toml`, run `uv lock --project tools/lading`, and commit both files.
lading needs [uv](https://docs.astral.sh/uv/), which supplies Python 3.14.

`lading.toml` names the crate in `publish.order`, and
`scripts/tests/test_lading_config_contract.py` holds that name to the package
`Cargo.toml` declares. It sets `publish.stage_exclude = []` to retain `.git`
while staging. Cargo uses Git to select package files and record the source
commit, so the standalone package and lading's staged package use the same
inputs. A local digest rehearsal needs a standalone clone with a `.git`
directory.

## Preparing a release

1. Set the version:

   ```bash
   uv run --python 3.14 --project tools/lading --locked \
     lading bump 0.10.0 --workspace-root .
   ```

   lading rewrites `[package] version` in `Cargo.toml` and refreshes the
   package's own entry in `Cargo.lock`. It changes no documentation.

2. Update `CHANGELOG.md`, the migration guide, and any documentation that names
   the release.
3. Run `make all`.
4. Review and commit these changes. Cargo refuses to package a tree with
   uncommitted changes, and the package records the commit it came from.
5. Run `make package-crates` and `make publish-check`.
6. Merge the change to `main`.

## Finding removed public items

A migration guide must list every public item the release removes or changes.
Compare the public APIs of the previous release and the candidate; reading the
diff of the source misses items. Items marked `#[doc(hidden)]`, such as those in
`test_support`, are still public and consumers use them, so include them.

1. Check out both revisions with `git donkey`.
2. In each checkout, write the rustdoc JSON with hidden items:

   ```bash
   cargo rustdoc --lib --all-features --locked -- \
     -Z unstable-options --output-format json --document-hidden-items
   ```

3. Turn each file into a list of items with
   [`cargo public-api`](https://github.com/cargo-public-api/cargo-public-api),
   and print the lines present only in the old list:

   ```bash
   cargo public-api -ss --rustdoc-json <old>.json | LC_ALL=C sort -u > old.txt
   cargo public-api -ss --rustdoc-json <new>.json | LC_ALL=C sort -u > new.txt
   LC_ALL=C comm -23 old.txt new.txt
   ```

   When the crate was renamed between the two, rewrite the old crate path in
   `old.txt` before comparing.

4. Document every remaining line, with its replacement, in the change log and
   the migration guide. A line is also printed when a signature changed.

For 0.8.0 against 0.9.0 (nightly-2026-12-02, `cargo public-api` 0.53.0), the
removed items were `ScopedEnv`, `test_support::scoped_env`,
`test_support::ensure_worker_env`, `ClusterGuard::with_worker_guard` and
`TestCluster::with_worker_guard`.

## Publishing

Push an annotated tag for the release merge commit. Its name is `v` followed by
the version, and the commit must be on `main`. Tag that commit by its SHA, not
`origin/main`: if anything has merged since, `origin/main` names a later
commit, and the workflow would publish its unreviewed content under the release
version. Read the SHA from the merged pull request, and confirm that it is on
`main` before tagging it:

```bash
git fetch origin main
release_sha=$(gh pr view <release-pr> --json mergeCommit --jq .mergeCommit.oid)
git merge-base --is-ancestor "$release_sha" origin/main &&
  git tag -a v0.10.0 -m "v0.10.0" "$release_sha" &&
  git push origin v0.10.0
```

`git merge-base --is-ancestor` exits non-zero when the commit is not on `main`,
and the `&&` chain then stops before the tag exists, so nothing is pushed.

A tag must look like `vMAJOR.MINOR.PATCH`, optionally followed by a SemVer
pre-release suffix such as `-beta1`. A tag push is the only thing that starts
the `Release` workflow; it cannot be dispatched by hand.

The workflow then runs these jobs:

1. `prepare` checks the tag's shape and reads the version from it.
2. `package` packages the crate, records the archive's digest and commit,
   checks that crates.io permits the version, and rehearses the publication.
3. `require-main` checks that the tagged commit is on `main`. Every later job
   needs it.
4. `create-release` creates a draft GitHub release.
5. `build-assets` builds the binary archives for five targets and uploads them
   to the draft, each with a `.sha256` sidecar.
6. `audit-draft-assets` verifies each sidecar and installs the binaries from
   the draft's archives with `cargo binstall`.
7. `publish-crates-io` waits for the `crates-io` environment's approval,
   reproduces the recorded archive, and gives its digest to lading. Before
   Cargo can publish the crate, lading checks the archive built in its staging
   tree. lading also checks the archive that Cargo produced during the upload.
   A difference found at that point fails the run after Cargo has already
   uploaded it.
8. `verify-crates-io` compares what crates.io serves with the record, and
   builds a consumer from crates.io on the minimum Rust version.
9. `publish-release` attaches the crate archive and its `.sha256` sidecar to
   the draft, and makes the release public. A version with a hyphen is marked
   as a pre-release and never becomes "Latest".
10. `verify-published-assets` resolves the public archive URLs with
    `cargo binstall`.

Everything before `publish-crates-io` can be undone: a draft release can be
deleted. Nothing can undo an upload to crates.io. A version published in error
can only be yanked.

### When a run fails

Re-run the failed jobs of the same run, from the run's page or with
`gh run rerun <run-id> --failed`. A re-run keeps the tag's commit, and each job
is written to be repeated:

- `create-release` reuses a draft that already exists.
- Publication skips a version whose published bytes already match the record,
  so a run that failed after the upload resumes with verification.
- `publish-release` completes a draft, and leaves a public release alone.

A version that crates.io holds with *different* bytes, or that has been yanked,
stops the run, and needs a new version. To abandon a version before it is
uploaded, delete the draft release and the tag.

The `publish-crates-io` job waits for approval again each time it is re-run.

### Setting up a repository

Publication needs settings that only an owner can make. Create them before the
first tag, because GitHub creates a missing environment without any protection:

1. In the repository settings, create an environment named `crates-io`. Require
   a reviewer, and allow deployments only from tags that match `v*`.
2. On crates.io, open the crate's **Settings**, then **Trusted Publishing**.
   Add a GitHub publisher with the owner `leynos`, the repository
   `pg-embed-setup-unpriv`, the workflow `release.yml`, and the environment
   `crates-io`. crates.io offers this only for a crate that already exists; see
   the next section for a new crate name.
3. Revoke any long-lived crates.io token that earlier releases used.
4. Optionally, in the crate's settings on crates.io, require trusted publishing
   for every new version, which disables publishing with an API token.[^1]

The workflow file name and the environment name are part of what crates.io
trusts. Renaming either, or moving the publishing job into another workflow
file, breaks publication until the trusted publisher is changed to match. A
renamed repository needs the publisher's repository changed too.

### The first release of a new crate name

A crate's first version cannot be published through Trusted Publishing.
crates.io attaches a trusted publisher to an existing crate, and the Rust
project's announcement says so directly: "To get started with Trusted
Publishing, you'll need to publish your first release manually."[^2] The RFC
that defines the feature states the rule, and lists publishers that are
configured before a crate exists only as a future possibility.[^3] The
crates.io development update of January 2026 announces no such feature.[^1]
Check the [crates.io documentation](https://crates.io/docs/trusted-publishing)
before relying on this, since the rule may be relaxed.

The release workflow accepts a version that is already on crates.io when its
bytes match the candidate, so the first version can be uploaded by hand and
then released as usual:

1. Merge the release change to `main` and note the merge commit, as above. Do
   not push the tag yet.
2. On Linux, in a fresh clone at that commit, with the pinned toolchain, run
   `make package-crates` and
   [compare the archive](#compare-the-upload-with-the-workflow-archive). Only
   after the digests match, run
   `RUSTFLAGS="${RUSTFLAGS-}" cargo publish --locked` with a crates.io token
   that is scoped to publishing new crates and expires soon.
3. On crates.io, add the trusted publisher to the new crate, and revoke the
   token.
4. Push the tag. `package` finds the version already published. When the bytes
   match the candidate it reports `skip`, `publish-crates-io` is skipped, and
   the run verifies crates.io and publishes the GitHub release.

Cargo packages a commit deterministically, which is what lets the workflow
compare archives built on different runners, so a hand-built archive from the
same commit and toolchain is expected to match. If it does not, `package` fails
the tagged run before anything is created, because the version exists with
other bytes. Release the next patch version instead; the crate now exists, so
that release goes through Trusted Publishing. This procedure has not been
exercised yet.

## The two packaging checks

`make package-crates` runs `cargo package --locked`, which builds and verifies
the crate from its own package. It catches a file left out of the package, or
code that only builds inside the repository. `make publish-check` runs
`lading publish` as a dry run: it stages a copy of the repository, packages the
crate there, and runs `cargo publish --dry-run`.

`make publish-check` first runs lading's pre-flight: a workspace check and the
unit tests. Pass `LADING_SKIP_PREFLIGHT=1` when the suite has already run on
the same commit.

`make package-crates` is meaningful on any commit. `make publish-check`
rehearses a release, so it belongs after the version bump, when crates.io does
not hold the version yet.

Continuous integration runs both targets. `release-dry-run.yml` calls
`release-package.yml` for every pull request. It runs `make package-crates` on
a fresh checkout and fails unless the archive is recorded for that commit. It
runs `make publish-check` only when the registry survey finds a release to
rehearse, which is when the manifest's version is not on crates.io. An
unreadable or unreachable registry fails the survey. The rehearsal uses the
candidate's digest and requires lading to report the archive as verified.

`make test-release-scripts` tests the scripts these steps run. It is part of
`make all`, and needs `uv`, which fetches Python 3.14.

[^1]: Rust Blog, crates.io development update of 21 January 2026,
    <https://blog.rust-lang.org/2026/01/21/crates-io-development-update/>.

[^2]: Rust Blog, crates.io development update of 11 July 2025,
    <https://blog.rust-lang.org/2025/07/11/crates-io-development-update-2025-07/>.

[^3]: RFC 3691, "Trusted Publishing for crates.io": "A Trusted Publisher
    Configuration can only be created after an initial manual publishing of a
    crate."
    <https://rust-lang.github.io/rfcs/3691-trusted-publishing-cratesio.html>.
