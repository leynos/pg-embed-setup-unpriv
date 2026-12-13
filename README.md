# pg_embedded_setup_unpriv

[![Ask DeepWiki](https://deepwiki.com/badge.svg)](
https://deepwiki.com/leynos/pg-embed-setup-unpriv)

*Zero-configuration PostgreSQL test fixtures for Rust—whether you're root or
not.*

## Why pg_embedded_setup_unpriv?

Writing integration tests against PostgreSQL should be straightforward, but
environments vary: CI containers often run as root, developer laptops don't,
and everyone wants the same tests to pass everywhere. This crate makes that
happen:

- **Zero configuration**: Spin up a real PostgreSQL instance with a single
  line of code. No environment variables, config files, or manual setup
  required.
- **Works anywhere**: The same test code runs on root CI (Codex, containers)
  and unprivileged machines (GitHub Actions, your laptop)—the library detects
  privileges at runtime and adapts.
- **RAII lifecycle**: `TestCluster` starts PostgreSQL on construction and
  stops it on drop. No orphan processes, no cleanup code.
- **Fast test isolation**: Clone pre-migrated template databases in
  milliseconds instead of bootstrapping fresh clusters for each test.

## Quick start

### Installation

Add to your `Cargo.toml`:

```toml
[dev-dependencies]
pg-embed-setup-unpriv = "0.8.0"
rstest = "0.26"
```

For the published CLI binaries, install the release archive with:

```sh
cargo binstall pg-embed-setup-unpriv
```

Published `cargo binstall` targets:

| Operating system | Targets                                                 |
| ---------------- | ------------------------------------------------------- |
| Linux            | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` |
| macOS            | `aarch64-apple-darwin`, `x86_64-apple-darwin`           |
| Windows          | `x86_64-pc-windows-msvc`                                |

Windows on ARM is not published because the upstream PostgreSQL binary archive
does not provide `aarch64-pc-windows-msvc` binaries. On Windows, new
directories normally inherit inheritable ACL entries from their parent; if none
apply, Windows uses the creator token's default DACL. The helper does not set
or change ACLs, and the POSIX `0700`/`0755` file-mode privacy clamps used on
Unix are skipped because Windows does not expose those modes. See
[Microsoft's DACL rules](https://learn.microsoft.com/en-us/windows/win32/secauthz/dacl-for-a-new-object).

### Basic usage

```rust
use pg_embedded_setup_unpriv::{test_support::test_cluster, TestCluster};
use rstest::rstest;

#[rstest]
fn test_my_database_logic(test_cluster: TestCluster) {
    let url = test_cluster.connection().database_url("postgres");
    // Connect with your preferred client and run queries
    assert!(url.starts_with("postgresql://"));
}
```

That's it. The `test_cluster` fixture handles downloading PostgreSQL, creating
directories, starting the server, and cleaning up when the test ends.

## Features

- **Automatic privilege detection**: Every lifecycle runs in the `pg_worker`
  subprocess. Root executions run it as `nobody`; unprivileged executions run
  it as the current user, so the library never changes the process environment.
- **rstest integration**: Ready-made fixtures (`test_cluster`,
  `shared_test_cluster`) for declarative test setup.
- **Async support**: Use `TestCluster::start_async()` in `#[tokio::test]`
  contexts (requires the `async-api` feature).
- **Explicit configuration**: Build a cluster from a resolved
  `TestBootstrapConfig` with `TestCluster::new_with()` instead of reading the
  process environment; see the Users' Guide section on explicit
  configuration.[^1]
- **Template databases**: Clone databases via PostgreSQL's `TEMPLATE`
  mechanism for sub-second test isolation.
- **Diesel support**: Optional `diesel-support` feature provides
  `diesel_connection()` for direct database access.
- **Observability**: Tracing spans for lifecycle events, with sensitive values
  automatically redacted.
- **Prebuilt extensions**: Declare `PG_EXTENSIONS` (for example `vector`) and
  a digest-pinned manifest, and the cluster installs verified prebuilt archives
  from [df12-pg-extensions][df12-pg-extensions] before the server starts; see
  [docs/extensions.md](docs/extensions.md).

[df12-pg-extensions]: https://github.com/leynos/df12-pg-extensions

## Running as root / pg_worker

Every cluster lifecycle launches the `pg_worker` helper. Install it on `PATH`,
set `PG_EMBEDDED_WORKER`, or pass its path with
`TestBootstrapConfig::with_worker_binary`. As `root`, the worker additionally
demotes itself to `nobody`. See the Users' Guide section on root-only test
agents for the required setup and environment variables.[^2]

[^1]: [Users' Guide: explicit
    configuration](docs/users-guide.md#explicit-configuration)

[^2]: [Users' Guide: integrating with root-only test
    agents](docs/users-guide.md#integrating-with-root-only-test-agents)

## Learn more

- [Users' Guide](docs/users-guide.md) — full documentation, async API,
  template databases, and performance tuning
- [Developers' Guide](docs/developers-guide.md) — contributing and development
- [Roadmap](docs/roadmap.md) — planned features and progress

## Licence

ISC — see the licence in [LICENSE](LICENSE) for details.

## Contributing

Contributions welcome! Please see [AGENTS.md](AGENTS.md) for guidelines.
