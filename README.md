# pg_embedded_setup_unpriv

[![Ask DeepWiki][dw]][deepwiki] [![Crates.io Version][crates]][package]

[dw]: https://deepwiki.com/badge.svg
[deepwiki]: https://deepwiki.com/leynos/pg-embed-setup-unpriv
[crates]: https://img.shields.io/crates/v/pg-embed-setup-unpriv "crates.io package"
[package]: https://crates.io/crates/pg-embed-setup-unpriv

*Zero-configuration PostgreSQL test fixtures for Rust—whether you're root or
not.*

Ask for a cluster in a test and get a real PostgreSQL server: downloaded once,
started for the test, and stopped when the test ends. No containers, no
environment variables, and no clean-up code.

A [df12 Productions](https://df12.studio/) project.

> **This crate is becoming `pgtestkit`.** v0.9.0 is the final release
> published as `pg-embed-setup-unpriv`, and the name will not be used after
> it. Every later release is published as
> [`pgtestkit`](https://crates.io/crates/pgtestkit), from
> <https://github.com/leynos/pgtestkit>. `pgtestkit` v0.9.0 carries the same
> code under the new name, so new projects should start there. The
> [migration guide](docs/v0-9-0-migration-guide.md#moving-to-pgtestkit) lists
> the three names to change.

______________________________________________________________________

## Why pg_embedded_setup_unpriv?

Integration tests against PostgreSQL should be straightforward, but
environments vary: CI containers often run as root, developer laptops do not,
and everyone wants the same tests to pass everywhere.

- **Zero configuration**: Start a real PostgreSQL server with one fixture
  parameter. No environment variables, configuration files, or manual setup are
  required.
- **Works anywhere**: The same test code runs as root in a container and as an
  ordinary user on a laptop or a hosted runner. The library detects its
  privileges at runtime and adapts.
- **No clean-up code**: `TestCluster` starts PostgreSQL when it is
  constructed and stops it when it is dropped. A server orphaned by a killed
  test process is reclaimed by the next run.
- **Fast test isolation**: Clone a migrated template database in milliseconds
  instead of bootstrapping a fresh cluster for each test.

______________________________________________________________________

## Quick start

### Installation

Add the crate and `rstest` to `Cargo.toml` as test-only dependencies:

<!-- tested-example: readme-dependencies -->

```toml
[dev-dependencies]
pg-embed-setup-unpriv = "0.9.0"
rstest = "0.28"
```

### Basic usage

Create `tests/database.rs`:

<!-- tested-example: readme-basic-usage -->

```rust,test_harness,no_run
use pg_embedded_setup_unpriv::{test_support::test_cluster, TestCluster};
use rstest::rstest;

#[rstest]
fn connects_to_postgres(test_cluster: TestCluster) {
    let url = test_cluster.connection().database_url("postgres");
    // Hand the URL to any PostgreSQL client and run queries.
    assert!(url.starts_with("postgresql://"));
}
```

Then run it:

<!-- tested-example: readme-run-tests -->

```sh
cargo test
```

That is the whole setup. The `test_cluster` fixture downloads PostgreSQL,
creates its directories, starts the server, and cleans up when the test ends.
The first run downloads the PostgreSQL binaries, so allow it a minute or two;
later runs reuse them.

If the first run fails, the users' guide has a
[short table of causes and remedies](docs/users-guide.md#if-the-first-run-fails).

______________________________________________________________________

## Features

- **Automatic privilege detection**: As root, the library prepares
  directories for `nobody` and hands PostgreSQL lifecycle commands to a
  `pg_worker` subprocess that drops to `nobody`; as an ordinary user,
  everything runs in-process.
- **`rstest` fixtures**: `test_cluster` gives each test its own cluster, and
  `shared_test_cluster` shares one across a test binary.
- **Template databases**: Clone databases with PostgreSQL's `TEMPLATE`
  mechanism for sub-second test isolation.
- **Async support**: Use `TestCluster::start_async()` inside `#[tokio::test]`
  with the `async-api` feature.
- **Explicit configuration**: Build a cluster from a `TestBootstrapConfig`
  with `TestCluster::new_with()` instead of reading the process environment.
- **Diesel support**: The optional `diesel-support` feature adds
  `diesel_connection()` for direct database access.
- **Prebuilt extensions**: Name extensions such as `vector` in
  `PG_EXTENSIONS`, pin a manifest digest, and the cluster installs verified
  prebuilt archives from [df12-pg-extensions][df12-pg-extensions] before the
  server starts.
- **Observability**: Tracing spans and bounded metrics describe each lifecycle
  step, with sensitive values redacted.
- **Command-line helper**: `cargo binstall pg-embed-setup-unpriv` installs
  prebuilt binaries for Linux, macOS, and Windows that prepare a cluster or
  warm a CI cache from a shell.

[df12-pg-extensions]: https://github.com/leynos/df12-pg-extensions

______________________________________________________________________

## Running as root

Tests that run as `root`, as they often do in containers, need the `pg_worker`
helper so the library can drop privileges. Point `PG_EMBEDDED_WORKER` at it, or
put `pg_worker` on `PATH`; the users' guide section on
[root-only test agents](docs/users-guide.md#integrating-with-root-only-test-agents)
gives the steps.

______________________________________________________________________

## Learn more

- [Users' guide](docs/users-guide.md) — from a first test to faster suites,
  configuration, extensions, and troubleshooting
- [Migration guide](docs/v0-9-0-migration-guide.md) — moving from v0.8.0 to
  v0.9.0
- [Developers' guide](docs/developers-guide.md) — contributing and development
- [Roadmap](docs/roadmap.md) — planned features and progress

______________________________________________________________________

## Licence

ISC — see [LICENSE](LICENSE) for details.

______________________________________________________________________

## Contributing

Contributions are welcome! Start with the
[developers' guide](docs/developers-guide.md); automated contributors should
also follow [AGENTS.md](AGENTS.md).
