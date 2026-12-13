# Release scripts

These modules record a release candidate, observe crates.io, and check what a
release published. They were imported from
[`leynos/wireframe`](https://github.com/leynos/wireframe) at commit
`234b47670782614a4f7d1a33766fbe5c1ac2cb44`, and share its licence.

Wireframe wrote `workspace_candidate`, `release_workspace_cli`,
`release_workspace_policy`, `release_workspace_registry`, `rehearsal_report`,
and the shell scripts. It imported the rest from
[`leynos/netsuke`](https://github.com/leynos/netsuke) at commit
`56d1e0a224cec931eed9b55948b5f112113aba69`. The workspace CLI uses the shared
archive polling and response classification directly.

| Module                                                   | Role                                                        |
| -------------------------------------------------------- | ----------------------------------------------------------- |
| `crates_io_registry_http`, `crates_io_transport_http`    | Send allowlisted requests and bound the retries             |
| `crates_io_transport_cli`                                | Run a registry probe or archive download                    |
| `crates_io_transport_records`                            | Save the response and bounded retry diagnostics             |
| `release_registry_response`, `release_crates_io_adapter` | Translate registry responses into typed observations        |
| `release_reconcile_crates`, `verify_crates_io_bytes`     | Decide what those observations permit                       |
| `release_digest`, `release_digest_files`                 | Hash files and compare digests                              |
| `workspace_candidate`                                    | Record the packaged archives and bind them to a commit      |
| `release_workspace_cli`                                  | Run the recorded, surveyed, and verified steps of a release |
| `release_workspace_registry`                             | Read version and archive observations from crates.io        |
| `release_workspace_policy`                               | Plan publication or rehearsal and check archive identity    |
| `rehearsal_report`                                       | Check lading's archive outcomes for every candidate crate   |
| `consumer-smoke.sh`, `github-release.sh`                 | Build a consumer from crates.io, and publish the release    |

## What differs from Wireframe

The Python modules and their tests are Wireframe's, with one change: the
registry user agent in `release_crates_io_adapter` names this repository, and
two tests assert it. The modules take a list of crates from `lading.toml`, so
they serve this repository's one crate as they stand. Their examples and test
fixtures keep Wireframe's crate names, which are only sample data, so a later
re-import can start from a diff.

The shell scripts are adapted:

- `consumer-smoke.sh` reads the crate's name, its library's name and the
  minimum Rust version from `Cargo.toml`, and depends on that one crate.
- `github-release.sh` never creates a release. The release workflow has already
  made a draft and filled it with the binary archives, so the script attaches
  the crate archive with a `.crate.sha256` sidecar and makes the draft public,
  passing `--prerelease` or `--latest` explicitly.

lading publishes, so no module takes a registry credential.

[ADR 007](../../docs/adrs/adr-0007-publish-through-trusted-publishing.md)
records the decision to import the process and what differs here. The
developers' guide describes each module's boundary.[^1]

[^1]: The developers' guide, "Release verification scripts":
    <https://github.com/leynos/pg-embed-setup-unpriv/blob/main/docs/developers-guide.md#release-verification-scripts>

Run the tests with `make test-release-scripts`. The modules need Python 3.14:
they annotate parameters with types imported only under `typing.TYPE_CHECKING`,
which works because Python 3.14 evaluates annotations lazily.
`scripts/tests/test_release_steps.py` and
`scripts/tests/test_github_release_script.py`, which `make test-scripts` runs,
execute the shell scripts against stand-ins.
