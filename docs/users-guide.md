# pgtestkit users' guide

`pgtestkit` gives a Rust test suite a real PostgreSQL server without a
container runtime, a separately installed server, or a page of environment
variables. A test asks for a cluster; the library downloads PostgreSQL once,
starts it, and stops it again when the test ends. The same test code works as
an ordinary user on a laptop and as `root` in a CI container.

The crate has two parts:

- a **library** that starts and stops clusters from test code, through the
  `TestCluster` guard and ready-made `rstest` fixtures; and
- a **command-line helper**, `pgtestkit`, that prepares a
  PostgreSQL installation and data directory ahead of time, for example to warm
  a CI cache.

Most readers need only the library. This guide begins with a first passing test
and works outwards: faster suites, configuration, and then the reference
material on how clusters are laid out, secured, and observed.

## Guide contents

Each row names a goal and the section that serves it. Newcomers can read the
first three sections in order; everything after that stands alone.

| Goal                                        | Start here                                                                                     |
| ------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| Run a first test against PostgreSQL         | [First test](#first-test)                                                                      |
| Understand when a cluster starts and stops  | [RAII test clusters](#resource-acquisition-is-initialization-raii-test-clusters)               |
| Use a cluster from `#[tokio::test]`         | [Async API](#async-api-for-tokiotest-contexts)                                                 |
| Make a slow suite fast                      | [Faster test suites](#faster-test-suites)                                                      |
| Pin a version, a port, or a directory       | [Configuration files](#configuration-files), [Explicit configuration](#explicit-configuration) |
| Install an extension such as `pgvector`     | [Prebuilt extensions](#prebuilt-extensions)                                                    |
| Run tests as `root` in a container          | [Integrating with root-only test agents](#integrating-with-root-only-test-agents)              |
| Prepare a cluster from a shell or a CI step | [Prepare a cluster from the command line](#prepare-a-cluster-from-the-command-line)            |
| Keep a flaky network from failing a CI run  | [Transient bootstrap failures in CI](#transient-bootstrap-failures-in-ci)                      |
| Work out why a bootstrap failed             | [Troubleshooting](#troubleshooting)                                                            |
| Move an existing project from 0.9.0         | [v0.9.1 upgrade note](v0-9-1-migration-guide.md)                                               |
| Upgrade across several releases             | [Migration guides](migrations.md)                                                              |

_Table 1: Goals and the sections that serve them._

## Prerequisites

Before running the first test, install the matching `pg_worker` executable with
`cargo binstall pgtestkit@0.9.1`. Keep it on `PATH` or set `PG_EMBEDDED_WORKER`
to its absolute path. A library dependency alone does not install the worker. A
test launcher does not always inherit an interactive shell's `PATH`; see
[Give test runs a path to `pg_worker`](#give-test-runs-a-path-to-pg_worker).

### Host requirements

- Linux, macOS, or Windows host. Linux supports both the root
  privilege-dropping path and the unprivileged path; macOS and Windows support
  the unprivileged path.
- Rust 1.94 or newer for a project that depends on the crate. The change log
  records the requirement of each earlier release. The requirement covers every
  feature except the internal `loom-tests`, which exists for this crate's own
  tests. Working on the crate itself uses the toolchain pinned in
  `rust-toolchain.toml`.
- Outbound network access to crates.io and the PostgreSQL binary archive.
- System timezone database where required. On Unix-like systems, this package is
  usually named `tzdata`; Windows uses the platform timezone database.

### Platform expectations

- Linux supports both privilege branches. Root executions need the
  `pg_worker` helper, named by `PG_EMBEDDED_WORKER` or found on `PATH`, so
  PostgreSQL lifecycle commands can run as `nobody`.
- macOS runs the unprivileged path; root executions are expected to fail fast
  because privilege dropping is not supported on that target. The worker runs
  as the current user.
- Windows always behaves as unprivileged and runs `pg_worker.exe` as the
  current user. New directories normally inherit inheritable ACL entries from
  their parent; if none apply, Windows uses the creator token's default DACL.
  The helper does not set or change ACLs, and Unix `0700`/`0755` privacy modes
  are not applied there.
- Windows on ARM is not a supported target because the upstream PostgreSQL
  binary archive does not provide `aarch64-pc-windows-msvc` binaries.

### Give test runs a path to `pg_worker`

`cargo binstall pgtestkit` and `cargo install pgtestkit` put `pgtestkit` and
`pg_worker` in `$CARGO_HOME/bin`, which is `~/.cargo/bin` by default
(`%USERPROFILE%\.cargo\bin` on Windows). An install root chosen with `--root`,
`CARGO_INSTALL_ROOT`, or the `install.root` setting, or a directory given to
`cargo binstall --install-path`, takes its place.

An interactive shell usually has that directory on `PATH`. IDE test runners,
`systemd` units, container entry points, `sudo` sessions and CI steps in
another shell often do not, and then an installed worker is reported as
missing. Name it in one of the ways below. `PG_EMBEDDED_WORKER` takes an
absolute path to the executable, not to its directory.

For tests that Cargo or `cargo nextest` starts, set it in `.cargo/config.toml`.
Cargo does not expand `~` or `$HOME` here, so write the full path:

<!-- tested-example: guide-worker-cargo-config -->

```toml
[env]
PG_EMBEDDED_WORKER = "/home/me/.cargo/bin/pg_worker"
```

In a GitHub Actions job, set it on the step that runs the tests:

<!-- tested-example: guide-worker-ci-step -->

```yaml
- name: Test
  env:
    PG_EMBEDDED_WORKER: /home/runner/.cargo/bin/pg_worker
  run: cargo nextest run
```

In a shell script or a container entry point, export it:

<!-- tested-example: guide-worker-export -->

```bash
export PG_EMBEDDED_WORKER="$HOME/.cargo/bin/pg_worker"
```

`sudo` normally resets the environment. Preserve the variable, assigning it
first so that the value names the invoking user's installation:

<!-- tested-example: guide-worker-sudo -->

```bash
export PG_EMBEDDED_WORKER="$HOME/.cargo/bin/pg_worker"
sudo --preserve-env=PG_EMBEDDED_WORKER ./run-tests
```

The `sudoers` policy must permit that option. A root run also needs a worker
that the `nobody` account can reach and execute; a home directory is often
closed to it, so copy the worker to a directory such as `/usr/local/bin` and
name that copy. In a `systemd` unit, use an `Environment=` line.

A harness that builds its own `TestBootstrapConfig` names the worker in code.
Such a configuration does **not** read `PG_EMBEDDED_WORKER`: it uses the path
given here, and otherwise searches `PATH`.

<!-- tested-example: guide-worker-explicit-path -->

```rust,no_run
use pgtestkit::{PgEnvCfg, TestBootstrapConfig, TestCluster};

fn main() -> pgtestkit::BootstrapResult<()> {
    let config = TestBootstrapConfig::new(PgEnvCfg::default())
        .with_worker_binary("/usr/local/bin/pg_worker");
    let cluster = TestCluster::new_with(config)?;
    drop(cluster);
    Ok(())
}
```

To check what a test run sees:

- A missing worker fails the first lifecycle operation with
  `BootstrapErrorKind::WorkerBinaryMissing` and a message beginning
  `pg_worker binary not found`. Under root it fails earlier, at bootstrap, with
  `PG_EMBEDDED_WORKER must be set when running with root privileges`.
- With `RUST_LOG=pg_embed::observability=info`, each operation logs
  `launching worker command` with a `worker` field holding the path in use. The
  test process must have a `tracing` subscriber installed to print it.
- A worker of another release earlier on `PATH` is used in preference to the
  one installed beside `pgtestkit`. The worker cannot report its version, so
  install both from the same release and remove older copies.

`pgtestkit` does not search `~/.cargo/bin` or `$CARGO_HOME` on its own. Which
worker runs stays a decision of the environment or the configuration, so that a
stale copy in a well-known directory is never picked up unasked.

## First test

This section takes a project from nothing to a passing test against a real
PostgreSQL server. It assumes a working Rust toolchain, network access and
[the matching worker](#prerequisites).

### Add the dependencies

Add the crate and `rstest` to the project's `Cargo.toml`. Both are test-only
dependencies:

<!-- tested-example: guide-first-test-dependencies -->

```toml
[dev-dependencies]
pgtestkit = "0.9.1"
rstest = "0.28"
```

### Write a test

Create `tests/database.rs`:

<!-- tested-example: guide-first-test -->

```rust,test_harness,no_run
use pgtestkit::{fixtures::test_cluster, TestCluster};
use rstest::rstest;

#[rstest]
fn connects_to_postgres(test_cluster: TestCluster) {
    let url = test_cluster.connection().database_url("postgres");
    assert!(url.starts_with("postgresql://"));
}
```

Naming a `test_cluster: TestCluster` parameter is the whole request. `rstest`
sees the imported fixture, starts a cluster before the test body runs, and
passes it in. `database_url` returns a `postgresql://` URL that carries the
generated credentials, ready to hand to any PostgreSQL client.

### Run it

<!-- tested-example: guide-first-test-run -->

```bash
cargo test
```

The first run downloads a PostgreSQL archive and initializes a cluster, so
allow it a minute or two. Later runs reuse the downloaded binaries and start
much sooner. When the test ends, the `TestCluster` value is dropped: the server
stops and its data directory is removed, so nothing is left running.

### If the first run fails

A failure here is nearly always about the host rather than the test. The panic
message begins with `SKIP-TEST-CLUSTER` and keeps the underlying error.

| What the error mentions                     | What to do                                                                                                                                      |
| ------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| A download, a repository, or a rate limit   | Check outbound network access; set `GITHUB_TOKEN` when GitHub rate-limits the runner.                                                           |
| Missing shared libraries, or `libxml2.so.2` | Install the packages in [Supported host images](#supported-host-images), move to a supported image, or use an archive that bundles the library. |
| `PG_EMBEDDED_WORKER`                        | Check the worker path and executable permissions for the running account.                                                                       |
| Privileges or `nobody`                      | See [Integrating with root-only test agents](#integrating-with-root-only-test-agents).                                                          |
| A time zone, `tzdata`, or `TZDIR`           | Install the host's `tzdata` package.                                                                                                            |

_Table 2: First-run failures and their remedies._

[Troubleshooting](#troubleshooting) covers the less common cases.

### Using the `rstest` fixture

The first test above is the whole pattern. The
`pgtestkit::fixtures::test_cluster` fixture constructs a `TestCluster` guard on
demand: import the fixture so it is in scope, declare a
`test_cluster: TestCluster` parameter inside an `#[rstest]` function, and the
macro injects the running cluster. The value gives access to the connection
details, as here, where a test reads the port the server chose:

<!-- tested-example: guide-rstest-fixture -->

```rust,test_harness,no_run
use pgtestkit::{fixtures::test_cluster, TestCluster};
use rstest::rstest;

#[rstest]
fn runs_migrations(test_cluster: TestCluster) {
    let metadata = test_cluster.connection().metadata();
    assert!(metadata.port() > 0);
}
```

The `test_cluster` and `shared_test_cluster` fixtures are synchronous. They
construct the cluster with `TestCluster::new()`, so they must not be used in
async tests; use `TestCluster::start_async()` there (see [Async API for
`#[tokio::test]` contexts](#async-api-for-tokiotest-contexts)).

### Use the fixture with rstest-bdd

For Behaviour-Driven Development (BDD), add both packages below to the first
test's `[dev-dependencies]` section. The `rstest-bdd-macros` package provides
the `rstest_bdd_macros` import.

<!-- tested-example: guide-bdd-dependencies -->

```toml
rstest-bdd = "0.6.0"
rstest-bdd-macros = "0.6.0"
```

Create `tests/features/guide_cluster.feature` with this scenario.

<!-- tested-example: guide-bdd-feature -->

```gherkin
Feature: PostgreSQL fixture
  Scenario: Starting a cluster
    Then the cluster has a port
```

Create `tests/cluster_scenario.rs` with a step matching the feature text. Run
`cargo test --test cluster_scenario` with the matching worker on `PATH`.

<!-- tested-example: guide-rstest-bdd-scenario -->

```rust,test_harness,no_run
use pgtestkit::{fixtures::test_cluster, TestCluster};
use rstest_bdd_macros::{scenario, then};

#[then("the cluster has a port")]
fn check_port(test_cluster: &TestCluster) {
    assert!(test_cluster.connection().metadata().port() > 0);
}

#[scenario(path = "tests/features/guide_cluster.feature", index = 0)]
fn coverage(test_cluster: TestCluster) {
    let _ = test_cluster.environment();
}
```

If PostgreSQL cannot start, the fixture panics with a
`SKIP-TEST-CLUSTER`-prefixed message that retains the original error. Unit
tests fail immediately. A behaviour suite can match on that prefix to turn a
known transient condition into a soft skip.

### Where to go next

- One cluster per test is the simplest model and the slowest. When a suite
  grows, [Faster test suites](#faster-test-suites) shows how to share one
  cluster and clone a migrated template database in milliseconds.
- To choose the PostgreSQL version, the port, or where files live, see
  [Configuration files](#configuration-files).
- For async tests, see
  [Async API for `#[tokio::test]` contexts](#async-api-for-tokiotest-contexts).

## Resource Acquisition Is Initialization (RAII) test clusters

`pgtestkit::TestCluster` wraps `bootstrap_for_tests()` with a Resource
Acquisition Is Initialization (RAII) lifecycle. Constructing the guard starts
PostgreSQL using the discovered settings and passes the prepared environment to
`pg_worker` for lifecycle operations. The environment is available through
`cluster.environment().to_env()`, and the library does not change the test
process's environment. Pass the prepared `TZ`, `TZDIR` and XDG values to
clients that need them. For libpq, omit the prepared `PGPASSFILE`. It holds raw
password text for `initdb`. Supply a separate
[libpq passfile](#password-file-locations) if needed. Dropping the guard stops
the instance and cleans up the cluster, so subsequent tests start from a clean
slate.

<!-- tested-example: guide-raii-cluster -->

```rust,no_run
use pgtestkit::{BootstrapResult, TestCluster};

fn exercise_cluster() -> BootstrapResult<()> {
    let cluster = TestCluster::new()?;
    let url = cluster.settings().url("app_db");
    // Issue queries using any preferred client here.
    drop(cluster); // PostgreSQL shuts down automatically.
    Ok(())
}
```

By default the guard removes the PostgreSQL data directory when it drops. Use
`CleanupMode` to control whether the installation directory is removed or to
skip cleanup for debugging:

<!-- tested-example: guide-cleanup-mode -->

```rust,no_run
use pgtestkit::{CleanupMode, TestCluster};

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = TestCluster::new()?.with_cleanup_mode(CleanupMode::Full);
    drop(cluster);
    Ok(())
}
```

Shared clusters created with `fixtures::shared_test_cluster()` are
intentionally leaked for the process lifetime and therefore do not perform
cleanup on drop. On Unix and Windows, a best-effort process-exit hook attempts
to stop the PostgreSQL postmaster and clean directories according to
`CleanupMode`. The hook never drops individual databases; see
[Database cleanup strategies](#database-cleanup-strategies). The hook tracks
only the first cluster registered for shutdown. Use one process-lifetime shared
cluster per process: do not mix `shared_cluster_handle()` and
`shared_test_cluster()`, or register another cluster with
`ClusterHandle::register_shutdown_on_exit()`. Any later cluster will not be
stopped or have its data directory cleaned by this hook.

### Async API for `#[tokio::test]` contexts

Tests within an async runtime (e.g. `#[tokio::test]`) must not use the standard
`TestCluster::new()` constructor, which panics with "Cannot start a runtime
from within a runtime" because it creates its own internal Tokio runtime. Async
contexts require enabling the `async-api` feature and using the async
constructor and shutdown methods.

Enable the feature in the consuming crate's `Cargo.toml`:

<!-- tested-example: guide-async-dependency -->

```toml
[dev-dependencies]
pgtestkit = { version = "0.9.1", features = ["async-api"] }
```

The test project also needs its own `tokio` dev-dependency with the `macros` and
`rt` features, for `#[tokio::test]`. Then use `start_async()` and
`stop_async()` in the async tests:

<!-- tested-example: guide-async-cluster -->

```rust,test_harness,no_run
use pgtestkit::{BootstrapResult, TestCluster};

#[tokio::test]
async fn test_async_database_operations() -> BootstrapResult<()> {
    let cluster = TestCluster::start_async().await?;

    // Access connection metadata as usual.
    let url = cluster.connection().database_url("app_db");
    // Issue async queries using sqlx or other async clients here.

    // Explicitly shut down to ensure clean resource release.
    cluster.stop_async().await?;
    Ok(())
}
```

Async clusters behave like the synchronous guard: the same accessors apply, and
the prepared environment is passed to the worker for lifecycle operations.
`stop_async()` consumes the guard, so capture any required connection details
before calling it. `TestCluster::start_async_split()` returns the
`ClusterHandle` and `ClusterGuard` pair instead, for tests that share the
handle across tasks.

**Important:** `stop_async()` must be called explicitly before the cluster goes
out of scope. Unlike the synchronous API where `Drop` can reliably shut down
PostgreSQL using its internal runtime, async-created clusters cannot guarantee
cleanup in `Drop` because `Drop` cannot be async. When `stop_async()` is not
called, the library will attempt best-effort cleanup and log a warning; if no
async runtime handle is available (for example, after the runtime has shut
down), resources may leak and the process may need to be stopped manually.

The async API runs PostgreSQL lifecycle operations on the caller's runtime
rather than creating a separate one, avoiding the nested-runtime panic whilst
maintaining the same zero-configuration experience as the synchronous API. When
running as `root`, the async API still delegates to the worker helper, and
those operations are executed with `spawn_blocking` so they do not block the
async executor.

## Faster test suites

Starting a cluster for every test gives perfect isolation and costs seconds
each time. Most suites need less: one cluster for the whole test process and a
database per test. This section builds up to that pattern in three steps.

1. Share one cluster with the `shared_test_cluster` fixture.
2. Give each test its own database, and drop it afterwards.
3. Clone each database from a migrated template instead of running migrations
   again.

[Performance comparison](#performance-comparison) summarizes what each step
buys, so a suite can stop at whichever step is fast enough.

How far a shared cluster is shared depends on the test runner. `cargo test`
runs all the tests of one test binary in one process, so they share it.
[`cargo nextest` runs each test in its own process](https://nexte.st/docs/design/how-it-works/),
so each test bootstraps a cluster of its own, and the fixtures below save
nothing between tests. No fixture reuses a cluster across processes.

### Shared cluster fixture for fast test isolation

When test execution time is critical, use the `shared_test_cluster` fixture
instead of `test_cluster`. The shared fixture initializes a single `PostgreSQL`
cluster on first access and reuses it for every later test in the same process,
eliminating per-test bootstrap overhead under `cargo test`.

<!-- tested-example: guide-shared-fixture -->

```rust,test_harness,no_run
use pgtestkit::{
    fixtures::shared_test_cluster, BootstrapResult, TestCluster,
};
use rstest::rstest;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static DB_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn unique_database_name() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let id = DB_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("shared_db_{}_{timestamp}_{id}", std::process::id())
}

#[rstest]
fn uses_shared_cluster(shared_test_cluster: &'static TestCluster) -> BootstrapResult<()> {
    let db_name = unique_database_name();

    // Create a per-test database for isolation.
    shared_test_cluster.create_database(db_name.as_str())?;

    // Run tests against the database.
    let url = shared_test_cluster.connection().database_url(&db_name);
    assert!(url.contains(&db_name));

    // Clean up the per-test database.
    shared_test_cluster.drop_database(db_name.as_str())?;
    Ok(())
}
```

For programmatic access without `rstest`, use `shared_cluster()` directly:

<!-- tested-example: guide-shared-cluster -->

```rust,no_run
use pgtestkit::fixtures::shared_cluster;

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = shared_cluster()?;

    // Multiple calls return the same instance
    let cluster2 = shared_cluster()?;
    assert!(std::ptr::eq(cluster, cluster2));
    Ok(())
}
```

A third fixture, `shared_test_cluster_handle`, yields a
`&'static ClusterHandle`, and `fixtures::shared_cluster_handle()` returns the
same value to code that does not use `rstest`, with errors to handle instead of
a panic. The handle is `Send` and `Sync`, so use it when a test passes the
cluster to another thread or task, or under an `rstest` timeout.

**Which fixture to use:**

| Need                                            | `rstest` fixture             | Without `rstest`                                        | Cluster             |
| ----------------------------------------------- | ---------------------------- | ------------------------------------------------------- | ------------------- |
| Change cluster-level settings or state          | `test_cluster`               | `TestCluster::new()`                                    | One per call        |
| Database-level isolation, using `TestCluster`   | `shared_test_cluster`        | `shared_cluster()`                                      | Shared, first kind  |
| Database-level isolation, using a `Send` handle | `shared_test_cluster_handle` | `shared_cluster_handle()`, `shared_cluster_handle_with` | Shared, second kind |

_Table 3: Fixture selection for `pgtestkit` test clusters._

The two shared kinds are separate. `shared_cluster()` and
`shared_cluster_handle()` each start their own cluster, so a process that uses
both runs two. Pick one kind for a test binary. To build the handle's cluster
from a supplied environment, see
[Shared clusters from a supplied environment](#shared-clusters-from-a-supplied-environment).

With a handle, create the migrated template once and clone a database from it
for each test. The `TemporaryDatabase` guard drops the clone when it goes out
of scope:

<!-- tested-example: guide-handle-template-clone -->

```rust,no_run
use std::sync::atomic::{AtomicUsize, Ordering};

use pgtestkit::fixtures::shared_cluster_handle;

static NEXT_DATABASE: AtomicUsize = AtomicUsize::new(0);

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = shared_cluster_handle()?;
    cluster.ensure_template_exists("app_template", |_database| {
        // Run migrations on `_database` here.
        Ok(())
    })?;

    // Tests in one process need distinct names, as do separate processes.
    let next = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
    let name = format!("test_{}_{next}", std::process::id());
    let database = cluster.temporary_database_from_template(name.as_str(), "app_template")?;
    assert!(database.url().contains(&name));
    Ok(())
}
```

The shared cluster is particularly effective when combined with template
databases (see "Database lifecycle management" below) to reduce per-test
overhead from seconds to milliseconds.

### Connection helpers and Diesel integration

`TestCluster::connection()` exposes `TestClusterConnection`, a lightweight view
over the running cluster's connection metadata. Use it to read the host, port,
superuser name, generated password, or the `.pgpass` path without cloning the
entire bootstrap struct. To persist those values beyond the guard, call
`metadata()` to obtain an owned `ConnectionMetadata`.

Enable the `diesel-support` feature to call `diesel_connection()` and obtain a
ready-to-use `diesel::PgConnection`. The default feature set keeps Diesel
optional for consumers.

<!-- tested-example: guide-diesel-connection -->

```rust,no_run
use diesel::prelude::*;
use pgtestkit::TestCluster;

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = TestCluster::new()?;
    let connection = cluster.connection();
    let url = connection.database_url("postgres");
    assert!(url.starts_with("postgresql://"));

    #[derive(QueryableByName)]
    struct ValueRow {
        #[diesel(sql_type = diesel::sql_types::Integer)]
        value: i32,
    }

    let mut diesel_conn = connection.diesel_connection("postgres")?;
    let rows: Vec<ValueRow> = diesel::sql_query("SELECT 1 AS value")
        .load(&mut diesel_conn)
        .expect("the query should run");
    assert_eq!(rows.first().map(|row| row.value), Some(1));
    Ok(())
}
```

### Database lifecycle management

`TestClusterConnection` provides methods for programmatically creating and
dropping databases on the running cluster. These are useful for test isolation
patterns where each test creates its own database to avoid cross-test
interference.

<!-- tested-example: guide-database-lifecycle -->

```rust,no_run
use pgtestkit::TestCluster;

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = TestCluster::new()?;
    let conn = cluster.connection();

    // Create a new database
    conn.create_database("my_test_db")?;

    // Check if a database exists
    assert!(conn.database_exists("my_test_db")?);
    assert!(conn.database_exists("postgres")?); // Built-in database

    // Drop the database when done
    conn.drop_database("my_test_db")?;
    assert!(!conn.database_exists("my_test_db")?);
    Ok(())
}
```

The `TestCluster` type also exposes convenience wrappers that delegate to the
connection methods:

<!-- tested-example: guide-database-lifecycle-cluster -->

```rust,no_run
use pgtestkit::TestCluster;

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = TestCluster::new()?;

    // These delegate to cluster.connection().create_database(...) etc.
    cluster.create_database("my_test_db")?;
    assert!(cluster.database_exists("my_test_db")?);
    cluster.drop_database("my_test_db")?;
    Ok(())
}
```

All methods connect to the `postgres` database as the superuser to execute the
Data Definition Language (DDL) statements. Errors are returned when:

- Creating a database that already exists
- Dropping a database that does not exist
- Dropping a database with active connections
- Connection to the cluster fails

### Template databases for fast test isolation

PostgreSQL's `CREATE DATABASE … TEMPLATE` mechanism clones an existing database
via a filesystem-level copy, completing in milliseconds regardless of schema
complexity. This is significantly faster than running migrations on each test
database.

<!-- tested-example: guide-template-clone -->

```rust,no_run
use pgtestkit::TestCluster;

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = TestCluster::new()?;

    // Create a template database and apply migrations
    cluster.create_database("my_template")?;
    // ... run migrations on my_template ...

    // Clone the template for each test (milliseconds vs seconds)
    cluster.create_database_from_template("test_db_1", "my_template")?;
    cluster.create_database_from_template("test_db_2", "my_template")?;
    Ok(())
}
```

Template helpers live on `TestClusterConnection` and are also exposed on
`TestCluster` for convenience. Use unique database names. The examples combine
a process ID, current timestamp, and atomic counter to reduce collisions
between parallel tests and with databases retained from earlier runs.

The `ensure_template_exists` method provides concurrency-safe template creation
with per-template locking to prevent race conditions when multiple tests try to
initialize the same template simultaneously. The per-name lock is held while
the template is created and while the setup callback runs. A caller that
creates the template returns success only after its setup completes; a caller
that finds the template already present accepts it as-is without rerunning
setup or verifying that setup ever completed. As described below, a failed
rollback can leave a partial template that later callers accept in this way.

If setup fails after the helper created the template, the helper makes one
rollback attempt by dropping the partial template. A successful rollback
returns the original setup error, or resumes a setup panic. A failed rollback
returns a combined error that describes both failures and does not resume a
setup panic.

Rollback uses PostgreSQL's `DROP DATABASE`, which PostgreSQL refuses while the
template has active connections. A failed rollback can therefore leave the
partial template in place, and later calls treat it as already existing without
rerunning setup. When such a template must not be reused, drop it explicitly or
choose a different template name. Errors and unwinds release the per-name lock
in every case.

<!-- tested-example: guide-ensure-template -->

```rust,no_run
use pgtestkit::TestCluster;

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = TestCluster::new()?;

    // Only creates and migrates if the template doesn't exist
    cluster.ensure_template_exists("migrated_template", |db_name| {
        // Run migrations on the newly created database
        // e.g., diesel::migration::run(&mut conn)?;
        Ok(())
    })?;

    // Clone for the test
    cluster.create_database_from_template("test_db", "migrated_template")?;
    Ok(())
}
```

The setup callback returns `BootstrapResult<()>`. Convert a migration error by
wrapping it in a report rather than formatting it into a message, so that its
type and source chain survive. This needs `color-eyre` among the project's
dependencies; `thiserror` here stands for whatever defines the migration error.

<!-- tested-example: guide-template-error-source -->

```rust,no_run
use pgtestkit::{BootstrapError, TestCluster};

#[derive(Debug, thiserror::Error)]
#[error("migration {version} failed")]
struct MigrationError {
    version: u32,
}

fn migrate(_database: &str) -> Result<(), MigrationError> {
    Err(MigrationError { version: 3 })
}

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = TestCluster::new()?;
    let outcome = cluster.ensure_template_exists("migrated_template", |database| {
        migrate(database).map_err(|error| BootstrapError::from(color_eyre::Report::new(error)))
    });

    if let Err(error) = outcome {
        let report = error.into_report();
        let cause = report.downcast_ref::<MigrationError>();
        assert!(cause.is_some_and(|migration| migration.version == 3));
    }
    Ok(())
}
```

The failed callback still triggers the rollback described above, which attempts
to drop the partial template and can fail while a connection to it is open.

For versioned template names that automatically invalidate when migrations
change, use the `hash_directory` helper to generate a content-based hash:

<!-- tested-example: guide-hash-directory -->

```rust,no_run
use pgtestkit::test_support::hash_directory;

fn main() -> pgtestkit::BootstrapResult<()> {
    let hash = hash_directory("migrations")?;
    let template_name = format!("template_{}", &hash[..8]);
    // Template name changes when any migration file changes
    Ok(())
}
```

When a project already tracks a migration version, include it in the template
name instead (for example, `format!("template_v{SCHEMA_VERSION}")`). This keeps
template invalidation explicit without hashing the migration directory.

### Performance comparison

The following table reports approximate benchmark results from one development
test environment. Treat the timings as environment-dependent guidance rather
than guaranteed performance figures.

| Approach                       | Bootstrap | Per-test overhead | Isolation |
| ------------------------------ | --------- | ----------------- | --------- |
| Per-test `TestCluster`         | Per test  | 20–30 seconds     | Full      |
| Shared cluster, fresh database | Once      | 1–5 seconds       | Database  |
| Shared cluster, template clone | Once      | 10–50 ms          | Database  |

_Table 4: Performance comparison for test isolation approaches._

**When to use each approach:**

- **Per-test cluster (`test_cluster` fixture):** Use when tests modify
  cluster-level settings, require specific PostgreSQL versions, or need
  complete isolation from other tests.
- **Shared cluster with fresh databases:** Use when tests need database-level
  isolation but can share the same cluster. Suitable when migration overhead is
  acceptable.
- **Shared cluster with template cloning (`shared_test_cluster` fixture):** Use
  for maximum performance when tests only need database-level isolation.
  Requires upfront template creation, but reduces per-test overhead by orders
  of magnitude.

### Database cleanup strategies

Databases created directly with `create_database` in a shared cluster remain
present for the process lifetime unless explicitly dropped; cluster shutdown
does not drop them individually. This can consume disk space during a run and
cause name collisions if names are reused. At process exit, the hook attempts
to stop the first registered cluster and handles directories according to
`CleanupMode`; databases in a preserved data directory remain on disk. Use
unique per-test database names. Close clients and drain connection pools before
cleanup: `drop_database` fails if the database is missing or has active
connections. `TemporaryDatabase` provides best-effort implicit cleanup when its
guard leaves scope.

**Explicit cleanup:** Drop databases after each test to reclaim disk space and
prevent name collisions:

<!-- tested-example: guide-explicit-cleanup -->

```rust,no_run
use pgtestkit::fixtures::shared_cluster;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static DB_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn unique_database_name() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let id = DB_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("shared_db_{}_{timestamp}_{id}", std::process::id())
}

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = shared_cluster()?;
    let db_name = unique_database_name();
    cluster.create_database(db_name.as_str())?;

    // ... run test ...

    // Close clients and drain pools before cleanup.
    cluster.drop_database(db_name.as_str())?; // Explicit cleanup
    Ok(())
}
```

This explicit cleanup runs only if execution reaches `drop_database`. If the
test returns early or panics after creating the database, it remains in the
shared cluster. Use `TemporaryDatabase` when a cleanup attempt is needed on
scope exit; its implicit drop is best-effort and logs a warning on failure.

### Automatic cleanup with TemporaryDatabase

`TemporaryDatabase` provides automatic per-database cleanup for shared
clusters. The `temporary_database` and `temporary_database_from_template`
methods are available on `TestCluster`, `ClusterHandle`, and
`TestClusterConnection`; they require no feature flag. When a guard goes out of
scope, it attempts to drop its database. A failed implicit drop logs a warning
and does not fail the test. Explicit cleanup through `drop_database()` or
`force_drop()` is single-shot: consuming the guard disarms its implicit drop,
so cleanup is attempted once and the warning applies only to an implicit
cleanup failure. If an explicit cleanup call fails, the database may remain and
the caller must arrange any further cleanup. The guard does not keep the server
alive, and the shared server outlives the guard. It does not generate unique
names, so each test must use a unique name. Close clients and drain connection
pools before cleanup; use `force_drop()` if sessions remain open.

<!-- tested-example: guide-temporary-database -->

```rust,no_run
use pgtestkit::fixtures::shared_cluster;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static DB_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn unique_database_name() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let id = DB_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("shared_db_{}_{timestamp}_{id}", std::process::id())
}

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = shared_cluster()?;
    let db_name = unique_database_name();

    // The guard drops this uniquely named database when it leaves scope.
    let temp_db = cluster.temporary_database(db_name.as_str())?;

    // Use the database
    let url = temp_db.url();
    // ... run queries ...

    // Database is dropped automatically when temp_db goes out of scope
    drop(temp_db);
    Ok(())
}
```

For template-based workflows, use `temporary_database_from_template`:

<!-- tested-example: guide-temporary-database-from-template -->

```rust,no_run
use pgtestkit::TestCluster;

fn main() -> pgtestkit::BootstrapResult<()> {
    let cluster = TestCluster::new()?;

    // Ensure the template exists
    cluster.ensure_template_exists("migrated_template", |_| Ok(()))?;

    // Create a temporary database from the template
    let temp_db = cluster.temporary_database_from_template("test_db", "migrated_template")?;

    // Database is automatically dropped when temp_db goes out of scope
    Ok(())
}
```

**Drop behaviour:**

- `drop_database()` — Explicitly drop the database, failing if connections
  exist. Consumes and disarms the guard so cleanup is attempted once; on error
  the database may remain and the caller must arrange any further cleanup.
- `force_drop()` — Terminate active connections before dropping. Useful when
  connection pools haven't been drained. Consumes and disarms the guard so
  cleanup is attempted once; on error the database may remain and the caller
  must arrange any further cleanup.
- Implicit drop (guard goes out of scope without explicit cleanup) — Best-effort
  drop with a warning logged on failure. A guard consumed by an explicit method
  does not run implicit cleanup again.

## Test backend selection

`PG_TEST_BACKEND` selects the backend used by `bootstrap_for_tests()` and
`TestCluster`. Supported values are:

- unset or empty: `postgresql_embedded`
- `postgresql_embedded`: run the embedded PostgreSQL backend

Any other value triggers a `SKIP-TEST-CLUSTER` error, so test harnesses can
intentionally skip the embedded cluster in mixed environments.

The embedded backend downloads PostgreSQL binaries, initializes the data
directory, and writes to the configured runtime and data paths. It requires
outbound network access. Every lifecycle uses the `pg_worker` helper, found on
`PATH` or selected with `PG_EMBEDDED_WORKER`. On Linux, a root execution
demotes the worker to `nobody`. On macOS, root execution is unsupported and
expected to fail fast; on Windows, the worker runs as the current user.

Troubleshooting guidance:

- If tests skip with `SKIP-TEST-CLUSTER: unsupported PG_TEST_BACKEND`, unset
  `PG_TEST_BACKEND` or set it to `postgresql_embedded`.
- If setup fails, verify `PG_EMBEDDED_WORKER` points to the worker
  binary, or that `pg_worker` is on `PATH`.

## Configuration files

The zero-configuration helpers also read an optional configuration file. With
no explicit selection, `ortho_config` searches the working directory, the home
directory and the platform configuration directories, using the same `PG`
application name as the environment variables. In each it looks for
`pg/config.toml` and then `.pg.toml`.

Set `PG_CONFIG_PATH` to select a file explicitly. A non-empty value is a
required choice: a missing, unreadable, or malformed selected file fails the
load even when a valid `.pg.toml` is also discoverable. An unset or empty
`PG_CONFIG_PATH` selects nothing and leaves automatic discovery in effect. The
selected file and automatic candidates sit below `PG_*` environment variables
in precedence, so a variable overrides a file value.

YAML configuration files are not read in 0.9.1; use TOML or JSON5. Where 0.9.0
would have loaded a YAML file, the load fails and names it. YAML is due to
return once `ortho_config` has a release with a newer parser. The
[v0.9.1 upgrade note](v0-9-1-migration-guide.md) shows what to change.

TOML is always enabled because `ortho_config` 0.12.0 requires it to compile. A
selected file may use JSON5 through the default `json5` feature. A consumer
that sets `default-features = false` turns it off, and then does not inherit
the parser from `pgtestkit` on a shared `ortho_config` 0.12.0 (#531). Cargo
features are additive, so another dependency can still enable either parser.
When a parser is off, automatic discovery ignores the format's candidate files,
and an explicit `PG_CONFIG_PATH` naming such a file fails closed with an error
naming the file. A file may name a parent with `extends`; one chain may contain
at most 64 files, counting the file that starts it. A deeper chain fails
instead of loading without a bound. The failure reaches a caller wrapped in
this crate's configuration error, with the message
`extends chain exceeds the maximum depth of 64 files`; the underlying cause is
`OrthoError::ExtendsDepthExceeded`.

Moving a project from `ortho_config` 0.11.0 to 0.12.0 changes two file-related
behaviours: a broken explicit selection now fails closed instead of falling
back to an automatic candidate, and sibling environment keys merge while a
scalar/object overlap is a configuration error. The
[OrthoConfig v0.12.0 migration guide](ortho-config-v0-12-0-migration-guide.md)
records the full set of changes, and the
[documentation index](ortho-config-docs.md) describes the local copies. The
[v0.9.0 migration guide](v0-9-0-migration-guide.md) lists the actions for an
existing consumer.

## Explicit configuration

The zero-configuration helpers read `PG_*` variables from the process
environment. That is convenient for a single test binary, but it makes the
cluster depend on ambient state: a stray `PG_PORT`, `PG_SUPERUSER`, or
`PG_TEST_BACKEND` in the shell changes the result, and two test modules cannot
ask for different settings in the same process.

`TestBootstrapConfig` resolves that state explicitly. Build one from a
`PgEnvCfg`, optionally add the worker binary, shutdown timeout, and release
URL, then pass it to the `*_with` constructors:

<!-- tested-example: guide-explicit-configuration -->

```rust,no_run
use std::time::Duration;

use pgtestkit::{
    BootstrapResult,
    PgEnvCfg,
    TestBootstrapConfig,
    TestCluster,
};

fn explicit_cluster() -> BootstrapResult<()> {
    let config = TestBootstrapConfig::new(PgEnvCfg {
        superuser: Some("app".to_owned()),
        password: Some("app".to_owned()),
        ..PgEnvCfg::default()
    })
    .with_shutdown_timeout(Duration::from_secs(30))
    .with_releases_url("https://github.com/theseus-rs/postgresql-binaries");

    let cluster = TestCluster::new_with(config)?;
    drop(cluster);
    Ok(())
}
```

The release URL selects among the download sources that `postgresql_archive`
already supports (the Theseus binaries, and the Zonky binaries when that
feature is enabled). It does not register a new source: any other URL passes
the bootstrap's non-empty check but fails with an unsupported-repository error
when a cache miss forces a download.

`bootstrap_for_tests_with(config)` is the corresponding bootstrap helper, and
`TestCluster::new_split_with(config)` returns the handle/guard pair directly.
Both accept anything convertible into `TestBootstrapConfig`, so a `PgEnvCfg`
can be passed without wrapping it. With the `async-api` feature,
`TestCluster::start_async_with(config)` and
`TestCluster::start_async_split_with(config)` mirror the async constructors.

The explicit path deliberately does not read `PG_TEST_BACKEND`, does not call
`PgEnvCfg::load()`, and ignores `PG_EMBEDDED_WORKER` and
`PG_SHUTDOWN_TIMEOUT_SECS`. Every `PgEnvCfg` field set on the supplied value
wins over the environment; fields left at their defaults keep the built-in
defaults. Supplying a worker binary validates it exactly as the ambient path
does, and supplying no worker binary falls back to `PATH` discovery. An
explicit shutdown timeout must be between one and 600 seconds; the default is
15 seconds.

### Injecting an environment

For a test that needs its own environment, use the `MapEnv` type re-exported
through `pgtestkit::ortho_config`. The environment-aware constructors read
variables from this source in place of the process environment. The worker
receives the prepared environment in its request. Two clusters can therefore
use different settings without changing the caller's environment.

<!-- tested-example: guide-injected-source -->

```rust,no_run
use std::sync::Arc;

use pgtestkit::ortho_config::MapEnv;
use pgtestkit::{BootstrapResult, TestCluster};

fn start_cluster() -> BootstrapResult<TestCluster> {
    let source = MapEnv::new()
        .with_var("TZ", "UTC")
        .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    TestCluster::new_with_env(Arc::new(source))
}
```

`PgEnvCfg::load_with_env`, `run_with_env`, `bootstrap_for_tests_with_env`,
`TestCluster::new_with_env` and `TestCluster::new_split_with_env` take an
`Arc<E>` so configuration discovery can scan the supplied environment. With
`async-api`, use `TestCluster::start_async_with_env` or
`TestCluster::start_async_split_with_env`. To convert an existing `PgEnvCfg`,
pass a borrowed source to `to_settings_with_env` or
`to_settings_for_tests_with_env`.

With explicit configuration, pass the config and a borrowed
`&dyn ortho_config::EnvSource` to `bootstrap_for_tests_with_config_and_env`,
`TestCluster::new_with_config_and_env` or
`TestCluster::new_split_with_config_and_env`. The async equivalents are
`TestCluster::start_async_with_config_and_env` and
`TestCluster::start_async_split_with_config_and_env`. These constructors keep
the explicit configuration and read the following remaining inputs from the
supplied source. The plain `*_with(config)` variants read them from the process
environment.

| Input                     | When it is read                                                    |
| ------------------------- | ------------------------------------------------------------------ |
| `PG_EMBED_DURABLE`        | converting the `PgEnvCfg` into settings for a test bootstrap       |
| `TZ`, `TZDIR`             | preparing the cluster environment                                  |
| `PATH`                    | discovering the worker binary when no explicit worker is supplied  |
| binary cache fallbacks    | resolving the cache directory when `binary_cache_dir` is unset     |
| extension cache fallbacks | resolving the cache directory when `extensions_cache_dir` is unset |
| `PG_EMBED_ORPHAN_WATCHER` | starting the cluster                                               |

_Table 5: Environment inputs used alongside explicit configuration._

Privilege detection still uses the host identity. Upstream
`Settings::default()` can also consult the home and current directories.

<!-- tested-example: guide-injected-explicit -->

```rust,no_run
use pgtestkit::ortho_config::MapEnv;
use pgtestkit::{
    BootstrapResult,
    PgEnvCfg,
    TestBootstrapConfig,
    TestCluster,
    bootstrap_for_tests_with_config_and_env,
};

fn injected_cluster() -> BootstrapResult<()> {
    // The explicit config supplies the worker directly. The explicit path
    // deliberately ignores `PG_EMBEDDED_WORKER`, so an injected variable would
    // not select it.
    let config = TestBootstrapConfig::new(PgEnvCfg {
        superuser: Some("app".to_owned()),
        ..PgEnvCfg::default()
    })
    .with_worker_binary("/usr/local/bin/pg_worker");
    let env = MapEnv::new().with_var("TZ", "UTC");

    let bootstrap = bootstrap_for_tests_with_config_and_env(config.clone(), &env)?;
    let cluster = TestCluster::new_with_config_and_env(config, &env)?;
    let _ = bootstrap;
    drop(cluster);
    Ok(())
}
```

See [migration task 6](v0-9-0-migration-guide.md#6-inject-environment-changes)
for how to replace process-wide overrides.

### Shared clusters with explicit configuration

`fixtures::shared_cluster_handle_with(config)` initializes the process-wide
shared cluster from an explicit configuration. The singleton is still shared:
the first successful or failed initialization decides the result for the whole
process.

A call made through `shared_cluster_handle()` always reuses the cached result,
whatever initialized it. A call made through `shared_cluster_handle_with()`
reuses the cached result only when the singleton was initialized with an equal
`TestBootstrapConfig`; otherwise it returns a configuration error that names
the conflict without echoing configuration values. Initialize the shared
cluster once, or use a separate process, when tests need different explicit
configurations.

<!-- tested-example: guide-shared-explicit-configuration -->

```rust,no_run
use pgtestkit::{
    PgEnvCfg,
    TestBootstrapConfig,
    fixtures::shared_cluster_handle_with,
};

fn main() -> pgtestkit::BootstrapResult<()> {
    let config = TestBootstrapConfig::new(PgEnvCfg::default());
    let handle = shared_cluster_handle_with(config)?;
    assert!(handle.database_exists("postgres")?);
    Ok(())
}
```

### Shared clusters from a supplied environment

Tests must not change the process environment, so a shared cluster that needs
other values takes them as a source. `fixtures::shared_cluster_handle_in(env)`
reads its settings from `env`, and
`fixtures::shared_cluster_handle_with_config_in(config, env)` takes them from
`config` and reads the remaining inputs from `env`.

<!-- tested-example: guide-shared-injected-environment -->

```rust,no_run
use pgtestkit::fixtures::{injected_env_with, shared_cluster_handle_in};

fn main() -> pgtestkit::BootstrapResult<()> {
    let env = injected_env_with([("PG_MAX_CONNECTIONS", Some("40"))]);
    let handle = shared_cluster_handle_in(env)?;
    assert!(handle.database_exists("postgres")?);
    Ok(())
}
```

`fixtures::injected_env()` copies the process values, and
`fixtures::injected_env_with()` also sets or, with `None`, removes some. Both
stage the worker binary found for the test binary as `PG_EMBEDDED_WORKER`,
unless an override names that variable. An empty `MapEnv` stages nothing.

The two functions read different things:

- `shared_cluster_handle_in` reads the `PgEnvCfg` settings, such as `PG_PORT`,
  and `.pg.toml`. It takes the worker from `PG_EMBEDDED_WORKER`, then
  `pg_worker` on `PATH`, and the shutdown timeout from
  `PG_SHUTDOWN_TIMEOUT_SECS`. It also reads `PG_TEST_BACKEND`.
- `shared_cluster_handle_with_config_in` reads none of those settings;
  `config` supplies them and the shutdown timeout. It takes the worker from
  `with_worker_binary`, then `pg_worker` on `PATH`.
- Both read the home, cache and time zone locations, `PG_EMBED_DURABLE`,
  `PG_EMBED_ORPHAN_WATCHER` and `PG_BINARY_CACHE_DIR`.

With an explicit configuration, pass `injected_env().get("PG_EMBEDDED_WORKER")`
to `with_worker_binary` to use the staged worker.

Both functions share the singleton behind `shared_cluster_handle()`, which is
separate from the one behind `shared_cluster()`. A singleton lasts for one
process, and `cargo nextest` runs every test in its own process, so nothing is
reused between nextest tests.

The first initialization decides the cluster. A later call to either function
reuses the result, success or failure, only if it would read the same values:

- Variables bootstrap does not read, including `PG_*` names that are not
  settings, never count. `PATH` counts only through the worker found on it.
- A different value returns a configuration error that names the variables and
  not their values. It also says so if the first attempt failed.
- `shared_cluster_handle_with_config_in` also needs an equal configuration.
- After an explicit configuration initializes the cluster,
  `shared_cluster_handle_in` returns an error.

`shared_cluster_handle()` and `shared_cluster_handle_with()` supply no
environment, and behave as described above.

### Binary cache and release sources

The binary cache is keyed by the resolved `PostgreSQL` version inside
`binary_cache_dir`. The release source URL is not part of the key. Two release
sources that publish the same version therefore share one cache entry, and the
first download wins. When tests must not share binaries across sources, give
each source its own `binary_cache_dir` in the explicit `PgEnvCfg`.

## Test clusters are non-durable by default

A cluster started for a test is thrown away, so it does not pay for durability.
`TestCluster`, `shared_cluster_handle()` and `bootstrap_for_tests()` run
`initdb --no-sync` and start the server with `fsync`, `synchronous_commit` and
`full_page_writes` off. The setup-only `run` function and the `pgtestkit`
binary build clusters meant to outlive the process and keep PostgreSQL's
durable defaults.

- **Why.** `initdb` syncs its whole data directory, and on a loaded or
  shared-disk host that dominated cluster start times: a single `initdb` took
  22 to 137 seconds on one shared filesystem, against under a second without
  the sync (#297). The gain is large on such hosts, including agent hosts and
  local development, and modest on CI runners.
- **Opting out.** Set `PG_EMBED_DURABLE=1` in the environment of the process
  that starts the cluster. That states `fsync = on` explicitly, because the
  embedded server is otherwise always started with `-F`, and leaves the other
  two settings at PostgreSQL's defaults. Only the value `1` opts out.
- **Warning.** A test that depends on durability must opt out. A crash or
  `SIGKILL` of the server can lose or corrupt a non-durable cluster, so a test
  that kills the server and expects committed data to survive, or inspects
  on-disk state after an unclean stop, would pass or fail for the wrong reason.
- **A cold install tree.** When the PostgreSQL binaries are not yet installed,
  `PostgreSQL::setup` installs them and runs `initdb` in one step that cannot
  be split, so the first cluster in a cold root runs the ordinary synced
  `initdb`. Every later cluster, which finds the binaries in place, runs the
  unsynced one.

## Prebuilt extensions

Out-of-tree extensions such as `pgvector` are not part of the Theseus binaries.
Declare them through the environment and the cluster installs digest-verified
prebuilt archives before the server starts:

<!-- tested-example: guide-extensions-environment -->

```bash
export PG_VERSION_REQ="=17.11.0"
export PG_EXTENSIONS="vector"
export PG_EXTENSIONS_MANIFEST="https://github.com/leynos/df12-pg-extensions/releases/download/v1.0.0/manifest.json"
export PG_EXTENSIONS_MANIFEST_SHA256="<digest from manifest.json.sha256>"
```

Extension names can also be parsed through the standard Rust parsing API:

<!-- tested-example: guide-extension-name -->

```rust
use pgtestkit::extensions::ExtensionName;

fn main() -> pgtestkit::BootstrapResult<()> {
    let name: ExtensionName = "vector".parse()?;
    assert_eq!(name.as_str(), "vector");
    assert!("Vector".parse::<ExtensionName>().is_err());
    Ok(())
}
```

`CREATE EXTENSION vector` then works in any database of the cluster, and
`ClusterHandle::installed_extensions()` reports what was installed. The hook
also records cache, download, validation and file counts, plus one terminal
outcome per configured run; [`docs/extensions.md`](extensions.md#metrics) lists
the boundaries. The hook matches the running PostgreSQL major **and minor** and
the compile target, so an archive built for 17.10 does not match a 17.11
server; it fails closed when no verified archive exists and never builds from
source. See [`docs/extensions.md`](extensions.md) for the manifest schema, the
archive rules and the failure modes.

## Bootstrap for test suites

Invoke `pgtestkit::bootstrap_for_tests()` in integration suites when both the
prepared filesystem layout and the resulting settings are needed. The helper
performs the same orchestration as the CLI entry point but returns a
`TestBootstrapSettings` struct containing the final
`postgresql_embedded::Settings` and the environment variables required to
exercise the cluster.

<!-- tested-example: guide-bootstrap-for-tests -->

```rust,no_run
use std::process::Command;

use pgtestkit::{BootstrapResult, bootstrap_for_tests};

/// Preserve the client’s own libpq settings when applying worker defaults.
fn command_for_cluster(program: &str) -> BootstrapResult<Command> {
    let prepared = bootstrap_for_tests()?;
    let mut command = Command::new(program);
    for (key, value) in prepared.environment.to_env() {
        // The worker's raw initdb password file is unsuitable for libpq.
        if key == "PGPASSFILE" {
            continue;
        }
        match value {
            Some(value) => command.env(&key, value),
            None => command.env_remove(&key),
        };
    }
    Ok(command)
}
```

The example passes the prepared environment to a child process rather than
changing the test process's own. From the 2024 edition, `std::env::set_var` is
`unsafe`, because changing the environment while other threads read it is
undefined behaviour; a child command sidesteps the problem.

The environment returned by `bootstrap_for_tests()` includes deterministic
defaults for `PGPASSFILE`, `HOME`, `XDG_CACHE_HOME`, `XDG_RUNTIME_DIR`, and
`TZ`. When the helper discovers a timezone database (currently on Unix-like
hosts), it includes `TZDIR`. Otherwise it preserves any caller-provided value
so platform-specific defaults remain available. If the system timezone database
is missing, the helper returns an error advising the caller to install `tzdata`
or set `TZDIR` explicitly, making the dependency visible during test startup
rather than when PostgreSQL launches.

`bootstrap_for_tests()` also inserts a small set of PostgreSQL server
configuration entries into `bootstrap.settings.configuration` to minimize
background and parallel worker processes for ephemeral test clusters. Suites
that need different behaviour can override these values by mutating the
configuration map before starting the cluster.

## Prepare a cluster from the command line

The `pgtestkit` binary prepares a cluster from a shell without starting a
server. Use it to stage PostgreSQL before handing control to less-privileged
workers, or to [warm the caches](#warm-the-caches-before-the-tests-run) in a CI
step so the tests need no network.

The `pgtestkit` command needs `pg_worker` as much as a test does: install it on
`PATH`, or set `PG_EMBEDDED_WORKER` to its absolute path, even when the command
only prepares a cluster.

Tagged releases publish both CLI binaries, `pgtestkit` and `pg_worker`, in
`cargo binstall` archives for:

| Operating system | Targets                                                 |
| ---------------- | ------------------------------------------------------- |
| Linux            | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` |
| macOS            | `aarch64-apple-darwin`, `x86_64-apple-darwin`           |
| Windows          | `x86_64-pc-windows-msvc`                                |

_Table 6: Host release targets for tagged `cargo binstall` archives._

Install the host release with:

<!-- tested-example: guide-binstall -->

```bash
cargo binstall pgtestkit
```

1. Choose directories for the staged PostgreSQL distribution and the cluster’s
   data files. They must be writable by the invoking account on non-root runs
   or by `nobody` on root runs. On Unix, existing target directories whose
   modes are reapplied on non-root runs must also be owned by the invoking
   account, unless the process holds a capability such as `CAP_FOWNER` that
   permits the mode change. On Unix, each run reapplies the target modes; on
   Windows no Unix modes are applied. Only the root-to-`nobody` path changes
   directory ownership.

2. For a fresh cluster, read a strong, unique password without echoing it:

   <!-- tested-example: guide-cli-read-password -->

   ```bash
   IFS= read -rs PG_PASSWORD
   printf '\n'
   ```

   Then export the configuration:

   <!-- tested-example: guide-cli-export-configuration -->

   ```bash
   export PG_VERSION_REQ="=16.4.0"
   export PG_RUNTIME_DIR="/var/tmp/pg-embedded-setup-it/install"
   export PG_DATA_DIR="/var/tmp/pg-embedded-setup-it/data"
   export PG_SUPERUSER="postgres"
   if [ -z "${PG_PASSWORD:+set}" ]; then
     : "${PG_PASSWORD:?Set PG_PASSWORD externally to a strong, unique password}"
   fi
   export PG_PASSWORD
   # If the guard fails, stop here. Do not run step 3 until PG_PASSWORD is set.
   ```

   This walkthrough initializes a fresh cluster and requires a strong, unique
   `PG_PASSWORD` supplied by the caller, for example from a password manager or
   a random generator. The value must be set before the guard runs. The guard
   tests only whether the value is set: it does not print the value, and it
   does not expose the password to `set -x` traces. It fails with the message
   shown when the value is unset or empty. If the guard fails, stop before step
   3 rather than continuing with the variable unset.

   For an existing cluster, skip the password entry, the guard, and the
   `export PG_PASSWORD` line. Run `unset PG_PASSWORD` to reuse the password
   stored in `<install>/.pgpass`. A `password` supplied by a configuration file
   also counts as explicit, so remove it as well before relying on the stored
   password. To use the original password explicitly, read it with
   `IFS= read -rs PG_PASSWORD`, then run `export PG_PASSWORD`. A value left
   exported overrides the stored password and can cause authentication to fail.

   With no base root configured, an unset leaf is derived under
   `/var/tmp/pg-embed-{uid}` on Linux, Android, FreeBSD, OpenBSD and DragonFly
   BSD, one tree per user that every project on the host shares. Supply a base
   root (`PG_EMBED_ROOT` or the `embed_root` configuration-file key) to give a
   project or a test run its own tree (`<root>/install` and `<root>/data`); the
   two leaf settings still win when set. A derived `<root>/data` holds one
   directory per test-cluster bootstrap, so concurrent test processes can share
   one root; the setup-only `run` and CLI keep `<root>/data` itself (see
   "Per-cluster data directories" below). On macOS and Windows there is no
   per-user default tree: when no source supplies a base root, the
   `postgresql_embedded` defaults apply; when one does, each leaf that has no
   explicit override is derived from it.

   If no configuration source supplies a version requirement, the helper
   accepts any release, so upstream's newest listed release wins when the
   helper must consult upstream. A matching binary-cache entry is used first,
   and without a requirement it can be an older release. Set `PG_VERSION_REQ` or
   `version_req` in a configuration file to a semver requirement to choose a
   specific release. When an installation directory contains version-named
   subdirectories, the highest version matching that requirement is selected;
   non-matching versioned directories are ignored. If a matching binary-cache
   entry is copied successfully, the helper uses that versioned copy instead of
   an existing direct installation. Otherwise, a direct installation containing
   `bin/` is reused as-is, without checking it against that requirement.

   The diagram shows how subdirectories are filtered and ordered: directories
   without `bin/` are ignored, non-semver names remain as lexical fallbacks,
   and versioned directories must satisfy the requirement before the highest
   eligible candidate is selected.

   <!-- tested-example: guide-installation-selection-diagram -->

   ```mermaid
   flowchart TD
       accTitle: PostgreSQL installation directory selection
       accDescr: Filter by bin/ and VersionReq; keep lexical fallbacks, then sort and select the highest candidate.
       A[Scan installation subdirectories] --> B{Directory has bin/}
       B -- No --> X[Ignore directory]
       B -- Yes --> C{Semver name?}
       C -- No --> D[Keep as lexical fallback]
       C -- Yes --> E{VersionReq accepts version?}
       E -- No --> X
       E -- Yes --> F[Keep eligible version]
       D --> G[Sort candidates]
       F --> G
       G --> H[Select highest eligible candidate]
   ```

   _Figure 1: Installation subdirectories are filtered by `bin/` and the
   version requirement, then sorted to select the highest eligible candidate._

   Releases before 0.7.0 failed on named time zones with PostgreSQL 18.6.1 and
   later, because their archive dependency dropped the hard-linked time-zone
   files. 0.7.0 extracts them. From 0.9.1, a cache entry that an older release
   filled is repaired rather than served. A stale installation directory may
   need deleting by hand; see
   [binary cache troubleshooting](cache.md#cache-entries-and-stale-time-zone-data).

   Test clusters default `max_connections` to 20 (a `postgres` container
   defaults to 100); set `PG_MAX_CONNECTIONS` when parallel test runners need
   more. The override applies to setup-only `run()` and CLI bootstraps as well
   as test bootstraps, and values below 4 are rejected because PostgreSQL keeps
   three connection slots for superusers below `max_connections`.

   Optionally set `PG_SHUTDOWN_TIMEOUT_SECS` to override the 15-second drop
   budget. The helper accepts values between `1` and `600` seconds and reports
   an error when the override falls outside that range or cannot be parsed.

3. Run the installed helper (`pgtestkit`). The command reuses an
   available installation or downloads the selected PostgreSQL release when
   needed. It ensures the directories exist and applies Unix modes of `0755` to
   the installation directory and its `cache` child, and `0700` to its `run`
   child and the data directory. On Unix, both supported privilege flows
   reapply these modes. On Windows, Unix modes are skipped, and the helper does
   not set or change ACLs. New directories normally inherit inheritable ACL
   entries from their parent; if none apply, Windows uses the creator token's
   default DACL. The helper reuses an existing data directory when it contains
   a completed cluster; otherwise, it initializes the cluster with the provided
   credentials via `initdb`. The root-to-`nobody` worker treats the directory
   as set up when it exists, contains `PG_VERSION`, and the installation
   reports a status other than not-installed; otherwise, it removes a non-empty
   directory that lacks `global/pg_filenode.map` before initializing. A
   non-root run with an invalid non-empty directory fails and leaves it for
   manual cleanup. The PostgreSQL server is **not** started — the installation
   is left ready for subsequent use by `TestCluster` or other tools.
   Invocations that begin as `root` prepare directories for `nobody` before the
   worker drops privileges for PostgreSQL lifecycle commands. Only this
   root-to-`nobody` path changes ownership, and it repeats those ownership
   fix-ups on every call.

4. Pass the resulting paths and credentials to the test suite. Direct
   `postgresql_embedded` usage after the setup step can reuse the staged
   binaries and data directory without needing `root`.

## Reusing an existing cluster

When the data directory already holds a cluster (its `PG_VERSION` marker is
present) and `PG_PASSWORD` is not set, the bootstrap reads the superuser
password back from the selected cluster's password file, which `initdb` was
given, instead of generating a fresh one, so connections to the reused cluster
succeed. For an explicit `PG_DATA_DIR`, and for a setup-only `run()`/CLI
bootstrap with a derived root, that file is `<install>/.pgpass`. For a
derived-root test bootstrap it is `<root>/data/<name>.pgpass`. See
[Password-file locations](#password-file-locations) for the full list. If the
selected file is missing, unreadable, or empty the bootstrap fails and names
the data directory and the file: set `PG_PASSWORD` to the password that
initialized the cluster, or remove the stale cluster. An explicit `PG_PASSWORD`
always wins.

An explicit password short-circuits the whole check: the password file is not
read at all, so setting `PG_PASSWORD` is a working escape from a cluster whose
stored file has been lost.

When the data directory holds no cluster, the selected password file, left by
an earlier, reaped cluster, is removed before the new cluster is initialized.
Since 0.6.1 this applies whether or not `PG_PASSWORD` is set. `initdb` reads
that file, so a stale one used to give the fresh cluster the old password while
the bootstrap reported a new one, and every process after the first in a
persistent install root (`PG_EMBED_ROOT`, or the default per-user root) failed
with `password authentication failed`. Under `cargo nextest`, where each test
is its own process, that was every test but the first. A stale path that cannot
be removed fails the bootstrap with `ClusterPasswordUnreadable` rather than
letting `initdb` read it.

With an explicit `PG_DATA_DIR`, the password file belongs to the install tree,
not to a data directory, so an install tree serves one such cluster at a time.
Point two clusters at one `PG_RUNTIME_DIR` with different `PG_DATA_DIR` values
and a fresh cluster in the second data directory removes the file the first
cluster's reuse depends on. Before 0.6.1, the fresh cluster was instead
initialized with the first cluster's password, and nobody could log in to it.
Give each cluster its own install root, for example its own `PG_EMBED_ROOT`, or
set `PG_PASSWORD` for both.

A failed connection to the admin database keeps the driver's error in the
chain, and the message names its cause, for example
`failed to connect to admin database: db error: FATAL: password authentication
failed for user "postgres"`
rather than a bare `db error`.

The file itself must be a regular file of no more than 4 KiB. The bootstrap
opens it once and takes both its type and its size from that one handle, so a
path replaced after a check cannot redirect the read. A FIFO, a directory, or
any other non-regular file is refused rather than waited on: the Unix open
carries `O_NONBLOCK`, so a FIFO with no writer returns at once and is then
rejected for its type. A file longer than the cap is refused without being
read. Both refusals return `ClusterPasswordUnreadable`, the error an unreadable
file returns.

Probing the data directory fails loudly as well. Only a missing `PG_VERSION`
marker means there is no cluster; a permission error, or any other failure to
read that marker, returns `ClusterPasswordUnreadable` rather than reporting no
cluster, so a data directory that is temporarily unsearchable cannot be
mistaken for a fresh one and started with a new password.

Three items at the crate root expose the same logic to a consumer that manages
its own `Settings`.

| Item                      | Purpose                                                                                                                                                                                                                                                                                                |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `stored_cluster_password` | Query. Given the data directory and the password file, returns `Ok(None)` when the data directory holds no cluster, `Ok(Some(password))` when it does, and an error when the data directory cannot be probed or when the file is missing, unreadable, empty, not a regular file, or larger than 4 KiB. |
| `reuse_existing_password` | Command. Takes the same two paths plus the mutable `Settings` and whether the caller supplied a password, aligns `settings.password` with the cluster on disk, and returns the outcome.                                                                                                                |
| `PasswordReuseOutcome`    | The bounded outcome of a successful call: `Reused`, `ExplicitPassword`, or `NoCluster`. Each is also an `outcome` label of the `password_reuse` tracing event, which carries four further labels for the failures.                                                                                     |

_Table 7: Password-reuse API._

`reuse_existing_password` emits a warning-level `password_reuse` event on every
failure branch before the error is returned, labelled `probe_failed`,
`missing_file`, `unreadable_file`, or `empty_file`. A failure returns an error
rather than a `PasswordReuseOutcome`, so those four labels appear only in the
event: the field accepts all seven values, the returned enum carries the three
successes. No password is ever a label. `stored_cluster_password` emits nothing
at all: it is a query, so a caller that wants the event calls the command. The
command also records a metric; see [Metrics](#metrics).

## Per-cluster data directories

**Layout change since 0.6.1.** When the data directory is derived from a root,
`PG_EMBED_ROOT` or the per-user default, a derived-root test bootstrap, meaning
one through `bootstrap_for_tests()` or a `TestCluster` constructor, gives each
cluster a data directory of its own under the root. This lets concurrent
processes, such as `cargo nextest` running one process per test, each bootstrap
a working cluster in one root. Up to 0.6.0 they shared one directory, and every
process but the first failed with `pg_ctl: another server might be running`.

|                | 0.6.0 and earlier        | 0.6.1 and later             |
| -------------- | ------------------------ | --------------------------- |
| Data directory | `<root>/data`            | `<root>/data/<name>/`       |
| Password file  | `<root>/install/.pgpass` | `<root>/data/<name>.pgpass` |
| Liveness lock  | none                     | `<root>/data/<name>.lock`   |

_Table 8: Data layout under a derived root, for a derived-root test bootstrap._

The 0.6.0 password-file entry assumes `PG_RUNTIME_DIR` is unset. When set,
`PG_RUNTIME_DIR` selects the install tree; see
[Password-file locations](#password-file-locations).

The "0.6.1 and later" column applies to a derived-root test bootstrap only. A
setup-only `run()`/CLI bootstrap keeps the 0.6.0 arrangement of the first
column, so its data directory stays at `<root>/data`.

`<name>` is `<pid>-<nanoseconds>-<counter>`, unique to each cluster. The
install tree, `<install>`, is still shared; it is `<root>/install` unless
`PG_RUNTIME_DIR` or the configuration file's `runtime_dir` selects another
installation directory. A cluster left directly in `<root>/data` by an earlier
release, or by a setup-only `run()`/CLI bootstrap, is not used by a
derived-root test bootstrap, and the bootstrap logs a warning naming it; it can
be deleted once the cluster is no longer needed.

- **Explicit `PG_DATA_DIR` is unchanged.** Setting it keeps a single data
  directory at that path, with its password file at `<install>/.pgpass`, and
  skips everything below.
- **Clean-up.** Each process holds a kernel lock on its cluster's `.lock` file
  until it exits. The next bootstrap in the root removes every cluster whose
  lock it can take, which are those whose process has gone, however it ended. A
  reused process ID cannot fool this, because the held lock decides, not the
  ID. A cluster whose data directory is removed while its process lives, for
  example by `TestCluster`'s drop, leaves its `.lock` and `.pgpass` files until
  the process exits.
- **Orphaned servers.** If a test process dies abruptly, its `postgres`
  server can outlive it. Before removing a dead cluster's directory, the
  bootstrap reads its `postmaster.pid`. A live process counts as that cluster's
  server only if it is a `postgres` serving that directory (its working
  directory is the cluster's, read from `/proc` on Linux and with `lsof`
  elsewhere), so a recycled process ID that now belongs to another database is
  left alone. The bootstrap stops the server the way `pg_ctl stop -m immediate`
  does, and removes the directory only after the server has exited. A server it
  cannot stop, or cannot confirm, keeps its directory, and a warning is logged.
- **`run` and the binary keep one directory.** The setup-only `run` function
  and the `pgtestkit` binary initialize a cluster to be used after they exit,
  so they keep the derived `<root>/data` directory as in 0.6.0 rather than
  taking a slot that the next bootstrap would sweep. A `TestCluster` in the
  same root claims a slot of its own and does not reuse it; set `PG_DATA_DIR`
  to share one directory.
- **`CleanupMode::Full` shares the install tree.** Clusters run side by side
  from one install tree, so a full clean-up removes it only when no other
  cluster in the root is running from it. Otherwise it removes just its own
  data directory. The check and the removal hold a guard file, `.claim-guard`,
  that new clusters wait on when claiming a directory.
- **A killed owner's server is stopped at once (Linux).** A test process
  killed by `SIGKILL` or the out-of-memory killer runs no destructor, and the
  `postgres` it started would keep running until the next bootstrap's sweep. So
  before each start the library spawns a detached watcher,
  `setsid flock <slot.lock> sh -c <script>`, that waits for the kernel to
  release the owner's slot lock and then sends `SIGQUIT` to the server, but
  only if the process in `postmaster.pid` is named `postgres` and its working
  directory is the cluster's. A stale file naming a recycled process ID is left
  alone. The watcher is skipped where `setsid` or `flock` is missing, as on
  macOS, where the sweep is the only reclaim; a stopped cluster ends its own
  watcher. Set `PG_EMBED_ORPHAN_WATCHER=off` in a process to keep it from
  starting watchers, for example to test the sweep alone.
- **Setup turns.** Clusters sharing an install tree take turns populating it,
  under a lock on `<install>/.pg-embed-setup.lock`, so a cold root is set up
  once rather than raced. Once the tree is populated, clusters initialize and
  start in parallel; only the brief copy of cached binaries is serialized.
  Clusters that declare extensions retake the lock while the extensions are
  installed, so that step is also serialized.

### Password-file locations

The password file that `initdb` was given, and that the bootstrap reads back on
reuse, depends on the layout. `<install>` is the resolved install tree. Under a
derived root it is `<root>/install`, unless `PG_RUNTIME_DIR` or the
configuration file's `runtime_dir` selects another installation directory. On
macOS and Windows, when neither `PG_EMBED_ROOT` nor the configuration file's
`embed_root` is set, `<install>` is the upstream default install tree unless
`PG_RUNTIME_DIR` or `runtime_dir` is set. For example, `PG_EMBED_ROOT=/r` and
`PG_RUNTIME_DIR=/custom` give the setup-only password file `/custom/.pgpass`.

- **Explicit `PG_DATA_DIR` or configuration `data_dir`.** The password file is
  `<install>/.pgpass`.
- **Setup-only `run()`/CLI bootstrap with a derived root.** The password file is
  also `<install>/.pgpass`, because the cluster keeps the `<root>/data`
  directory of 0.6.0.
- **Derived-root test bootstrap**, through `bootstrap_for_tests()` or a
  `TestCluster` constructor. The password file is `<root>/data/<name>.pgpass`,
  beside that cluster's data directory.
- **macOS and Windows test bootstrap with the default data directory.** When
  neither the environment nor the configuration file sets `embed_root` or
  `data_dir`, the bootstrap keeps the upstream default data directory and uses
  `<install>/.pgpass`. `PG_RUNTIME_DIR` or `runtime_dir` can still select the
  install tree.

`bootstrap_for_tests()` returns the selected path in `environment.pgpass_file`.
The prepared environment includes this path as `PGPASSFILE`. `TestCluster`
passes that environment to `pg_worker` for lifecycle operations. Direct callers
pass the values to their own child processes as needed. Neither API changes the
calling process's environment.

The password file contains raw superuser password text for `initdb --pwfile`;
it is not in libpq's `hostname:port:database:username:password` passfile
format. Although the prepared environment includes `PGPASSFILE`, libpq cannot
use that file to supply a password. Use a separate libpq-format passfile and
select it with the `passfile` connection parameter, which overrides
`PGPASSFILE`. For example,
`postgresql://user@localhost:5432/database?passfile=/path/to/libpq.pgpass`
selects that file. See [libpq docs][libpq-connect]. For a `TestCluster`,
`cluster.connection().database_url(database)` returns a URL containing
credentials.

`database_url()` inserts the password without URI percent-encoding. If a
password contains a sequence such as `%20`, libpq decodes it and the URL no
longer supplies the original password. For those passwords, use a connection
string without embedded credentials and a separate libpq-format password file
selected with `passfile` as shown above.

ADR 005 records the design.

## Privilege detection and idempotence

`pgtestkit` detects its effective user ID at runtime. Non-root runs prepare
directories as the invoking user. On supported Unix systems, root runs use a
privileged setup path to prepare directories for `nobody`, then demote the
worker before PostgreSQL lifecycle operations.

| Directory                                           | Non-root on Unix                                                                                                           | Root-to-`nobody` on supported Unix                                                                                                               |
| --------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| Installation directory (`PG_RUNTIME_DIR`)           | The helper preserves existing ownership, creates missing directories as the caller, and reapplies mode `0755` on each run. | The privileged parent assigns ownership to `nobody` and reapplies mode `0755`.                                                                   |
| `PG_RUNTIME_DIR/cache`                              | The helper preserves existing ownership, creates missing directories as the caller, and reapplies mode `0755` on each run. | The privileged parent assigns ownership to `nobody` and reapplies mode `0755`.                                                                   |
| XDG runtime directory (`PG_RUNTIME_DIR/run`)        | The helper preserves existing ownership, creates missing directories as the caller, and reapplies mode `0700` on each run. | The privileged parent assigns ownership to `nobody` and reapplies mode `0700`.                                                                   |
| Data directory (`PG_DATA_DIR` or the selected slot) | The helper preserves existing ownership, creates missing directories as the caller, and reapplies mode `0700` on each run. | The privileged parent assigns ownership to `nobody` and reapplies mode `0700`.                                                                   |
| Immediate parent of a default-derived directory     | The helper preserves existing ownership and mode, and creates missing parents as the caller.                               | For defaults, the privileged parent assigns ownership to `nobody` and reapplies mode `0755`; explicit overrides skip this handoff for that path. |

_Table 9: Directory ownership and mode handling by privilege flow._

On Unix, non-root mode updates require the invoking user to own an existing
target directory, unless the process holds a capability such as `CAP_FOWNER`
that permits `chmod` on it; otherwise they fail. The shared per-cluster
`<root>/data` parent follows the parent row: non-root runs leave an existing
parent's owner and mode alone, while root runs set it to `nobody` with mode
`0755`. When the installation directory is that parent, the installation target
reapplies `0755` in both flows. Per-cluster slot directories follow the
data-directory row. With the persistent layout, `<root>/data` is itself the
data directory and has mode `0700` in both flows.

Only the root-to-`nobody` path reassigns directory ownership. Its installation
walk reassigns ownership of installation descendants on every run. The walk
does not explicitly set modes on descendants; on Linux, `chown` can clear
set-user-ID and set-group-ID bits on executable files. See
[`chown(2)`](https://man7.org/linux/man-pages/man2/chown.2.html). Separate
setup calls reapply mode `0755` to the installation and `cache` directories,
mode `0700` to `run`, and mode `0600` to an existing `PGPASSFILE`, such as
`<install>/.pgpass`. The root path also reassigns ownership of data descendants
for default-derived data paths.

For an explicit data directory (`PG_DATA_DIR` or a configuration-file
`data_dir`), the data-directory setup changes ownership and mode only on the
directory named by that setting; it does not itself walk its descendants. The
installation ownership walk can still reach an explicit data path: if the data
directory is at or below the installation directory, it reassigns ownership of
that directory and its descendants; if the installation directory is below the
data directory, it reassigns ownership of the nested installation subtree.
Other explicit data descendants keep their existing ownership and modes, except
when the installation tree contains a symlink to an entry in the data
directory: the ownership walk calls `chown` on each entry path, and `chown`
follows symlinks, so the target's previous owner becomes `nobody`. The root
path's default-derived parent handoff is the remaining exception: when the base
root lies inside the explicit data directory and the installation path is
default-derived, the handoff gives that root to `nobody` with mode `0755`. The
base root is the configured `embed_root` (`PG_EMBED_ROOT` or a
configuration-file `embed_root`) when supplied, or the
`/var/tmp/pg-embed-{uid}` default for the target user (`nobody` in this flow)
otherwise. The installation path is default-derived when neither
`PG_RUNTIME_DIR` nor a configuration-file `runtime_dir` supplies it; when both
paths are explicit, neither receives a default-parent handoff. Explicit data
descendants must already allow `nobody` to access the files PostgreSQL needs.
Otherwise, setup or lifecycle operations can fail.

The mode rows assume that the data directory is separate from the installation
and its `cache` and `run` children. If a path serves more than one target, the
later mode update wins. For example, if the data directory is the installation's
`cache` child, the cache setup runs after the data setup and leaves that path
at `0755`, which does not meet PostgreSQL's private data-directory requirement.
Keep the data directory separate from `cache`.

Windows always uses the non-root flow. The helper applies no Unix modes and
does not set or change ACLs. New directories normally inherit inheritable ACL
entries from their parent; if none apply, Windows uses the creator token's
default DACL. Existing ACLs remain unchanged. See
[Microsoft's DACL rules](https://learn.microsoft.com/en-us/windows/win32/secauthz/dacl-for-a-new-object)
for details. Use private directories or explicit ACLs when the data or
generated `.pgpass` file contains sensitive information.

On unsupported Unix targets such as macOS, root execution fails fast with a
"privilege drop is not supported on this target" error rather than attempting
the Linux worker path.

The XDG `cache` child stays `0755` so team-mates can inspect extracted binaries
and logs when debugging CI issues. On Unix, the XDG `run` child,
`<install>/run`, is clamped to `0700` so that owner-only access is enforced and
runtime resources get a private location; leaking read or execute access would
let other users interfere with the helper’s cluster lifecycle. It is exported as
`XDG_RUNTIME_DIR`. `postmaster.pid` is in the selected data directory, not in
`run`. The `PGPASSFILE` path is separate from `run` as well: it is
`<install>/.pgpass` in persistent or explicit-data layouts, and
`<root>/data/<slot>.pgpass` in the per-cluster layout. See
[Password-file locations](#password-file-locations).

## Integrating with root-only test agents

When authoring end-to-end tests that exercise PostgreSQL while the harness is
still running as `root`, follow these steps:

- Invoke `pgtestkit` before handing control to less-privileged
  workers. This prepares file ownership, caches the binaries, and records the
  superuser password in a location accessible to `nobody`.
- Export the `PG_EMBEDDED_WORKER` environment variable with the absolute path
  to the `pg_worker` helper binary. The library invokes this helper when it
  needs to execute PostgreSQL lifecycle commands as `nobody`.
- Keep the test process running as `root`; the helper binary demotes itself
  before calling into `postgresql_embedded` so the main process never changes
  UID mid-test.
- The selected password file for an explicit `PG_DATA_DIR`, or for a
  setup-only `run()`/CLI bootstrap with a derived root, is `<install>/.pgpass`.
  For a derived-root test bootstrap it is `<root>/data/<name>.pgpass`. See
  [Password-file locations](#password-file-locations) for the full list. A test
  bootstrap returns its selected path as `PGPASSFILE`, but the file contains
  raw password text for `initdb --pwfile`, not a libpq-format passfile. Libpq
  callers need a separate formatted passfile or a connection URL that contains
  credentials.
- Use the path from the bootstrap that prepared the cluster. Direct callers
  retain the result from that `bootstrap_for_tests()` call and read
  `environment.pgpass_file`; `TestCluster` callers can use
  `cluster.connection().pgpass_file()`. Do not call `bootstrap_for_tests()`
  again to look up a setup-only CLI path: `run()` does not return the bootstrap
  settings, and a test bootstrap can select a different password-file path.
- Provide `TZDIR=/usr/share/zoneinfo` (or the host's correct path) when
  running the CLI. The library helper sets `TZ` automatically and, on Unix-like
  hosts, also seeds `TZDIR` when it discovers a valid timezone database.

## Supported host images and runtime packages

The staged `PostgreSQL` binaries are prebuilt and dynamically linked against
the host's shared libraries. A host that lacks one of them cannot load
`postgres`, and the failure would otherwise surface as an opaque cluster
start-up error. The bootstrap therefore runs a runtime-compatibility preflight
in the normal path, with no opt-in.

### What the preflight checks and when

The preflight asks the host's `ldd` which shared libraries (SONAMEs) the staged
`postgres`, `initdb` and `pg_ctl` cannot resolve, and, after the extension hook
runs, the same for the installed extension libraries (`vector.so`, for example).
`postgresql_embedded` downloads, extracts and runs `initdb` inside a single
`setup()` call, and this crate does not bypass that call. The check therefore
runs at three points:

- Before `Setup`, when a tree is already staged (a binary-cache hit or an
  earlier install). This check precedes `initdb`.
- After a failed `Setup`. On a first download nothing is staged beforehand, so
  `initdb` fails first on an incompatible host. The preflight then inspects the
  freshly staged tree and replaces that opaque failure with the explanation
  below. A first run on an incompatible host therefore fails at `initdb` and is
  then explained. Later runs check before `initdb`, unless a recorded pass
  (below) skips the check.
- After the extension hook, for the extension libraries it installed.

A pass is remembered in a marker file inside the staged installation directory,
keyed by the `PostgreSQL` version, the release URL, the host operating system
release and architecture, and the size and modification time of the loader cache
(`/etc/ld.so.cache`), which installing or removing a library package changes.
A later run on the same host skips the check. The marker never enters the
shared binary cache, so a cache that several hosts or images share is checked
afresh for each installation. A failure is never remembered, and the
explanation of a failed `Setup` always checks afresh. A host that changes
libraries without touching the loader cache is not seen; delete the
`.pg-embed-runtime-ok` file in the installation directory to force a new check.
On a warm run the check costs a single file read; a cold check runs `ldd` three
times, which took about 30 ms in total on the `ubuntu:24.04` container measured
below.

On failure the bootstrap returns a `BootstrapError` whose kind is
`BootstrapErrorKind::RuntimeIncompatible`. Downcast its report to
`RuntimePreflightError` to read the structured fields. The message names each
binary, each missing SONAME, the host operating system from `/etc/os-release`,
the `PostgreSQL` version and the archive source, and gives the two remedies:
run on a supported host image, or point `with_releases_url` at an archive built
for this host. The preflight never symlinks a SONAME and never fetches a
library from another distribution.

Only Linux is checked. On macOS and Windows the preflight is skipped.

### Hosts without `ldd`

The check needs `ldd`. When it cannot run, the bootstrap fails with
`BootstrapErrorKind::RuntimeCheckIndeterminate` rather than passing silently.
The one exception is the explanation of a failed first-download `Setup`: with no
`ldd` the explanation cannot be made, so that run returns the original
`initdb` failure with the same kind, plus a note that the runtime preflight was
unavailable and why. The `libc-bin` package provides `ldd` and is installed on
every Debian and Ubuntu image, so only distroless-style images lack it. Either
install it, or opt out explicitly:

<!-- tested-example: guide-skip-runtime-preflight -->

```rust
use pgtestkit::{PgEnvCfg, RuntimePreflight, TestBootstrapConfig};

fn main() {
    let config = TestBootstrapConfig::new(PgEnvCfg::default())
        .with_runtime_preflight(RuntimePreflight::Skip);
    let _ = config;
}
```

The opt-out is a builder option and not an environment variable.

The preflight arrived in 0.8.0; the
[v0.8.0 migration guide](v0-8-0-migration-guide.md) lists what changed for a
consumer moving from an earlier release.

### Supported host images

| Host image   | Tested archives | Status      | Runtime packages                                                         |
| ------------ | --------------- | ----------- | ------------------------------------------------------------------------ |
| Ubuntu 24.04 | 17.11.0         | Verified    | `libxml2`, `libgssapi-krb5-2`, `libc-bin`                                |
| Ubuntu 26.04 | 18.6.1, 19.0.0  | Verified    | `libc-bin`; the archives bundle `libxml2.so.2` and `libgssapi_krb5.so.2` |
| Ubuntu 26.04 | 17.11.0, 18.6.0 | Unsupported | None available for `libxml2.so.2`; see the known gap below               |

_Table 10: Supported host images, tested archives and runtime packages._

The Ubuntu 24.04 package list came from running the check against the real
staged `PostgreSQL` 17.11.0 `x86_64-unknown-linux-gnu` archive in a bare
`ubuntu:24.04` container (Ubuntu 24.04.5 LTS), measured on 23 November 2026.
The bare image resolved every library except two:

| Unresolved SONAME     | Binary               | Ubuntu 24.04 package |
| --------------------- | -------------------- | -------------------- |
| `libxml2.so.2`        | `postgres`           | `libxml2`            |
| `libgssapi_krb5.so.2` | `postgres`, `initdb` | `libgssapi-krb5-2`   |

_Table 11: Libraries unresolved on a bare `ubuntu:24.04` image._

After `apt-get install libxml2 libgssapi-krb5-2` all three executables
resolved. The remaining SONAMEs (`libssl.so.3`, `libcrypto.so.3`, `libz.so.1`,
`libzstd.so.1`, `liblz4.so.1`, `liblzma.so.5` and the Kerberos support
libraries) are already present on the base image or arrive as dependencies of
those two packages. Developer machines and hosted runner images usually have
both packages already; when one is missing, the preflight names it. The crate's
own integration test (`tests/runtime_preflight.rs`) runs the preflight against
the real archive in Linux CI, where a failure would fail the build.

The same archive also passed the preflight on a Fedora 43 development host,
which provides the same SONAMEs. Other distributions that provide them can run
the archives and the preflight will confirm it, but they are not part of the
verified set.

### Known gap: Ubuntu 26.04

On Ubuntu 26.04, compatibility depends on the archive. For 17.11.0 or 18.6.0,
pin the CI runner to `ubuntu-24.04` and install the packages in Table
10. Ubuntu 26.04 ships `libxml2-16`, which provides `libxml2.so.16`. No package
in its archive provides the `libxml2.so.2` these builds need.

Alternatively, set `PG_VERSION_REQ="=18.6.1"` or `PG_VERSION_REQ="=19.0.0"`, or
set `PgEnvCfg::version_req` to the corresponding requirement. Changing
`with_releases_url` alone leaves the version requirement unchanged. Both
archives bundle `lib/libxml2.so.2` and `lib/libgssapi_krb5.so.2`. Their RUNPATH
(`$ORIGIN:$ORIGIN/../lib`) lets the loader find those libraries relative to the
executables.

On 18 December 2026, a fresh setup with the default version requirement
selected the newest release, 19.0.0, avoiding this gap on `ubuntu-latest`. An
existing installation or binary cache can still select an older archive. Use a
fresh `runtime_dir` and `binary_cache_dir` to test a clean download. When
changing PostgreSQL major versions, use a fresh `PG_DATA_DIR`.

Tests of the `x86_64-unknown-linux-gnu` archives in a bare `ubuntu:26.04`
container (Ubuntu 26.04.1 LTS) covered the following executables only. Check
extensions separately.

- With 17.11.0 and 18.6.0, `ldd` reported both libraries missing for
  `postgres` and only `libgssapi_krb5.so.2` missing for `initdb`. All libraries
  resolved for `pg_ctl`, but runtime preflight failed.
- With 18.6.1 and 19.0.0, `ldd` resolved every library for all three
  executables. The 17.11.1, 17.12.0 and 18.7.0 archives also bundled both
  libraries and passed the same `ldd` checks.

With `tzdata` and `ca-certificates` installed, `pgtestkit` 0.9.0 setup
succeeded for both 18.6.1 and 19.0.0. For 19.0.0, `nobody` ran `initdb` and
started the server. Queries through `psql` returned `PostgreSQL 19.0` and `UTC`.

As of 18 December 2026, theseus-rs publishes one archive per target triple (for
example `postgresql-19.0.0-x86_64-unknown-linux-gnu.tar.gz`, plus a `musl`
variant), with no per-distribution variants and no archive built specifically
for Ubuntu 26.04. This crate does not fork or rebuild archives.

### Pointing `with_releases_url` at an archive built for the host

`TestBootstrapConfig::with_releases_url` selects where archives are downloaded
from (see [Explicit configuration](#explicit-configuration)). An archive built
for a newer host image must:

- carry the same `PostgreSQL` version that the configuration selects, so the
  version pin and the binary cache entry stay valid;
- use the Theseus layout and naming, `postgresql-<version>-<target>.tar.gz`
  with a `.sha256` file beside it, and the same `bin/`, `lib/` and `share/`
  tree;
- keep `lib/` and `share/extension/` where the prebuilt extension hook expects
  them, built for the same `PostgreSQL` major and minor and the same target
  triple, so the pgvector artefact the hook installs still loads; and
- be served from a URL that begins with a repository `postgresql_archive`
  supports (the Theseus repository, or the Zonky repository when that feature
  is enabled). The crate does not register new download sources.

The 18.6.1 and 19.0.0 archives work on Ubuntu 26.04 without a
distribution-specific build (see
[Known gap: Ubuntu 26.04](#known-gap-ubuntu-2604)). When a compatible archive
is available for a host that needs one, pass its repository URL to
`with_releases_url`, and the preflight confirms that the result resolves on the
host before any cluster starts. Because the release URL is not part of the
binary-cache key, give the new source its own `binary_cache_dir` (see
[Binary cache and release sources](#binary-cache-and-release-sources)). Also
choose a fresh `runtime_dir`: an incompatible archive that is already staged in
the old one is checked before any download, so the preflight would report it
again. For a same-major replacement that retains the existing cluster in
`PG_DATA_DIR`, supply the cluster's password when switching installation
directories. Set `PG_PASSWORD` when using `PgEnvCfg::load()`, or set
`PgEnvCfg::password` in explicit configuration. The password file lives in the
installation tree, so the new directory has none and the bootstrap would
otherwise fail with `ClusterPasswordMissing`.

## Transient bootstrap failures in CI

A shared cluster (`shared_cluster()`, `shared_cluster_handle()` and the
fixtures built on them) remembers a failed bootstrap for the rest of its
process. Under `cargo test`, every later test in that binary therefore reports
the same failure. Under `cargo nextest`,
[each test runs in its own process](https://nexte.st/docs/design/how-it-works/)
and bootstraps its own cluster, so a cached failure reaches no other test. Two
measures limit what one network hiccup can fail.

### Bounded retry

Since 0.6.1, a shared cluster retries a bootstrap that fails for a plainly
transient reason:

- an I/O or repository failure while downloading or extracting the
  PostgreSQL archive;
- a lifecycle timeout, such as a slow first start under load;
- an extension archive that could not be downloaded
  (`BootstrapErrorKind::ExtensionArchiveUnavailable`);
- a transient failure reported by `pg_worker` itself, such as an I/O error
  during setup, which crosses the subprocess boundary as exit code 75
  (`TRANSIENT_EXIT_CODE`).

It makes three attempts in all, one and then two seconds apart. A retry is
logged as a `warn` event. If every attempt fails, the error keeps its
`BootstrapErrorKind` and gains `bootstrap failed after 3 attempts`, and that
failure is the one remembered. Any other failure, such as a configuration error
or a version that does not exist, is returned at once without a retry.
`pg_worker` reports transient setup failures for both privilege modes, so a
shared cluster retries them whether it runs as root or unprivileged — unless
the binaries came from the shared binary cache (see below).
`TestCluster::new()` and `TestCluster::new_split()` called directly do not
retry.

A failure on binaries copied from the shared binary cache is treated as
deterministic, apart from a timeout. The cache holds an extracted installation
tree rather than an archive, so a retry would copy the same tree again rather
than download it afresh. This includes a worker-reported transient failure: on
a cache hit it is not retried. Such an error says that the binaries came from
the cache. Remove that version's directory from the cache (see
[`cache.md`](cache.md)) to force a fresh download on the next run. Extension
failures are not affected by the cache hit: they come from the extension hook,
not the cached tree, so they carry no such advice, and an extension archive
that could not be downloaded is still retried.

### Warm the caches before the tests run

Run the `pgtestkit` binary as a CI step before the test runner. It downloads
and verifies the PostgreSQL archive and fills the shared binary cache (see
[`cache.md`](cache.md)). When `PG_EXTENSIONS` is set, it also fills the
extension cache, so the test processes then need no network. Give it throwaway
installation and data directories, and the same cache, version and extension
settings as the test step:

<!-- tested-example: guide-ci-cache-warm -->

```yaml
- name: Warm the PostgreSQL caches
  env:
    PG_VERSION_REQ: "=17.4.0"
    PG_BINARY_CACHE_DIR: ${{ runner.temp }}/pg-binaries
    PG_RUNTIME_DIR: ${{ runner.temp }}/pg-warm/install
    PG_DATA_DIR: ${{ runner.temp }}/pg-warm/data
  run: pgtestkit
- name: Test
  env:
    PG_VERSION_REQ: "=17.4.0"
    PG_BINARY_CACHE_DIR: ${{ runner.temp }}/pg-binaries
  run: cargo nextest run
```

Install the binaries at the version of the library the tests use, for example
with `cargo binstall pgtestkit@<version>`, which installs `pgtestkit` and
`pg_worker` together. The warm step fails without the worker, so keep the two on
`PATH` or set `PG_EMBEDDED_WORKER` on that step. Cache population is best
effort: it is skipped when the cache lock cannot be taken. To prove the tests
will not download, assert that the cache directory holds a complete entry after
the warm step.

## Observability

Set `RUST_LOG=pg_embed::observability=info` to emit tracing spans that describe
privilege drops, directory ownership or permission updates, worker setup, and
the `postgresql_embedded` setup/start/stop lifecycle. The log target keeps
sensitive values redacted: environment changes are rendered as `KEY=set` or
`KEY=unset`, and PostgreSQL settings avoid echoing passwords. Enable
`RUST_LOG=pg_embed::observability=debug` to surface a sanitized snapshot of the
prepared settings, including the version requirement, host and port,
installation and data directories, and the `.pgpass` location. Passwords log as
`<redacted>` and configuration entries are reduced to their keys. Paths can
still reveal usernames or other sensitive details. Subscribers that record span
enter/exit events, for example via `FmtSpan::ENTER|CLOSE`, can reconstruct the
lifecycle flow without needing additional instrumentation in downstream crates.

Environment change summaries are truncated once they exceed roughly 512
characters, while the change count is always recorded. Lifecycle failures emit
at `error` level, so log streams can distinguish genuine errors from the normal
informational lifecycle noise.

### Metrics

The crate takes no metrics dependency, because a library should not choose one
on a consumer's behalf. Instead it reports bounded counts through one seam:
install a `MetricsRecorder` and forward each count to whatever the project
already runs. With no recorder installed, recording costs a branch and a return.

The first count describes password reuse (see
[Reusing an existing cluster](#reusing-an-existing-cluster)). A call to
`reuse_existing_password` records one `Metric::PasswordReuse` count, once per
call; the `stored_cluster_password` query records nothing.

<!-- tested-example: guide-metrics-recorder -->

```rust,no_run
use std::sync::Arc;

use pgtestkit::observability::{
    Metric,
    MetricsRecorder,
    install_metrics_recorder,
};

struct Forwarding;

impl MetricsRecorder for Forwarding {
    fn record(&self, metric: Metric) {
        // `Metric` is `#[non_exhaustive]`, so a match needs a wildcard arm.
        match metric {
            // `outcome` is an enum, so it is safe to use as a label directly.
            Metric::PasswordReuse(outcome) => println!("password_reuse {outcome:?}"),
            Metric::OrphanWatcher(outcome) => println!("orphan_watcher {outcome:?}"),
            Metric::ExtensionHook(outcome) => println!("extension_hook {outcome:?}"),
            Metric::ExtensionCache(state) => println!("extension_cache {state:?}"),
            Metric::ExtensionDownload(download) => println!(
                "extension_download target={:?} outcome={:?} attempts={}",
                download.target(),
                download.outcome(),
                download.attempts()
            ),
            Metric::ExtensionArchive(outcome) => println!("extension_archive {outcome:?}"),
            Metric::ExtensionFile(outcome) => println!("extension_file {outcome:?}"),
            _ => {}
        }
    }
}

fn main() {
    let _guard = install_metrics_recorder(Arc::new(Forwarding));
}
```

The outcome is an enum rather than a string, so the label set is bounded by
construction: a password or a path cannot reach a metric through it. The seven
values are `Reused`, `ExplicitPassword` and `NoCluster` for the success
branches, and `ProbeFailed`, `MissingFile`, `UnreadableFile` and `EmptyFile`
for the failures. `ProbeFailed` and `UnreadableFile` stay distinct even though
both return `ClusterPasswordUnreadable`. With no recorder installed, recording
costs a branch and a return.

A bootstrap that installs prebuilt extensions records five further counts: the
hook's terminal outcome, each cache-entry state, each bounded download with its
target and attempt count, each archive-validation outcome, and each file's
written-or-reused outcome. The labels are closed enums for the same reason, so
`ExtensionDownloadMetric` exposes `outcome()`, `target()` and `attempts()`
rather than free-form fields. For an archive, the cache and download counts are
captured under the per-digest cache lock and delivered after it is released, so
they can arrive after the cache cleanup attempt and, if reached, the download
and any size and digest checks. That ordering prevents a consumer's recorder
from deadlocking if it re-enters acquisition for the same key. See
[Prebuilt extensions](#prebuilt-extensions) and
[`docs/extensions.md`](extensions.md#metrics) for the boundaries.

### Orphan-watcher counts (Linux)

On Linux a start also records `Metric::OrphanWatcher` with an
`OrphanWatcherOutcomeMetric` for each decision about the watcher described
under "Per-cluster data directories": `Disabled`
(`PG_EMBED_ORPHAN_WATCHER=off`), `NotASlot`, `SlotUnknown`, `Spawned`,
`SpawnFailed` (launching the watcher through `setsid` failed, for example
because `setsid` is missing), `Released`, recorded when a cluster that is
stopped normally, or whose start fails, kills and reaps its watcher, and
`ReleaseFailed`, recorded instead when that fails and the watcher may still be
waiting. Only the library's side is counted: the watcher is a detached process
that outlives the owner and reports nothing. The enum is `#[non_exhaustive]`,
so existing recorders keep compiling; see the
[v0.7.0 migration guide](v0-7-0-migration-guide.md).

## Troubleshooting

Start from the symptom. Each row points at the section that explains the cause;
[Known issues and mitigations](#known-issues-and-mitigations)
below collects the cases that have no better home.

| Symptom                                                         | Where to look                                                                                        |
| --------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| A panic or error beginning `SKIP-TEST-CLUSTER`                  | [If the first run fails](#if-the-first-run-fails), [Test backend selection](#test-backend-selection) |
| `RuntimeIncompatible`, or a missing shared library              | [Supported host images and runtime packages](#supported-host-images-and-runtime-packages)            |
| Failures only when the process is `root`                        | [Integrating with root-only test agents](#integrating-with-root-only-test-agents)                    |
| `password authentication failed`, or `ClusterPasswordMissing`   | [Reusing an existing cluster](#reusing-an-existing-cluster)                                          |
| `Cannot start a runtime from within a runtime`                  | [Async API for `#[tokio::test]` contexts](#async-api-for-tokiotest-contexts)                         |
| A configuration file error naming `PG_CONFIG_PATH` or `extends` | [Configuration files](#configuration-files), [v0.9.0 migration guide](v0-9-0-migration-guide.md)     |
| `pg_worker binary not found`, or `WorkerBinaryMissing`          | [Give test runs a path to `pg_worker`](#give-test-runs-a-path-to-pg_worker)                          |
| Every test in a binary reports the same bootstrap failure       | [Transient bootstrap failures in CI](#transient-bootstrap-failures-in-ci)                            |
| `drop_database` fails, or databases pile up in a shared cluster | [Database cleanup strategies](#database-cleanup-strategies)                                          |
| A server left running after a test process was killed           | [Per-cluster data directories](#per-cluster-data-directories)                                        |
| Named time zones fail                                           | [Binary cache troubleshooting](cache.md#cache-entries-and-stale-time-zone-data)                      |

_Table 12: Symptoms and the sections that explain them._

When the cause is still unclear, set `RUST_LOG=pg_embed::observability=debug`
and read the lifecycle events described under [Observability](#observability).
The debug snapshot redacts passwords but includes installation, data and
password-file paths. Review the output and remove usernames and other sensitive
details before sharing it in an issue.

## Known issues and mitigations

- **TimeZone errors**: If the selected PostgreSQL release uses host timezone
  data, install the host `tzdata` package when it is missing. For an affected
  archive whose extracted `share/timezone` is incomplete, host `tzdata` cannot
  restore the missing files. A stale cache entry is replaced automatically; if
  an error names a stale installation directory, stop its servers, save any
  data directory and `.pgpass` password inside it, then delete it. See
  [binary cache troubleshooting](cache.md#cache-entries-and-stale-time-zone-data).
- **Download rate limits**: `postgresql_embedded` fetches binaries from the
  Theseus GitHub releases. Supply a `GITHUB_TOKEN` environment variable if CI
  jobs hit rate limits.
- **Windows on ARM**: `aarch64-pc-windows-msvc` is not published or tested
  because upstream PostgreSQL binaries are not available for that target.
- **Windows directory privacy**: Unix `0700`/`0755` modes are skipped, and the
  helper does not set or change ACLs. New directories normally inherit
  inheritable ACL entries from their parent; if none apply, Windows uses the
  creator token's default DACL. Use private directories or explicit ACLs when
  the generated `.pgpass` file and data directory must be hidden from other
  local accounts.
- **CLI arguments in tests**: `PgEnvCfg::load()` ignores `std::env::args` during
  library use so Cargo test filters (for example,
  `bootstrap_privileges::bootstrap_as_root`) do not trip the underlying Clap
  parser. Provide configuration through environment variables or config files
  when embedding the crate.
- **No configuration at all**: `PgEnvCfg::load()` returns the default
  configuration, and logs a debug event on the `pg_embed::observability`
  target, when no `PG_*` variable and no configuration file supplies any field.
  A configuration file that exists but cannot be read (malformed text, an
  explicit `null`) is still an error rather than being treated as absent.
- **Legacy `with_temp_euid` helper**: The deprecated helper, exported only
  with the `privileged-tests` feature, always returns an error because the
  library no longer mutates the process UID mid-test. Configure
  `PG_EMBEDDED_WORKER` instead so the subprocess performs the privilege drop.

## Building from source

The repository's Cargo defaults and the Makefile development targets
(`make test`, `make lint`, `make typecheck` and the debug build) use the
parallel `rustc` frontend (`-Zthreads=8`) and, on Linux, the `mold` linker. On
Linux, install `mold` before building, because the configuration names it and a
build without it fails at link time. The flag reaches the linker through the
default `cc` driver, which must be GCC 12.1 or newer, or clang; installing
`clang` does not make it the driver. On a host whose `cc` is an older GCC,
point Cargo at clang for the build, for example with
`CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=clang`. A release build
(`make release`) and the coverage build use neither: they assign their own
`RUSTFLAGS`, which displaces the configuration's flags, so a shipped artefact
keeps the platform linker. To build with the platform linker directly, assign
an empty `RUSTFLAGS`:

<!-- tested-example: guide-platform-linker-build -->

```bash
RUSTFLAGS="" cargo build --release
```

The decision is recorded in [ADR 006](adrs/adr-0006-rust-build-standard.md).
The contract tests that guard these defaults run `make -n`, so a direct
`cargo test` needs GNU make on the `PATH`. The tests fail when `make` is
missing instead of skipping, so a missing tool cannot read as a pass.

## Further reading

- [README](../README.md): the overview and the shortest path to a first test.
- [v0.9.0 migration guide](v0-9-0-migration-guide.md): what to change when
  moving from 0.8.0.
- [Prebuilt extensions](extensions.md): the manifest schema, archive rules,
  and failure modes.
- [Binary cache](cache.md): where downloaded PostgreSQL binaries are kept and
  how to clear them.
- [Developers' guide](developers-guide.md): contributor notes and internal
  testing context.
- [Roadmap](roadmap.md): planned features and progress.

[libpq-connect]: https://www.postgresql.org/docs/current/libpq-connect.html
