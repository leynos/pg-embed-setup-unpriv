# Zero-config RAII Postgres test fixture design

To evolve **pgtestkit** into a seamless, zero-configuration Resource
Acquisition Is Initialization (RAII) test fixture, the design creates a
high-level testing helper that automatically handles environment differences
(root vs non-root) and integrates with Rust test frameworks. The goal is for
developers to **write tests that spin up an embedded PostgreSQL instance with
no manual setup**, whether running as root (e.g. Codex sandbox) or as an
unprivileged user (e.g. GitHub CI), using the same code. The design steps and
features are outlined below:

> **0.9.0 update:** the `ScopedEnv` process-environment guard described below
> has been removed. Tests and callers now inject an
> `ortho_config::EnvSource`, and the prepared environment travels to
> `pg_worker` in the request payload. Every lifecycle now runs in `pg_worker`
> on all platforms, in both privilege modes, so the unprivileged in-process
> path described below is superseded and the caller's process never sets the
> environment or starts the server. The historical design is retained for
> context.

## Automatic privilege detection (root vs. unprivileged)

The fixture will **auto-detect the execution context** and adjust accordingly,
so the developer “shouldn’t have to do anything” extra (see
docs/next-steps.md). This can be done at runtime by checking the effective user
ID:

### Implementation update (2024-05-09)

- Runtime detection now materializes as an `ExecutionPrivileges` enum. The enum
  communicates whether the bootstrapper must drop privileges or can proceed
  in-place, allowing call sites and behavioural tests to assert the chosen path
  without reimplementing the detection logic.

- Root execution uses `bootstrap_with_root`, a helper that prepares the
  installation and data directories for the `nobody` account and delegates
  lifecycle commands to the `pg_worker` subprocess. The helper deliberately
  re-applies ownership and permissions on every invocation, so two consecutive
  bootstraps remain idempotent without mutating the caller’s process identity.

- Unprivileged execution now exercises `bootstrap_unprivileged`, which sets up
  directories with the caller’s UID, clamps permissions to PostgreSQL-friendly
  defaults (0755 runtime, 0700 data), and reuses the same environment
  normalization as the root flow. This guarantees identical layout regardless
  of privileges.

- Behavioural tests implemented with `rstest-bdd` (Behaviour-Driven
  Development, BDD) cover both flows. The scenarios share a reusable sandbox
  that records the detected privileges, runs bootstrap as either root or
  `nobody`, and asserts ownership plus double-run idempotence for the
  privileged path.

- Filesystem work now routes through `cap-std` with `camino` path handling so
  bootstrap always honours capability-based sandboxing and fails fast when
  callers provide non UTF-8 directories.

- Behavioural tests wrap environment changes with the shared `with_scoped_env`
  helper. The helper guards `temp_env::with_vars` behind a process-wide mutex
  so concurrent scenarios cannot interleave global mutations, keeping runs
  isolated and aligned with the testing guidelines.

- The bootstrap orchestration now follows the flow illustrated below. The
  sequence diagram highlights the privilege detection and the branching between
  the root and unprivileged bootstrap paths, showing how the privileged route
  prepares directories for `nobody`, hands control to the worker subprocess,
  and performs the same environment normalization as the in-process branch.

```mermaid
sequenceDiagram
    participant Caller
    participant Bootstrap as bootstrap::run()
    participant Detect as detect_execution_privileges()
    participant RootPath as bootstrap_with_root
    participant UnprivPath as bootstrap_unprivileged
    participant PG as PostgreSQL Setup

    Caller->>Bootstrap: invoke run()
    Bootstrap->>Detect: check effective UID
    alt Unix and UID == 0
        Detect-->>Bootstrap: ExecutionPrivileges::Root
        Bootstrap->>RootPath: route to root path
        RootPath->>RootPath: prepare dirs for nobody
        RootPath->>RootPath: ensure/chown dirs to nobody
        RootPath->>RootPath: set environment (PGPASSFILE, HOME, XDG)
        RootPath->>PG: spawn pg_worker subprocess as nobody
        RootPath-->>Bootstrap: result
    else Unix and UID != 0 or Non-Unix
        Detect-->>Bootstrap: ExecutionPrivileges::Unprivileged
        Bootstrap->>UnprivPath: route to unprivileged path
        UnprivPath->>UnprivPath: ensure dirs with caller UID
        UnprivPath->>UnprivPath: apply permissions (0755/0700)
        UnprivPath->>UnprivPath: set environment
        UnprivPath->>PG: run setup as caller
        UnprivPath-->>Bootstrap: result
    end
    Bootstrap-->>Caller: Result<()>
```

_Figure 1: Privilege-detection flow for root and unprivileged bootstrap paths._

- **If running as root on Linux:** the helper prepares directories that are
  owned by the sandbox user (currently `"nobody"`) and delegates every
  privileged filesystem task to the `pg_worker` subprocess. The parent keeps
  its original UID and GID throughout; the worker assumes the sandbox
  credentials before touching the filesystem or launching PostgreSQL.

- **If running as a normal user:** no privilege dropping is needed. The helper
  uses the `postgresql_embedded` crate in its normal mode, which runs as the
  current user.
- **If running as root on macOS:** the helper fails fast with an unsupported
  privilege-drop error because no macOS privilege-dropping implementation is
  supported.
- **If running on Windows or other non-Linux, non-root platforms:** privilege
  detection selects the unprivileged in-process path because those platforms do
  not enter the `postgresql_embedded` root privilege-dropping flow.

This runtime detection makes the behaviour “fixed per environment” but
**transparent to the developer** – test code calls the same API in all cases,
and the library decides whether to invoke the privileged path or not.
(Compile-time detection is less practical for root vs non-root, so a runtime
check of UID is simplest and robust.)

### Implementation update: ambient and explicit configuration sources

Bootstrap now resolves its inputs from one of two sources before the privilege
branch runs:

- **Ambient** (`run()`, `bootstrap_for_tests()`, `TestCluster::new()`,
  `TestCluster::new_split()`, `shared_cluster_handle()`): validates
  `PG_TEST_BACKEND`, loads `PgEnvCfg::load()`, then reads `PG_EMBEDDED_WORKER`
  and `PG_SHUTDOWN_TIMEOUT_SECS`. This preserves the original
  zero-configuration behaviour and error precedence.
- **Explicit** (`bootstrap_for_tests_with()`, `TestCluster::new_with()`,
  `TestCluster::new_split_with()`, `shared_cluster_handle_with()`): takes a
  `TestBootstrapConfig` built from a `PgEnvCfg` plus optional worker binary,
  shutdown timeout, and release URL. It skips `PG_TEST_BACKEND`,
  `PgEnvCfg::load()`, `PG_EMBEDDED_WORKER`, and `PG_SHUTDOWN_TIMEOUT_SECS`.

Both sources converge on the same `ResolvedInputs` value, so privilege
detection, directory preparation, environment construction, and the worker
branch are shared. Inputs that remain ambient after resolution (time zone
preparation, `PATH` worker discovery, cache-directory fallbacks, the orphan
watcher, and `postgresql_embedded`'s own home/current-directory lookups) are
documented in the Users' Guide.

## RAII `TestCluster` implementation

The design introduces a `TestCluster` RAII struct that encapsulates an embedded
Postgres instance’s lifecycle (see docs/next-steps.md). This struct will hide
all setup/teardown details:

- **On creation/start:** it configures and launches a PostgreSQL instance using
  `postgresql_embedded`. Root executions dispatch setup and start to the
  `pg_worker` helper, which runs with the sandbox credentials and touches the
  prepared directories on behalf of the parent. Unprivileged executions keep
  everything in-process. In both cases the cluster lifecycle still flows
  through the embedded crate’s `.setup()` and `.start()` routines.

- **On drop:** `TestCluster` will implement `Drop` to automatically **stop the
  database and clean up**. Upon going out of scope (e.g. end of a test), it
  will call `postgresql_embedded.stop()` to shut down the Postgres subprocess
  gracefully (see postgresql_embedded README). This ensures no orphan processes
  or locks remain, giving true RAII semantics.

- **Connection info and utilities:** `TestCluster` can hold the connection
  parameters (port, host, credentials) or even provide convenience methods. For
  example, it can include a method like `get_diesel_connection()` to quickly
  obtain a Diesel `PgConnection` to the test database, and perhaps methods to
  execute SQL or apply fixture scripts (see docs/next-steps.md). (While schema
  loading or SQL fixtures are a _“day 2”_ feature, designing `TestCluster` with
  extension points for running setup SQL is wise for future needs.)

- **Zero configuration defaults:** To keep it zero-config, `TestCluster` will
  choose sensible defaults if the caller does not specify any. It will leverage
  `PgEnvCfg::load()` (from the existing OrthoConfig integration) to gather any
  env/file configs, but if none are provided, use
  `postgresql_embedded::Settings::default()` with smart tweaks (see
  docs/next-steps.md). The PostgreSQL version requirement defaults to any
  release; `PG_VERSION_REQ` or `version_req` in a configuration file can
  override it. Other defaults include a random free port and temporary data
  directories. All of this happens behind the scenes, so in most cases **test
  code simply creates a `TestCluster` with no arguments**. The dated
  implementation update below records why the version default is pinned.

## Bootstrapping and configuration handling

The design provides a high-level **`bootstrap_for_tests()` helper** as a
one-call setup for tests (see docs/next-steps.md). This function will:

- Load the configuration from environment or config files via `PgEnvCfg::load()`
  (using ortho_config), applying any overrides like `PG_VERSION_REQ`,
  `PG_PORT`, etc., without requiring default values to be set explicitly.

- Internally prepare the directories and configuration with the correct owner
  and permissions, then invoke either the in-process bootstrap or the
  subprocess-based worker. When root privileges are detected, the helper
  creates, chmods, and chowns the installation and data directories for
  `"nobody"`, writes the worker payload, and asks the worker to perform the
  remaining privileged calls. Unprivileged callers stay within the current
  process because no identity switch is necessary.

- Return the resulting configuration (e.g. a `PgSettings` or fixture-owned
  struct) and paths that were used (see docs/next-steps.md). This gives
  visibility into where the data directory and binaries are, and the connection
  info (like the chosen port).

### Implementation update (2024-05-24)

- `bootstrap_for_tests()` now returns `TestBootstrapSettings`, a struct that
  bundles the derived `postgresql_embedded::Settings`, the detected
  `ExecutionPrivileges`, and a `TestBootstrapEnvironment` describing the
  process variables needed by downstream clients.
- `TestBootstrapEnvironment::to_env()` exposes the prepared environment map, so
  callers can pass `HOME`, `XDG_CACHE_HOME`, `XDG_RUNTIME_DIR`, and `TZ` to
  child processes without reimplementing path logic. When a time zone database
  is discovered, the helper also emits `TZDIR`, honouring user-provided
  overrides and falling back to common Linux locations whilst surfacing a clear
  error when `tzdata` is missing.
- Behavioural tests implemented with `rstest-bdd` verify the happy path and the
  time zone error case. The scenarios assert that the returned settings target
  the sandboxed directories supplied via the environment and that the exported
  variables match the defaults recorded by the helper.

Example usage:

```rust
use std::process::Command;

use pgtestkit::{BootstrapResult, bootstrap_for_tests};

fn command_for_client(program: &str) -> BootstrapResult<Command> {
    let prepared = bootstrap_for_tests()?;
    let mut command = Command::new(program);
    for (key, value) in prepared.environment.to_env() {
        // The worker's raw initdb password file is unsuitable for libpq.
        if key == "PGPASSFILE" {
            continue;
        }
        match value {
            Some(value) => {
                command.env(key, value);
            }
            None => {
                command.env_remove(key);
            }
        }
    }
    Ok(command)
}
```

### Implementation update (2025-11-24)

- Added `tracing` spans and logs (targeted under `pg_embed::observability`)
  around privilege drops, directory ownership/permission mutations, scoped
  environment application, and `postgresql_embedded` lifecycle transitions.
- Environment telemetry now emits `KEY=set` or `KEY=unset` markers rather than
  values to avoid leaking credentials while still showing which variables were
  injected or removed.
- Unit coverage exercises the new instrumentation for environment scoping and
  the test-only privilege-drop bypass, while `rstest-bdd` scenarios assert the
  presence of lifecycle, directory, and failure-context logs for both happy and
  unhappy bootstrap paths.

### Implementation update (2025-11-25)

- Scoped environment logging now truncates the rendered key summary to a
  bounded length while always recording the change count, keeping observability
  output readable when large snapshots are applied.
- Lifecycle failures emit at `error` level and carry span context; worker spawn
errors preserve the original `io::Error` chain, so callers can downcast or map
errno precisely.
- Filesystem helpers inline their logging and error handling to retain
  observability without the previous helper indirection, simplifying the
  privilege setup flow.
- Tree ownership fixes run inside a single traversal loop, maintaining the
  updated-entry count without the separate walker type.
- Observability behavioural scenarios now assert lifecycle span presence and
  failure logs, and a focused unit test ensures span enter/close events are
  captured by the logging harness used in BDD suites.

### Implementation update (2024-06-10)

- Implemented the `TestCluster` RAII guard. `TestCluster::new()` reuses
  `bootstrap_for_tests()` to prepare settings, applies a shared `ScopedEnv`
  guard that keeps the bootstrap environment active for the duration of the
  cluster, and starts PostgreSQL on a dedicated current-thread Tokio runtime.
- Added integration and unit coverage that proves the guard stops PostgreSQL on
  drop by asserting that `postmaster.pid` disappears and that the environment
  is restored to its pre-cluster snapshot. Behavioural tests exercise both the
  happy path and the time zone failure case.

### Implementation update (2024-06-24)

- Consolidated environment scoping through the library's `ScopedEnv` guard, so
  integration helpers reuse the same mutex and restoration semantics. This
  removes the bespoke test guard that risked diverging behaviour or deadlocks
  when combined with library code.

In practice, **`TestCluster::start()` can wrap `bootstrap_for_tests()`**
internally. For example, `TestCluster::start()` would call
`bootstrap_for_tests()` to do all the configuration and initialization work,
then launch the Postgres server process and yield a `TestCluster` instance that
holds the running server. The idea is to encapsulate all “boilerplate” (time
zone env, password file handling, etc.) so that tests do not repeat those steps
(see docs/next-steps.md). This makes starting a test database **trivial** –
essentially one line in the test setup.

### Implementation update (2025-11-06)

- Added `TestCluster::connection()`, which exposes a lightweight
  `TestClusterConnection` helper for querying host, port, credentials, and the
  generated `.pgpass` file without cloning the underlying bootstrap struct.
  `ConnectionMetadata` captures an owned snapshot, so callers can persist the
  values beyond the guard's lifetime.
- Introduced the opt-in `diesel-support` Cargo feature. When enabled, the new
  helper exposes `diesel_connection()` for establishing a
  `diesel::PgConnection` with a single call. The helper preserves the crate's
  default of keeping Diesel optional for consumers that do not need it, while
  the project's `make test` target exercises the code path via `--all-features`.
- Augmented the behavioural suite with `rstest-bdd` scenarios that execute
  real SQL against the embedded instance. One scenario issues `SELECT 42` and
  proves the helper returns live data, while the unhappy-path scenario drives a
  malformed query and asserts that Diesel's descriptive error bubbles up
  through the helper.
- Added focused unit tests around the new metadata struct, so regressions in
  URL rendering or `.pgpass` propagation surface without needing to boot
  PostgreSQL.

### Implementation update (2025-11-15)

- Adopted the `rstest-bdd` 0.5.0 release (and the matching
  macro crate) so behavioural coverage for privilege detection and Diesel flows
  uses the currently supported API line and aligns with `Cargo.toml`.
- Confirmed that the Fluent-backed localization layer and i18n dependencies
  continue to load lazily through `rust-embed`, keeping the fixture's hot path
  unchanged while preserving multi-locale reporting across the BDD suite.
- Recorded this dependency uplift to keep the design doc aligned with the tool
  chain choices and to signpost downstream crates that they can rely on the
  0.5.0 APIs when authoring scenarios.
- Added a French `rstest-bdd` scenario (`tests/localized_diagnostics.rs`) that
  switches diagnostics to French via `select_localizations`. The test is part of
  `make test`, giving CI a deterministic signal that localization bundles ship
  correctly on every target platform.

### Implementation update (2025-12-02)

- Bootstrap now emits a debug-level, sanitized snapshot of the chosen
  `postgresql_embedded::Settings`, covering the version requirement, host,
  port, and the installation, data, and `.pgpass` directories. Secrets are
  always redacted: passwords log as `<redacted>` and configuration values are
  reduced to their keys.
- A focused unit test exercises the sanitized renderer, asserting that ports and
  directories appear while the password never does.
- Behavioural coverage driven by `rstest-bdd` asserts that the settings summary
  is present for both successful and failing bootstraps and that sensitive
  values remain redacted even when preparation errors occur.

### Implementation update (2026-01-12)

- Introduced the optional `loom` dependency and `loom-tests` feature; runtime
  code keeps `ENV_LOCK` as a `std::sync::Mutex`, while Loom tests use a
  Loom-specific lock and thread state via a private state accessor hook.
- Added Loom-backed concurrency tests for `ScopedEnv` under `loom-tests`; the
  Loom tests are marked `#[ignore]` so `make test` does not run the
  model-checking suite.
- Documented the Loom test command in the developer guide; there are no
  user-facing behaviour changes.
- Behavioural tests (rstest-bdd) are not applicable because this change only
  affects internal test instrumentation rather than observable runtime
  behaviour.
- Refactored `ScopedEnv` and `ThreadState` into generic cores parameterized by
  pluggable lock and thread-state backends. The `EnvLockOps` trait abstracts
  mutex operations, while `ThreadStateCore<L>` is a generic type parameterized
  by the lock backend. Production builds use `StdEnvLock` (wrapping
  `std::sync::Mutex`), while Loom tests supply `LoomEnvLock` (wrapping
  `loom::sync::Mutex`). This enables swapping synchronization implementations
  for model checking without altering runtime code paths.

### Implementation update (2026-01-13)

- Continuous Integration (CI) now runs a Linux matrix that exercises both
  unprivileged and root execution paths, using a privileged test run to
  validate the worker-based bootstrap flow.
- The root CI variant runs the same quality gates but executes tests via
  `sudo` so the effective UID is `0`, ensuring the privilege-aware logic is
  exercised in automated runs.
- Behavioural suites now coordinate across binaries with a shared lock file,
  so concurrent PostgreSQL setup or download tasks do not race in CI.

### Implementation update (2026-06-26)

- Added property-based lifecycle tests for schedule-independent guarantees:
  cleanup-mode relationships, dangerous cleanup path rejection, repeated
  cleanup, cleanup after partial setup, and deterministic bootstrap path
  preparation.
- Extended the `loom-tests` suite beyond `ScopedEnv` to model-check
  race-sensitive lifecycle paths: per-template database creation, shared
  singleton initialization, and shutdown-hook registration.
- Continuous Integration runs the ignored library Loom models explicitly with
  `cargo test --features "loom-tests" --lib -- --ignored`, while the property
  tests continue to run in the ordinary unit suite.

### Implementation update (2026-06-26): Windows and macOS validation

- CI now includes required macOS and Windows unprivileged test legs. These legs
  build both binaries, run the setup binary's `--version` smoke test, cache the
  PostgreSQL binary download by OS and architecture, and execute the
  `cluster-unit-tests,async-api` feature set without running Linux-only
  privileged tests.
- The release and pull-request packaging paths now build `cargo binstall`
  archives through the same release-archive script. Pull-request CI performs a
  real local install-and-run on Linux x86-64, macOS Apple Silicon, and Windows
  x86-64. The release workflow builds and audits five published targets:
  `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`,
  `x86_64-pc-windows-msvc`, `aarch64-apple-darwin`, and `x86_64-apple-darwin`.
- Windows on ARM is deliberately out of scope. The upstream PostgreSQL binary
  archive does not provide `aarch64-pc-windows-msvc` binaries, so no release
  archive or CI target is published for that triple.
- Filesystem mode application is now target-gated in `src/fs.rs`: Unix targets
  apply the requested POSIX modes, while Windows logs that POSIX permission
  changes were skipped. This keeps the cross-platform code path compiling
  without pretending that Windows ACLs match Unix `0700`/`0755` privacy
  semantics.
- Shared cluster process-exit cleanup remains POSIX `atexit`-based on macOS.
  On Windows, the postmaster process tree is assigned to a kill-on-close Job
  Object and direct process-tree termination remains as a fallback. The Windows
  cleanup path verifies the live process image name and creation time parsed
  from `postmaster.pid` before assigning or terminating a tree, reducing the
  risk from PID reuse.

#### Class diagram (2025-12-10)

The worker payload and snapshot types are organized as follows.

```mermaid
classDiagram
    class Settings {
        +String releases_url
        +VersionReq version
        +PathBuf installation_dir
        +PathBuf password_file
        +PathBuf data_dir
        +String host
        +u16 port
        +String username
        +String password
        +bool temporary
        +Option~Duration~ timeout
        +HashMap~String,String~ configuration
        +bool trust_installation_dir
    }

    class SettingsSnapshot {
        +String releases_url
        +VersionReq version
        +Utf8PathBuf installation_dir
        +Utf8PathBuf password_file
        +Utf8PathBuf data_dir
        +String host
        +u16 port
        +String username
        +SecretString password
        +bool temporary
        +Option~Duration~ timeout_secs
        +HashMap~String,String~ configuration
        +bool trust_installation_dir
        +into_settings() Result~Settings,BootstrapError~
    }

    class WorkerPayload {
        +SettingsSnapshot settings
        +Vec~Tuple2~ environment
        +new(settings, environment) Result~WorkerPayload,BootstrapError~
    }

    class Tuple2 {
        +String key
        +Option~SecretString~ value
    }

    class secret_string {
        +serialize(value, serializer) Result~Ok,Error~
        +deserialize(deserializer) Result~SecretString,Error~
    }

    class secret_string_option {
        +serialize(entries, serializer) Result~Ok,Error~
        +deserialize(deserializer) Result~Vec~Tuple2~,Error~
    }

    class SecretString {
        +from(String) SecretString
        +expose_secret() &str
    }

    class VersionReq {
        +clone() VersionReq
    }

    SettingsSnapshot --> Settings : From~SettingsSnapshot~
    Settings --> SettingsSnapshot : TryFrom~&Settings~
    WorkerPayload --> SettingsSnapshot : contains
    WorkerPayload --> Tuple2 : environment
    Tuple2 --> SecretString : wraps
    SettingsSnapshot ..> SecretString : password
    SettingsSnapshot ..> VersionReq : version
    SettingsSnapshot ..> secret_string : serde with
    WorkerPayload ..> secret_string_option : serde with
    secret_string ..> SecretString : uses
    secret_string_option ..> SecretString : uses
```

_Figure: Worker payload serialization and redaction flow._

### Implementation update (2026-01-15): Async API

- Added `TestCluster::start_async()` and `stop_async()` methods, feature-gated
  behind the `async-api` Cargo feature. These methods allow `TestCluster` to be
  used within async contexts like `#[tokio::test]` without the "Cannot start a
  runtime from within a runtime" panic.

- The `runtime` field in `TestCluster` uses a `ClusterRuntime` enum that
  encodes both ownership and mode: `ClusterRuntime::Sync(Runtime)` for clusters
  that own their runtime (synchronous mode), and `ClusterRuntime::Async` for
  clusters created via `start_async()` that run on the caller's runtime.

- Created `AsyncInvoker` as a separate struct from `WorkerInvoker`. The existing
  `WorkerInvoker` holds `&'a Runtime` for `block_on()` calls, which is not
  available in async mode. `AsyncInvoker` directly `.await`s futures for
  unprivileged operations, and uses `spawn_blocking` for root operations that
  require subprocess spawning.

- The `Drop` implementation handles async-created clusters via best-effort
  cleanup. It uses `tokio::runtime::Handle::try_current()` to detect if an
  async runtime is available, spawns a cleanup task if so, and logs a warning
  advising users to call `stop_async()` explicitly. This avoids panicking in
  `Drop` while still attempting resource cleanup.

- Design decision: The `ClusterRuntime` enum was chosen to encode runtime mode
  because it eliminates the risk of inconsistent state between separate fields.
  The enum pattern (`Sync(Runtime)` / `Async`) ensures mode and runtime
  ownership are always in sync, avoiding invalid states.

- Design decision: `start_async()` was named to match the design document
  proposal and be action-oriented, clearly indicating that the cluster starts
  rather than just being constructed.

- Design decision: The async API is feature-gated to allow sync-only consumers
  to avoid pulling in async code paths. The feature is opt-in since tokio is
  already a dependency, but the async methods add compilation overhead.

- Added comprehensive async tests in `tests/test_cluster_async.rs` with
  `#[file_serial(cluster)]` serialization to prevent data directory conflicts
  with other cluster tests.

### Implementation update (2026-01-16): Privilege-aware worker requirement

- Fixed issue where `test_cluster` and `shared_test_cluster` fixtures
  unconditionally required the `pg_worker` binary, causing tests to fail for
  unprivileged users with "SKIP-TEST-CLUSTER: PG_EMBEDDED_WORKER is not set and
  pg_worker binary was not found".

- Root cause: The `ensure_worker_env()` function in
  `src/test_support/fixtures.rs` did not check execution privileges before
  requiring the worker binary. The correct logic already existed in
  `src/bootstrap/mode.rs`, where unprivileged execution runs in-process without
  a worker, while root execution requires the worker for privilege dropping.

- Fix: Modified `ensure_worker_env()` to call `detect_execution_privileges()`
  first and return `None` immediately for unprivileged users, bypassing the
  worker requirement entirely. Root users continue to require the worker binary
  (or `PG_EMBEDDED_WORKER` environment variable).

- This aligns test fixture behaviour with the existing privilege detection
  architecture, removing an unnecessary requirement for unprivileged scenarios
  whilst maintaining security for privileged execution.

The following sequence diagram describes the control flow for worker detection
and privilege handling.

```mermaid
sequenceDiagram
    participant Test as Test Fixture
    participant Ensure as ensure_worker_env()
    participant Detect as detect_execution_privileges()
    participant Worker as worker_binary()

    Test->>Ensure: Call ensure_worker_env()
    Ensure->>Detect: Check privileges

    alt Unprivileged User
        Detect-->>Ensure: ExecutionPrivileges::Unprivileged
        Ensure-->>Test: Return None (no worker needed)
    else Root User
        Detect-->>Ensure: ExecutionPrivileges::Root
        Ensure->>Ensure: Check PG_EMBEDDED_WORKER env var
        alt Env var set
            Ensure-->>Test: Return None (already configured)
        else Env var not set
            Ensure->>Worker: Locate worker binary
            alt Worker found
                Worker-->>Ensure: Return worker path
                Ensure-->>Test: Return ScopedEnv with worker
            else Worker not found
                Worker-->>Ensure: None
                Ensure-->>Test: Panic with error message
            end
        end
    end
```

_Figure: Control flow for privilege-aware worker binary requirement in test
fixtures. Unprivileged users bypass worker detection entirely, whilst root
users follow the existing worker location logic. See issue #52[^1]._

[^1]: <https://github.com/leynos/pg-embed-setup-unpriv/issues/52>

### Implementation update (2026-09-06): install root and connection limit

Two bootstrap inputs were added because a host that runs several projects
shared one tree per user, and because the test connection cap could not be
raised.

- **Root precedence.** The base directory for the derived `install` and `data`
  leaves is `PG_EMBED_ROOT` when set; otherwise, on Linux and the BSDs, the
  per-user `/var/tmp/pg-embed-{uid}` tree (`default_root_for`, with `nobody`'s
  uid when running as root). macOS and Windows have no per-user root and keep
  the `postgresql_embedded` defaults. `PG_RUNTIME_DIR` and `PG_DATA_DIR` still
  override their own leaf individually, so an explicit leaf wins over the root
  while the other leaf is still derived from it.
- **One derivation.** `default_paths_under(root)` is the only place the two
  leaves are derived, so the privileged and portable resolvers cannot drift;
  the shared `embed_root_cases` test module holds both to one contract.
- **Decision event.** Each resolver emits an info-level `settings_decision`
  event carrying `root_source` (`Override`, `PerUserDefault` or
  `SettingsDefault`), both directories, whether each was derived, and the
  effective connection limit read from the resolved settings rather than from
  the configured option, so a test bootstrap reports the 20 it will actually
  run at.
- **Connection limit.** `PG_MAX_CONNECTIONS` applies to plain bootstraps as
  well as test ones. Values below `MIN_MAX_CONNECTIONS` (4) are rejected when
  the settings are built, because PostgreSQL reserves three superuser slots
  below `max_connections` and the server would refuse to start.

### Ephemeral ports and isolation

To allow the same tests to run concurrently (especially under `nextest`, which
runs tests in parallel), the fixture should avoid fixed resources like static
ports. The cluster will use **ephemeral ports by default**, unless a specific
`PG_PORT` is given. The `postgresql_embedded` crate supports running on
ephemeral ports (see postgresql_embedded README), so by setting the port to 0
in the settings (or leaving it unspecified and letting the crate choose), each
`TestCluster` will get a free port assigned at runtime. The chosen port can be
obtained from the returned settings or directly via the `PostgreSQL` handle
after startup.

Similarly, each cluster should use a unique data directory (if not explicitly
configured). For example, the fixture can generate a temp directory (in
`/var/tmp/pg-embed-<uid>/...` or using `tempfile::tempdir`) for each test
instance. The current default is to use `/var/tmp/pg-embed-<uid>/data` and
`.../install` for a given UID (see src/lib.rs) – this may be adjusted so that
if multiple clusters are initialized in one run, they do not all target the
exact same path. One approach is to include a random suffix or use the OS
tempdir for isolation. This way, two tests running in parallel will not
conflict over the data directory or lock files. The **installation binaries
cache** could still be shared (so Postgres is not re-downloaded multiple
times), but the database **data directory will be distinct per cluster**.

## Integration with test frameworks (sync and async tests)

The library should work smoothly in both synchronous and asynchronous Rust
tests:

- **Synchronous tests (`cargo test`):** The
  `postgresql_embedded` crate’s `"blocking"` feature must be enabled to use its
  blocking API (see postgresql_embedded README). This allows calling
  `PostgreSQL::setup()` and `start()` in a normal #[test] function without
  needing an async runtime. For example, `TestCluster::start()` can internally
  call the blocking setup/start and return once the DB is running. Developers
  can then use Diesel or any blocking client directly.

- **Asynchronous tests (tokio):** The `async-api` feature (added 2026-01-15)
  provides `TestCluster::start_async()` and `stop_async()` for use in async
  contexts like `#[tokio::test]`. These methods run PostgreSQL lifecycle
  operations on the caller's runtime rather than creating a separate one,
  avoiding the "Cannot start a runtime from within a runtime" panic. Users must
  call `stop_async()` explicitly before the cluster goes out of scope, since
  `Drop` cannot be async. Implementation details are provided above.

- **Uniform API:** The same `TestCluster` type works for both sync and async
  tests. Calling `new()` in a sync test performs blocking startup using an
  internal Tokio runtime, whilst calling `start_async()` in an async test
  awaits the lifecycle operations on the caller's runtime. Both paths share the
  same bootstrap logic and produce identical cluster configurations. For
  example:

```rust
// Synchronous test
#[test]
fn test_something() {
    let cluster = TestCluster::new().expect("PG start failed");
    // ... use cluster (Diesel, etc.)
}

// Asynchronous test (requires `async-api` feature)
#[tokio::test]
async fn test_async_thing() {
    let cluster = TestCluster::start_async().await.expect("PG start failed");
    // ... use cluster with async client
    cluster.stop_async().await.expect("PG stop failed");
}
```

Under the hood, both paths configure and launch Postgres appropriately,
delegating to the worker helper when root privileges are detected so lifecycle
commands run as `nobody`.

- **rstest fixtures:** The crate now ships a built-in `rstest` fixture exposed
  as `pgtestkit::fixtures::test_cluster` (the documented path;
  `test_support::test_cluster` remains a compatibility alias). When imported
  into a test module, any `#[rstest]` function that declares a
  `test_cluster: TestCluster` parameter receives a ready instance without
  invoking `TestCluster::start()` manually. The fixture is validated by the
  `tests/test_cluster_fixture.rs` suite, which combines direct `#[rstest]`
  tests with `rstest-bdd` (v0.5.0) scenarios that cover both successful
  bootstraps and timezone failures. The fixture panics with a
  `SKIP-TEST-CLUSTER` prefix, so behavioural tests can convert known external
  issues into soft skips.

```rust
#[fixture]
pub fn test_cluster() -> TestCluster {
    TestCluster::new().unwrap()
}
```

This allows tests to declare `fn my_test(test_cluster: TestCluster) { ... }`
and get a running DB instance injected automatically. This keeps integration
tests concise and consistent across projects, with unified behaviour for both
root and unprivileged execution paths.

- **Parallel test runners:** Using `cargo nextest` (or even running
  `cargo test -- --test-threads=n`), multiple tests may run concurrently.
  Ephemeral ports and separate data directories address the primary isolation
  requirements. Any necessary synchronization should also be implemented to
  avoid race conditions on initial download (for example, one test could call
  `ensure_pg_binaries_cached()` at the start of the suite – see below). With
  these measures, the fixture will be **nextest-ready**, and tests can run in
  parallel without interfering with each other.

## Caching and CI-friendly features

To optimize performance and reliability in CI or rapid local testing, the
design will add a couple of helper functions:

- **Binary Cache Preloading:** Provide an `ensure_pg_binaries_cached()`
  function (see docs/next-steps.md) that pre-fetches the PostgreSQL binaries
  archive (using the configured version). This would essentially invoke the
  download logic of `postgresql_embedded` ahead of time. In a busy CI
  environment, this avoids each test run (or each parallel test) hitting the
  GitHub releases API and potentially running into rate limits. This function
  can automatically use a `GITHUB_TOKEN` from the environment to authenticate
  and increase rate limits during the download (see docs/next-steps.md).
  Developers could call this in a `build.rs` or a test setup hook (or it could
  be integrated into `bootstrap_for_tests` to run once). After caching, all
  test clusters can reuse the local archive, resulting in faster startup and a
  _flakeless_ experience even with many tests.

- **Prerequisite checks (tzdata, etc.):** The helper will detect common
  environment issues and either fix or emit clear errors (see
  docs/next-steps.md). A primary example is the time zone data requirement – if
  the host is missing the `tzdata` package, PostgreSQL may fail to start with a
  time zone error (see README.md). The helper can proactively check for the
  presence of the system time zone database (e.g. check if
  `/usr/share/zoneinfo` exists) and **guide the user to install it** if not.
  For instance, if not found, the helper can return an error like *“Time zone
  database not found (tzdata missing). Please install tzdata (e.g.
  `apt-get install tzdata`) on this system.” (see docs/next-steps.md). Similar
  checks could be done for other prerequisites (though tzdata is the main one
  encountered). By doing this, the helper prevents puzzling failures and makes
  the developer experience smoother.

- **Environment setup (TZDIR, etc.):** The library can also set up any required
  environment variables automatically. For example, if `TZDIR` or `TZ` must be
  set for the embedded Postgres to find time zone info, or `PGPASSFILE` for the
  generated password file, the `bootstrap_for_tests()` should handle that
  internally (see docs/next-steps.md), so tests don’t need to worry about those
  nitty-gritty details.

## Logging and visibility

For a pleasant developer experience, the helper will add **logging
instrumentation** to its operations (see docs/next-steps.md). Using the
`tracing` crate, it can emit debug/info logs for steps like:

- Delegating privileged filesystem work (e.g. “Invoking pg_worker as nobody for
  setup”).

- Directory creation and ownership changes (e.g. “Chowning
  /var/tmp/pg-embed-1000 to user nobody”).

- Setting environment variables (like informing if the helper overrides `HOME`,
  `XDG_CACHE_HOME`, `PGPASSFILE` paths for the embedded process).

- Postgres startup events (downloading binaries, starting server on port XYZ,
  etc.).

These logs (visible when tests are run with `RUST_LOG` configured) will help
troubleshoot any issues in the setup process without the developer having to
guess what the helper is doing (see docs/next-steps.md). By surfacing directory
paths and config values in logs, users can verify that the auto-detection
picked up the right settings (for example, confirming it used an ephemeral port
or the expected PG version).

## Platform support and limitations

The worker-mediated privileged flow is supported on Linux and the other
root-capable Unix targets guarded in the bootstrap code. On those targets,
running tests as root triggers the privileged path, provisions directories for
`nobody`, and delegates to the subprocess, so PostgreSQL is initialized without
changing the parent’s identity. On macOS, root execution fails fast because no
privilege-dropping implementation is supported there. On Windows, privilege
detection always selects the unprivileged path and lifecycle operations run
in-process.

The **`postgresql_embedded` crate** provides the core engine for cross-platform
support (see the `postgresql_embedded` README), so OS-specific nuances of
downloading and running PostgreSQL are handled by that library. This layer adds
orchestration for permission and configuration handling in a test-friendly
form. As `postgresql_embedded` gains features or platform support, the fixture
inherits them. Windows x86-64 and macOS unprivileged support are now validated
in CI. Windows on ARM remains unsupported until the upstream PostgreSQL binary
archive publishes `aarch64-pc-windows-msvc` binaries.

## Summary: developer experience

Once these improvements are in place, using the library in tests will be
extremely easy and consistent:

- **No manual setup:** The test writer does not need to manually create users,
  directories, or call out to `sudo` scripts. Just calling the fixture is
  enough to get a working empty PostgreSQL instance.

- **Same code runs anywhere:** The _same test code_ runs on a root CI (where
  directories are chowned and privileged work is delegated to the worker
  subprocess) and on an unprivileged machine (where everything stays
  in-process). There’s no need for conditional logic in the test depending on
  environment – the library handles it.

- **Integration with frameworks:** Using the provided rstest fixture or similar,
  tests can be written in a clean style without repetitive setup/teardown code.
  For example, a test function can simply accept a `test_cluster: TestCluster`
  parameter (see docs/next-steps.md) and immediately proceed to execute queries
  against the database, relying on RAII for cleanup.

- **Defaults with escape hatches:** By default, ports and temporary directories
  are chosen automatically, and the PostgreSQL version is not pinned.
  Developers can override the version via `PG_VERSION_REQ` or `version_req` in
  a configuration file, using the OrthoConfig system (see README.md). In most
  cases “it just works” with zero config.

In conclusion, **pgtestkit** will evolve from a low-level bootstrap tool into a
robust test fixture foundation. By combining automatic root handling, an RAII
`TestCluster` struct, and helper utilities (for caching and prerequisites), the
library provides a **smooth, seamless developer experience** for Postgres
integration testing. Developers can write tests once and run them anywhere with
confidence that the embedded database will spin up and tear down correctly,
whether under root in a container or as a normal user on a laptop. These
changes align with the planned ergonomic improvements (see docs/next-steps.md)
and will make PostgreSQL integration tests in Rust as effortless as using an
in-memory database, but with full PostgreSQL fidelity.

**Sources:**

- pgtestkit – _Next Steps for Root-Oriented Postgres
  Testing_ (see docs/next-steps.md) (design goals for fixtures, RAII cluster,
  caching, etc.)

- pgtestkit – _README (Usage and
  prerequisites)_ (see README.md) (need for root and tzdata for embedded
  Postgres)

- theseus-rs/postgresql_embedded – _README (features and
  examples)_ (see postgresql_embedded README) (capabilities of the underlying
  embedded Postgres crate, async vs blocking API, ephemeral ports support)

## Implementation update: password reuse and the metrics seam (v0.6.0)

`Settings::default()` generates a fresh superuser password on every bootstrap,
so a data directory that already held a cluster started a server nobody could
log in to. That is the ordinary state of a shared host and of
`shared_cluster_handle` across test processes. v0.6.0 reads the password back
from the install tree's password file instead. The decisions recorded here are
the ones a future change must respect:

- **Boundary.** Both bootstrap paths, `bootstrap_unprivileged` and
  `bootstrap_with_root`, call `reuse_existing_password` immediately after the
  settings paths are resolved and before the sanitized settings are logged, so
  the password file is the one `resolve_settings_paths_*` derived. The
  root/worker path is covered by the parent process; the worker never learns
  about it.
- **Command and query.** `stored_cluster_password` is the query: it reads,
  categorizes, and publishes nothing, so calling it has no observable effect
  beyond its return value. `reuse_existing_password` is the command and the
  only place that emits an event or records a metric, exactly once per call on
  every branch. A failed query carries its bounded label to the command in a
  private `PasswordQueryFailure` rather than emitting where it was found.
- **Precedence.** An explicit `PG_PASSWORD` always wins and short-circuits the
  file read, so a cluster whose stored file has been lost stays usable.
- **Fail closed.** A data directory that holds a cluster whose password file is
  missing, unreadable or empty fails the bootstrap with the two remedies named,
  rather than starting an unreachable server. Only "not found" on the
  `PG_VERSION` probe means "no cluster"; a permission failure is propagated, so
  an unsearchable directory cannot masquerade as a fresh one.
- **Bounded reads.** The query is public and takes any path, so the password
  file is refused unless it is a regular file within a 4 KiB cap. The path is
  opened once, read-only and with `O_NONBLOCK` on Unix, and the type and size
  checks both read the metadata of that opened handle. Classifying the path and
  then opening it would leave a window in which the path is replaced, and a
  FIFO substituted into that window blocks an ordinary open until a writer
  appears, hanging the bootstrap rather than failing it. `O_NONBLOCK` closes
  the window without reintroducing the hang: a read-only open of a writerless
  FIFO returns at once, and the handle is then refused for not being a regular
  file. Windows needs no flag, having no filesystem FIFO to wait on.

### Why a metrics seam rather than a metrics crate

Every subsystem here reports through bounded `tracing` events, which a consumer
can filter but not readily aggregate. A count is the other thing. The crate
takes no metrics dependency, because a library should not choose one on its
consumer's behalf.

- **Shape.** `Metric` is an enum whose every variant carries a bounded label
  set and nothing else, so no password or path can reach a metric: the
  requirement is a property of the type rather than something a reviewer has to
  police. `PasswordReuseOutcomeMetric` keeps `ProbeFailed` and `UnreadableFile`
  distinct even though both map to `ClusterPasswordUnreadable`, because the
  label would otherwise collapse two different operational failures.
- **Scope.** Installation is process-wide and returns a guard that restores the
  previous recorder on drop, matching the crate's other process-wide hooks.
  With no recorder installed, recording is a lock, a branch and a return.
- **Dispatch.** `observability::record` clones the installed handle out under
  the read lock and releases the lock before calling the consumer's callback.
  It must stay that way: both routes back into the slot, installing and
  dropping a guard, take the write lock, so holding the read lock across the
  callback deadlocks a recorder that uses either. The clone is also what keeps
  a recorder alive when a callback uninstalls itself part-way through.
- **Label sets.** The returned `PasswordReuseOutcome` carries the three success
  results. The `outcome` field of the `password_reuse` event carries seven,
  those three plus the four failures, which return an error rather than an
  outcome. `PasswordReuseOutcomeMetric` is the seven-value set.

## Implementation update: prebuilt extension hook (v0.6.0)

The Theseus binaries carry only contrib extensions, and the estate forbids
building an extension from source in a consumer's CI, so v0.6.0 adds a hook
that installs prebuilt, digest-verified archives published by
`df12-pg-extensions`. The decisions recorded here are the ones a future change
must respect:

- **Boundary.** The hook is a post-setup step (`cluster::extension_hook`)
  that every lifecycle runs after `Setup` and before `Start`: the synchronous
  and asynchronous in-process paths, the root worker path (the parent process
  writes; the worker never learns about extensions) and the CLI's setup-only
  path, which runs the hook without a `Start`.
- **Ordering invariant.** Binary-cache population moved from after `Start`
  to just before the hook, so the shared binary cache only ever holds the
  pristine Theseus tree. Extension files live in the per-run install tree and
  are re-installed (idempotently, by digest) on every bootstrap.
- **Matching.** An archive is selected on the running PostgreSQL major
  **and minor** together with the crate's compile target. Theseus's third
  version component is a build number rather than a PostgreSQL release, so it
  is not compared. Selection is deliberately narrower than loading: a module
  built for one major would load into every minor of it, because the server's
  magic block checks the major and the layout constants only, but the manifest
  pins one digest per name, version and target, so accepting a neighbouring
  minor would install bytes the consumer's pinned manifest digest does not
  describe for the server actually running. There is no cross-minor fallback;
  adding one would be an explicit opt-in.
- **Fail closed.** Every failure is a `BootstrapErrorKind::Extension*` and
  the server does not start; nothing is ever compiled.
- **Trust.** The manifest digest pins every archive digest; archives are
  re-hashed from the bytes that are written, entries are validated in full
  before the first write, and downloads insist on HTTPS (loopback excepted).

`docs/extensions.md` is the user-facing contract; the developers guide
describes the modules.

## Implementation update (2026-12-10): extension-install metrics

The prebuilt extension hook computed network, cache, decompression and
installation outcomes but recorded none of them, so a slow or intermittently
failing bootstrap had only tracing to explain it. The existing metrics seam now
carries five extension counts:

- **Types.** `src/observability/extension.rs` defines
  `ExtensionHookOutcomeMetric`, `ExtensionCacheStateMetric`,
  `ExtensionDownloadMetric` (outcome, target and attempt count),
  `ExtensionArchiveOutcomeMetric` and `ExtensionFileOutcomeMetric`. Each is
  `#[non_exhaustive]`, and `Metric` gains one variant for each. Every label is
  a closed enum: no name, URL, path, digest or message can reach a metric.
- **Mapping.** `src/extensions/metrics.rs` maps outcomes the pipeline already
  computes onto those labels and is the only place an extension recording site
  calls `observability::record`.
- **Hook terminal.** The hook records one terminal outcome per configured run:
  `Installed`, or the `BootstrapErrorKind::Extension*` that ended it, with
  `OtherFailure` for any other kind. The mapping lists every non-extension kind
  explicitly, so a future `Extension*` kind fails to compile until it is
  mapped. A hook with nothing declared records nothing, and the terminal is
  recorded outside the install pipeline so a direct `install_extensions` call
  is not counted as a hook run.
- **Delivery boundary.** Cache and archive-download labels are captured while
  the per-digest cache lock is held but delivered after the guard drops.
  `observability::record` calls the consumer's recorder inline, so delivering
  under the lock would deadlock a recorder that re-enters acquisition for the
  same key. On a miss the callback therefore arrives after the cache cleanup
  attempt and, if reached, the replacement download attempt and its size and
  digest checks; the rustdoc and `docs/extensions.md` state that boundary. The
  manifest download records immediately, and
  `src/extensions/tests/acquire_reentrant.rs` pins the lock-ordering safety.
- **Validation and files.** Archive validation records its first refusal or
  `Accepted`, and each file records `Written` or `Reused`. A write failure
  records no file outcome and no second archive outcome.
- **Tests.** A thread-scoped capture under `serial(metrics_recorder)` proves
  exact emission; a property test covers bounded retry sequences, and a
  behavioural scenario covers a first install and a reinstall through the
  public API.

## Implementation update: bounded retry of transient bootstrap failures (after v0.6.0)

The shared-cluster singletons cache their first failure for the life of the
process, and under `cargo nextest` every test binary is its own process, so one
failed download used to fail a whole binary's database tests.
`test_support::bootstrap_retry` now sits between each singleton and
`TestCluster::new_split` or `TestCluster::new`. The decisions a future change
must respect:

- **Classify by type, never by message.** A failure is transient when its
  kind is `ExtensionArchiveUnavailable`, or when its report's cause chain holds
  a `postgresql_embedded::Error::IoError`, an `ArchiveError` whose archive
  error is `IoError` or `RepositoryFailure`, or the crate's `LifecycleTimeout`.
  `LifecycleTimeout` replaces the text-only timeout report so that timeouts can
  be recognized by type; its message is unchanged. Everything else, including
  every untyped report, is deterministic and is returned at once.
- **A cache hit is not re-downloaded.** The binary cache holds extracted
  trees, not archives, so a retry after a cache hit would copy the same tree.
  `start_postgres` wraps a lifecycle failure that followed a cache hit in
  `CachedBinariesUsed`, unless its kind is an extension kind: those come from
  the hook, not the cached tree. With the marker, an I/O or archive cause is no
  longer transient, while a timeout stays transient, and the report tells the
  user to remove the entry. An unmarked `ExtensionArchiveUnavailable` stays
  transient after a cache hit. The retry deliberately does not invalidate the
  entry itself: another process may hold it under the shared cache lock, and
  deleting a shared entry from inside a test is a heavier act than failing once
  with a clear remedy.
- **Bounded, and never masking.** Three attempts in all, one then two seconds
  apart. A transient failure that persists is returned with its kind and the
  attempt count, and the singleton caches that failure as before. The
  singleton's cached-failure contract is unchanged; only what counts as the
  first failure moves.
- **Scope.** Only the singletons retry. `TestCluster` constructors called
  directly do not, and root-privileged bootstraps report worker failures as
  text, so they carry no typed cause and are never retried.
- **Dependency lockstep.** Naming the archive error variants needs
  `postgresql_archive` as a direct dependency at the version
  `postgresql_embedded` uses. A unit test builds
  `postgresql_embedded::Error::ArchiveError` from this crate's
  `postgresql_archive::Error`, so a version split fails to compile rather than
  silently disabling the retry.

The warm-up half of the same problem needs no new code: the `pgtestkit` binary
already downloads, verifies and fills the binary cache, and its setup-only path
runs the extension hook. The users' guide documents it as the CI step that
keeps network access out of the test processes.

## Implementation update: a reaped cluster's password file (after v0.6.0)

`postgresql_embedded` writes the superuser password to the install tree's
password file only when the file is absent, then hands it to `initdb`. The exit
hook reaps the data directory but not that file. So in a persistent install
root the next process initialized a fresh cluster with the reaped cluster's
password, while its settings carried a new one, and could not log in. This was
issue #259, reproduced in 0.6.0 with `PG_EMBED_ROOT`. The same shape existed in
0.5.x under the default per-user root, where a per-run root masked it.

- **Rule.** When the data directory holds no cluster (no `PG_VERSION`),
  `prepare::stale_password` removes the password file before `setup`, on the
  unprivileged and root paths alike, whatever `PG_PASSWORD` says.
  `postgresql_embedded` then writes the password the bootstrap reports. A
  cluster that exists keeps its file, because password reuse reads it.
- **Fail closed.** A stale path that cannot be removed fails the bootstrap
  with `ClusterPasswordUnreadable`. `initdb` never reads a file the bootstrap
  could not clear.
- **Diagnostics.** `connect_admin` keeps the `postgres` error as the report's
  source and names its cause in the message. `tokio_postgres` displays a
  server-side failure as `db error`, with the reason only in its source.
- **Tests.** `tests/fresh_cluster_per_process.rs` runs two child processes in
  one root, one after the other, and requires both to connect: once with
  generated passwords, and once with `PG_PASSWORD` on the second. Without the
  rule, both cases fail with `password authentication failed`.

## Implementation update: per-cluster data directories (after v0.6.0)

A data directory derived from a root now holds one directory per cluster, so
concurrent test processes sharing a root no longer collide (#261). Each
cluster's slot has a liveness lock that its process holds until exit, and a
bootstrap sweeps slots whose lock it can take, stopping any server a dead owner
orphaned. Populating an install tree takes turns under a setup lock, which a
start releases after a cache hit. An explicit `PG_DATA_DIR` keeps the
single-directory behaviour.
[ADR 005](adrs/adr-0005-per-cluster-data-directories.md) records the decision
and the alternatives.

### Implementation update (2026-10-27): PostgreSQL archive compatibility

- **Default version.** Bootstrap accepts any PostgreSQL release when no
  configuration source supplies `version_req`. A short-lived default pin to
  `=18.6.0` (0.6.3 to the 0.7.0 development builds) is removed.
  `PG_VERSION_REQ` and the configuration file's `version_req` remain explicit
  overrides.
- **Installed versions.** When the installation root contains versioned
  subdirectories, bootstrap selects the highest installed version accepted by
  the effective requirement. A candidate must contain `bin/`; semver names
  rejected by the requirement are ignored. Names that do not parse as semver
  remain lexical fallbacks when no eligible versioned candidate exists.
- **Archive limitation, resolved in 0.7.0.** PostgreSQL archives from 18.6.1
  onward store many `share/timezone` files as tar hard links, which
  `postgresql_archive` before 0.22.0 dropped. The project now declares Rust
  1.94 and requires `postgresql_embedded` and `postgresql_archive` 0.22.0,
  which extract hard links, so the pin is unnecessary.
  `tests/timezone_regression.rs` keeps the end-to-end check against an unpinned
  cluster.

## Implementation update (2026-12-05): OrthoConfig 0.12 configuration selection

The `ortho_config` 0.12.0 upgrade changes how the loader treats explicit
selections and environment overlaps. Four rules are now part of the
configuration contract:

- A non-empty `PG_CONFIG_PATH` is a required selection. A missing, unreadable,
  malformed, or non-regular selected file fails the load even when `.pg.toml`
  is discoverable.
- An unset or empty `PG_CONFIG_PATH` selects nothing, so automatic discovery
  of `.pg.toml` and the platform configuration files still applies.
- An environment path set as both a scalar and an object (for example
  `PG_PORT` beside `PG_PORT__NESTED`) is a configuration error rather than a
  silent precedence win.
- One `extends` chain may contain at most 64 files, counting the file that
  starts the chain; a deeper chain fails with
  `OrthoError::ExtendsDepthExceeded`.

The rules keep a broken explicit selection visible instead of falling back to a
different file, and they bound the work an environment or `extends` source can
cause. `docs/v0-9-0-migration-guide.md` records the actions for consumers, and
`tests/config_discovery.rs` pins the failure and boundary cases.

### Implementation update (2026-12-10): dedicated Loom lane

The Loom models left the general CI job. `make test-loom` now runs
`scripts/loom_runner.py`, which builds the library test binary once, validates
its ignored-test listing against `.config/loom-models.toml`, and executes each
model under an explicit exploration profile. The dedicated
`.github/workflows/loom.yml` runs the `pr` profile on pull requests and the
larger `scheduled` profile on the daily `45 17 * * *` UTC schedule; the
`cargo test --features "loom-tests" --lib -- --ignored` invocation recorded in
the 2026-01-13 update is superseded. `docs/developers-guide.md` holds the
profile bounds, the report contract and the triage procedure.

### Implementation update (2026-12-15): Loom schedule gate

The daily `45 17 * * *` UTC run of `.github/workflows/loom.yml` now starts with
`scripts/loom_schedule_gate.py`, after checkout and before any cache or
toolchain step. The trigger stays cheap: the gate decides whether this commit
has any exploration left to pay for, and the cache restorations, both toolchain
setups and the model run are skipped when it does not.

The gate skips model exploration only when an earlier `schedule` run of this
workflow, and its model step, both completed with `success` on the same
`github.sha`; a run that passed its model step and then failed later is still a
failed attempt and is not proof. A green workflow whose model step was skipped
is not proof, and neither a pull request nor a manual dispatch supplies proof,
including one that chose the deeper profile. In every other case the gate
explores, and it fails open: a refused, unreadable or timed-out history is
reported and the lane runs. The event SHA is used throughout, never a fresh
lookup of a moving branch, so a skip can only name the commit this run checked
out. The proof rule, the request bounds and the fail-open behaviour are
recorded in `docs/developers-guide.md`, section "The schedule gate".

Because a skipped day is itself a scheduled run, and the current run also
occupies a slot, four consecutive skips on an unchanged commit push the
original proof off the five-run window, and the fifth day's run re-explores.
This is a deliberate bounded safety net: an unchanged `main` is re-verified at
most once every five days, which costs one run and confirms the models still
pass on a commit nobody has touched.

A pull request run and a manual dispatch are unchanged, and both still explore
unconditionally. The decision recorded here is threefold: exploration is paid
for only when it is new; any doubt is resolved in favour of running; and a
direct push that changes `main` is treated as a merge, so several merges
between two daily triggers coalesce into one exploration on the newest commit.
This is a CI-lane policy rather than a library design choice, so it is recorded
here and in the developer guide, not as an ADR.

## Implementation update: shared shutdown registration coordinator (2026-12-11)

The shutdown-hook registration protocol no longer lives in
`src/cluster/shutdown_hook/mod.rs`. The reserve, wait, commit, rollback and
snapshot transitions moved to `src/cluster/shutdown_hook/coordinator.rs`, which
takes its synchronization through `RegistrationSync` and its external work
through `RegistrationEffects`.

- `StdRegistrationSync` wraps `std::sync::Mutex` and `Condvar` for production;
  the Loom models implement the same trait with `loom::sync`. Both therefore
  exercise the same decision points rather than parallel copies.
- `RegistrationEffects` separates the PID-file preflight, the `libc::atexit`
  callback installation and the platform failsafe, so the coordinator can order
  them without holding the slot lock.
- A `Reservation` drop guard returns the slot to `Empty` on an error or an
  unwind, preserves a recorded callback installation so a retry never installs
  a second callback, and wakes waiters.
- `snapshot` is the non-blocking read used by the exit callback. A busy or
  unpublished slot yields no work; publication can complete and release the
  slot before registration returns.
- The verified coordination properties, assumed external effects and
  unsupported exit windows are recorded in `docs/developers-guide.md` and
  `docs/execplans/3-2-2-loom-shutdown-registration-coordination.md`.

## Implementation update (2026-12-15): the documented `fixtures` surface

Issue [#487](https://github.com/leynos/pg-embed-setup-unpriv/issues/487)
recorded that the user-facing guides taught `test_support::test_cluster`, but
`test_support` is `#[doc(hidden)]`, so docs.rs showed neither the module nor
the fixtures. The supported surface now lives in a documented module,
`pgtestkit::fixtures`, which re-exports the three `rstest` fixtures
(`test_cluster`, `shared_test_cluster`, `shared_test_cluster_handle`) and the
shared-cluster helpers (`shared_cluster`, `shared_cluster_handle`,
`shared_cluster_handle_with`).

- `fixtures` is the supported, documented path.
- `test_support` stays `#[doc(hidden)]` because it also holds crate plumbing
  (the root-operation hook, `CapabilityTempDir`, `hash_directory`, the logging
  capture helpers, `worker_binary_for_tests` and the `Postmaster*` re-exports).
- The `test_support::…` fixture paths remain silent aliases, so the move is
  additive and no downstream import breaks.
- `dummy_environment`, `dummy_settings`, `ensure_worker_env` and `test_runtime`
  are not part of the supported surface and stay in `test_support`.
- `BootstrapResult` is a documented root export rather than a hidden one.

The maintainer guidance lives in
[`docs/developers-guide.md`](developers-guide.md#the-supported-fixtures-surface-and-the-hidden-test_support-module).

## Implementation update (2026-12-22): injected environments for shared clusters

`fixtures` exports `shared_cluster_handle_in`,
`shared_cluster_handle_with_config_in`, `injected_env` and `injected_env_with`.
They use the existing handle singleton.

- **First initializer decides.** A later comparing call reuses its result,
  success or cached failure, only if it would read the same values. A silent
  reuse would hand a caller a cluster built from another environment.
- **The reads define compatibility.** The singleton records the lookups made
  through the first source rather than consulting a list, which would drift
  from the code. `PG_*` settings are compared as the loaded `PgEnvCfg`, so
  unrecognized names do not count, and `PATH` is compared through the worker
  bootstrap chose.
- **Errors reuse the configuration error.** They name variables, never values,
  and say when the first attempt failed. No error type or variant was added.
- **Existing callers are unaffected.** `shared_cluster_handle`,
  `shared_cluster_handle_with` and the `test_support` functions supply no
  environment to compare, and keep their behaviour.
- **Limit.** A first attempt that fails early records only what it read by
  then. A later difference in an unread variable replays the cached failure.

## Implementation update (2026-12-22): configuration formats in v0.9.1

`pgtestkit` no longer enables a YAML parser, because one cannot be resolved
reliably on the declared Rust version, so it reads no YAML configuration file
unless another dependency enables YAML on the shared `ortho_config`. Without
that, loading refuses a YAML file that 0.9.0 would have reached, including a
malformed one that 0.9.0 could not have loaded. With `json5` disabled, a JSON
or JSON5 file that ranks first ends the search without a refusal. `json5` is a
default feature, and the `yaml` feature remains but is inert. See the
[users' guide](users-guide.md) and the
[v0.9.1 upgrade note](v0-9-1-migration-guide.md).
