# Architectural decision record (ADR) 007: publish through Trusted Publishing

## Status

Accepted on 10 December 2026. No live release has exercised it yet.

A version tag publishes the crate to crates.io with lading, using a short-lived
credential exchanged through Trusted Publishing. The published bytes are then
compared with a candidate packaged beforehand, and the GitHub release that
carries the `cargo binstall` archives becomes public only after that comparison
succeeds.

## Date

2026-12-10.

## Context and problem statement

`release.yml` built the `cargo binstall` archives for a tag and published them
in a GitHub release, but it did not publish the crate. Each version was
uploaded to crates.io by hand with `cargo publish` and an API token. Nothing
recorded which commit the uploaded bytes came from, and nothing tied the crate
on crates.io to the archives in the GitHub release beyond the version they
shared. The two halves could also finish in either order, so a GitHub release
could announce a version that crates.io did not yet serve.

`leynos/wireframe` publishes through Trusted Publishing: its release workflow
packages a candidate, publishes it with lading under a credential that exists
for one job, and verifies what the registry serves.[^wireframe] Wireframe is a
library workspace of two dependent crates and ships no binaries. This
repository is one crate that also ships binary archives, so it needs
Wireframe's safeguards joined to the archive release it already has.

## Decision drivers

- An upload to crates.io cannot be undone, so every check that can precede it
  must.
- No long-lived registry credential may be stored.
- A pull request must exercise the packaging steps that a release runs, without
  being able to reach a job that publishes.
- An interrupted release must be completed by running it again.
- The GitHub release must not announce a crate that crates.io does not serve.
- The crate and the repository are to be renamed, so the tooling should read
  the crate's name from the manifest where it can.

## Options considered

### Option A: keep the manual upload

Continue to run `cargo publish` by hand after the tag. This stores or issues a
token for each release and leaves the upload outside every check in the
repository.

### Option B: `cargo publish` in the release workflow

Add one job that exchanges the GitHub identity for a token and runs
`cargo publish`. This removes the stored token, but it uploads whatever the
runner packages at that moment. It records no candidate to compare with what
crates.io then serves, and it cannot tell an already published identical
version from a conflicting one when a run is repeated.

### Option C: import Wireframe's release process

Adopt Wireframe's workflows, its lading configuration and its release scripts,
and merge them with the archive release.

| Concern                                  | Option A | Option B | Option C |
| ---------------------------------------- | -------- | -------- | -------- |
| Stores no long-lived credential          | No       | Yes      | Yes      |
| Binds the upload to a recorded candidate | No       | No       | Yes      |
| Verifies what crates.io serves           | No       | No       | Yes      |
| Rehearsed by every pull request          | No       | No       | Yes      |
| Resumes after an interrupted run         | By hand  | No       | Yes      |
| New code to review and maintain          | None     | Little   | Most     |

_Table 1: Comparison of publication routes._

## Decision outcome

Option C. The process is Wireframe's as of commit
`234b47670782614a4f7d1a33766fbe5c1ac2cb44`, adapted for one crate and joined to
the archive release.

1. `release-package.yml` packages the crate, records the archive's digest and
   commit, surveys crates.io, and rehearses the publication. It is reusable and
   holds only `contents: read`. `release-dry-run.yml` calls it for every pull
   request.
2. `release.yml` starts only for a `v*` tag push. It has no `workflow_call` and
   no `workflow_dispatch`.
3. `require-main` requires a commit on `main`. Every later job needs it, so a
   run in which the crate is already published still cannot verify or announce
   a commit that is not on `main`.
4. `create-release`, `build-assets` and `audit-draft-assets` create a draft
   GitHub release, fill it with the binary archives, and audit them. A draft
   can be deleted, so these jobs come before the upload.
5. `publish-crates-io` packages the crate again and requires the recorded
   digest. It writes that digest for `lading publish --expect-digests` before
   exchanging its identity for a token. Only the lading step receives the
   token. crates.io identifies a publisher by workflow and environment, so the
   job is declared in `release.yml` and names `crates-io`.
6. `verify-crates-io` downloads what crates.io serves, requires the recorded
   digest, and builds a consumer on the minimum Rust version. It holds no
   credential.
7. `publish-release` attaches the crate archive to the draft and makes the
   release public. `verify-published-assets` then resolves the public archive
   URLs.

### The manual dispatch is removed

`release.yml` used to accept `workflow_dispatch` with a `tag` input, so a
release could be repeated for an existing tag from the default branch. That
trigger is gone, for three reasons:

- A dispatched run belongs to the branch it was started from. Its commit and
  ref are that branch's, not the tag's, so the candidate would be bound to the
  wrong commit, and an environment that admits only `v*` tags would refuse the
  publishing job anyway.
- A workflow that anything other than a tag push can start needs a policy for
  who may start it. With one trigger, the tag and the environment's reviewer
  are the whole policy.
- Resumption does not need it. Re-running the failed jobs of the tag's own run
  keeps the tag's commit, and every job is written to be repeated: an existing
  draft is reused, lading skips a version whose published bytes match the
  candidate, and a release that is already public is left alone.

One consequence follows. Every job now runs the workflow and the scripts of the
tagged commit itself, and each checkout names `github.sha` rather than the tag,
so a tag moved during a run cannot split one release across two trees.

### What was imported and what differs

Table 2 records what was taken from Wireframe and what was changed.

| Part                                 | Taken from Wireframe                                                                          | Changed here                                                                                     |
| ------------------------------------ | --------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| `release-package.yml`                | The job, its steps and its outputs                                                            | One manifest check instead of two; `ubuntu-24.04`                                                |
| `release-dry-run.yml`                | Unchanged in substance                                                                        | Nothing                                                                                          |
| `release.yml`                        | `package`, `require-main`, `publish-crates-io`, `verify-crates-io`                            | Merged with the archive jobs; the publishing job also needs the archive audit; `v*` trigger kept |
| `scripts/release` Python modules     | Every module and its tests                                                                    | The registry user agent names this repository                                                    |
| `consumer-smoke.sh`                  | The throwaway consumer on the minimum Rust version                                            | Reads the crate, its library and the Rust version from `Cargo.toml`                              |
| `github-release.sh`                  | Attach the crate, then publish; safe to repeat                                                | Never creates the release; writes a `.crate.sha256` sidecar; passes `--latest` or `--prerelease` |
| `lading.toml`, `tools/lading`        | The pin, the lock, the staging and pre-flight settings                                        | One crate in the order; no `[bump]` exclusions; the tool project is renamed                      |
| Makefile targets                     | `package-crates`, `install-lading`, `publish-check`, `publish-crates`, `test-release-scripts` | `RUSTFLAGS` follows this repository's release recipe; pinned test dependencies                   |
| Workflow and configuration contracts | Every release contract                                                                        | Moved to `scripts/tests`, read through `workflow_reader`, and extended to the archive jobs       |

_Table 2: What the release process takes from Wireframe, and what differs._

The differences have these reasons:

- **Binary archives.** Wireframe creates its GitHub release last, in one
  script. Here the draft exists before the upload, because building and
  auditing five archives is reversible work that should not be left until after
  an upload that is not. The release becomes public last, as in Wireframe.
- **One crate.** There is no release order to hold and no sibling crate to
  resolve from crates.io. The modules still take a list of crates, read from
  `lading.toml`, so they are imported unchanged and a later re-import can start
  from a diff.
- **The crate's name.** `make package-crates` packages the root package without
  naming it, and the smoke script reads the manifest. `lading.toml`, the
  registry user agent and the `cargo binstall` commands still name the crate.
- **Checksums.** Each binary archive already has a `.sha256` sidecar, so the
  crate archive gets one too, in place of Wireframe's single `SHA256SUMS`.
- **`RUSTFLAGS`.** Wireframe assigns a blank value to displace the development
  linker flag. This repository's release recipe assigns the caller's own flags,
  which displaces it equally, and [ADR 006](adr-0006-rust-build-standard.md)
  already holds that form to contract.
- **Contracts.** Wireframe keeps its workflow contracts in
  `tests/workflow_contracts`. This repository keeps them in `scripts/tests`,
  run by `make test-scripts`, and reads workflows through a loader that refuses
  duplicate keys.

Wireframe's release scripts are themselves partly imported from
`leynos/netsuke`, at commit `56d1e0a224cec931eed9b55948b5f112113aba69`.
`scripts/release/README.md` records both origins.

## Known risks and limitations

- lading runs `cargo package` and `cargo publish`, which compile dependencies
  to verify the package while the token is in the environment. The dependencies
  are fixed by `Cargo.lock` and `tools/lading/uv.lock`, the token is
  short-lived, and crates.io limits it to the crates that trust this workflow.
- lading checks the staged archive before invoking Cargo's publish command.
  Cargo packages again for upload. lading checks the resulting file after Cargo
  returns, so a difference in that second package is detected after upload. On
  a resumed release, lading checks an existing version against the candidate
  before skipping it.
- The environment and the trusted publisher are account settings that this
  repository cannot hold. GitHub creates a missing environment without any
  protection, so it must be configured before the first tag.
- crates.io accepts a trusted publisher only for a crate that already exists,
  so the first version of a new crate name is still uploaded by hand.
  [The releasing guide](../releasing.md#the-first-release-of-a-new-crate-name)
  gives the procedure.
- A run that stops between the draft and the upload leaves a draft GitHub
  release behind. Re-running the failed jobs reuses it; abandoning the version
  means deleting it by hand.
- While the manifest carries a published version, the lading rehearsal is
  skipped, because crates.io holds other bytes under that version. Packaging is
  still checked. An unreadable or unreachable registry fails the survey.
- The imported scripts need Python 3.14, which is newer than many distributions
  ship. `uv` fetches it, in CI and locally.
- The copy drifts from Wireframe. A fix there does not arrive until someone
  re-imports it.

## Verification

- `scripts/tests/test_release_publishing_contract.py` holds the triggers,
  permissions, job order, and commands.
- `scripts/tests/test_release_workflow_contract.py` holds the archive jobs to
  the `cargo binstall` metadata.
- `scripts/tests/test_release_steps.py` and
  `scripts/tests/test_github_release_script.py` run the steps and scripts
  against stand-ins.
- `scripts/tests/test_lading_config_contract.py` holds the release
  configuration and the tool pin.
- `make test-release-scripts` covers the candidate record and the registry
  decisions.

## References

- [Releasing the crate](../releasing.md)
- [Release scripts](../../scripts/release/README.md)
- [crates.io Trusted Publishing](https://crates.io/docs/trusted-publishing)

[^wireframe]: Wireframe's ADR 019, "publish the workspace through Trusted
    Publishing", and ADR 020, "import Netsuke's release-verification modules",
    in [`leynos/wireframe`](https://github.com/leynos/wireframe/tree/234b47670782614a4f7d1a33766fbe5c1ac2cb44/docs/adrs).
