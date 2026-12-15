# Changelog

All notable changes to this crate are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## Unreleased

### Breaking changes

- Every cluster lifecycle now runs in `pg_worker`, including unprivileged
  execution and Windows. Bootstrap preparation can still succeed without a
  worker so settings can be inspected, but starting, stopping or cleaning up a
  cluster reports `BootstrapErrorKind::WorkerBinaryMissing` when no worker is
  available. Install `pg_worker` on `PATH`, set `PG_EMBEDDED_WORKER`, or pass
  `TestBootstrapConfig::with_worker_binary`.
- The library no longer changes the caller's process environment. The prepared
  `HOME`, XDG, `PGPASSFILE`, `TZ` and `TZDIR` values travel to the worker in
  the request payload. `ScopedEnv`, `test_support::scoped_env` and
  `TestCluster::with_worker_guard` are removed.
- Environment-aware entry points are added: `run_with_env`,
  `bootstrap_for_tests_with_env`, `bootstrap_for_tests_with_config_and_env`, the
  `TestCluster` `*_with_env` and `*_with_config_and_env` constructors, and
  their async counterparts. They accept an `ortho_config::EnvSource` instead of
  reading the process environment.
- `TestBootstrapSettings` gains `orphan_watcher_enabled`, and its
  `binary_cache_dir` is now always the directory materialized during bootstrap.
- A non-empty `PG_CONFIG_PATH` now names a required configuration file. A
  missing, unreadable, or malformed selection fails the load even when a valid
  `.pg.toml` is available. An unset or empty `PG_CONFIG_PATH` still selects
  nothing, and automatic `.pg.toml` discovery is unchanged.
- Deeply nested environment keys under one path are merged as siblings, and a
  path set as both a scalar and an object is now a configuration error. `PG_`
  names split on `__`, so `PG_PORT` beside `PG_PORT__NESTED` is rejected rather
  than silently resolved.
- An `extends` chain in a user `.pg.toml` may name at most 64 files, counting
  the file that starts the chain. A deeper chain fails with
  `OrthoError::ExtendsDepthExceeded` instead of loading without a bound.

See the [v0.9.0 migration guide](docs/v0-9-0-migration-guide.md) for the
actions these changes require.

### Documentation

- The `rstest` fixtures and shared-cluster helpers now appear on docs.rs under
  a documented `fixtures` module, with module-level documentation and a
  first-test example. `test_cluster`, `shared_test_cluster`,
  `shared_test_cluster_handle`, `shared_cluster`, `shared_cluster_handle` and
  `shared_cluster_handle_with` moved there; the internal `test_support` module
  stays hidden because it also holds test plumbing. The existing
  `test_support::…` paths remain as re-exports, so the change is additive.
  `BootstrapResult` is no longer `#[doc(hidden)]`, so the return type used by
  most guide examples is discoverable. The README, users' guide, migration
  guide and the two `rstest` companions teach the new path.

### Fixes

- The unprivileged bootstrap now clears upstream's `temporary` flag for every
  layout, so `CleanupMode::None` keeps the data directory as documented. Before
  this, dropping an unprivileged test cluster removed the directory even when
  cleanup was disabled, which defeated the playbook example's promise that a
  later run reuses the cluster.

### Dependency updates

- The crate requires `ortho_config` 0.12.0 (it was 0.11.0), so a project that
  pins `ortho_config` itself must move to 0.12 to share one copy. The `json5`,
  `yaml`, and `toml` features remain enabled.

### Release process

- The `Release` workflow now publishes the crate to crates.io through Trusted
  Publishing, in place of a manual `cargo publish` with a stored token. A tag
  push packages a release candidate, publishes it with lading under a
  short-lived credential that one job holds, and compares what crates.io serves
  with the candidate before the GitHub release becomes public. The release also
  carries the crate archive and its `.sha256` sidecar beside the
  `cargo binstall` archives. See [Releasing the crate](docs/releasing.md) and
  [ADR 007](docs/adrs/adr-0007-publish-through-trusted-publishing.md).
- The `Release` workflow no longer accepts a manual dispatch. A tag push is its
  only trigger, and an interrupted release is completed by re-running the
  failed jobs of the same run.
- Every pull request now runs a `Release dry run` workflow, which packages the
  crate as a release would without holding any credential.
- `make all` gains `test-release-scripts`, which tests the release scripts on
  Python 3.14 through `uv`. `make package-crates` and `make publish-check`
  package the crate and rehearse its publication locally.

### Testing

- The `ui` public-surface fixtures now compile as modules of the `ui`
  integration test instead of through nested `trybuild` builds. The test no
  longer measures shared compiler-queue latency, and the 900 s nextest override
  and the Make warm-up step are removed (#383).

## 0.8.0

This release is breaking for callers that build `TestBootstrapSettings` with a
struct literal: set the new `runtime_preflight` field. It folds in
`0.8.0-beta1`, a prerelease that carried the same changes apart from the
test-isolation work below.

### Dependencies

- The crate requires `ortho_config` 0.11.0 (it was 0.9.0), so a project that
  pins `ortho_config` itself must move to 0.11 to share one copy.

### Test-environment isolation

- The `ScopedEnv` tests in `src/env/tests` now run each body in a child copy of
  the test binary, so those tests no longer change the test process's
  environment and need no `#[serial]` marker. Other tests that go through
  `scoped_env` are unchanged. The cluster-fixture tests' snapshot guard and
  leak probe now live in `tests/test_cluster_fixture/env_reset.rs`, and the
  helper smoke test that mutated the process environment in every integration
  binary is removed. No public API changes.

### Runtime-compatibility preflight

- The bootstrap now checks the staged `postgres`, `initdb` and `pg_ctl`
  executables, and the installed extension libraries, for shared libraries the
  host cannot resolve, and fails with a typed, actionable error
  (`BootstrapErrorKind::RuntimeIncompatible`, carrying a
  `RuntimePreflightError`) naming the binary, each missing SONAME, the host, the
  `PostgreSQL` version, the archive source and the remedies. Before this, an
  incompatible host (for example Ubuntu 26.04, which lacks `libxml2.so.2`)
  failed with an opaque start-up error. The check uses `ldd` on Linux, is
  remembered per staged archive and host, and is skipped on other platforms. A
  host without `ldd` fails with
  `BootstrapErrorKind::RuntimeCheckIndeterminate`; opt out with
  `TestBootstrapConfig::with_runtime_preflight(RuntimePreflight::Skip)`.
- `TestBootstrapSettings` gains a public `runtime_preflight` field. A caller
  that builds the struct with a literal must set it.
- The users' guide lists the supported host images, their runtime packages and
  the Ubuntu 26.04 gap.

## 0.7.0

This release raises the minimum supported Rust version to 1.94.

### Rust 1.94 minimum

- `rust-version` is now 1.94 (it was 1.92), and the crate requires
  `postgresql_embedded` and `postgresql_archive` 0.22.0, which declare 1.94. A
  project on an older toolchain must upgrade before adopting 0.7.0. The
  Dependabot ignore entries for `postgresql_embedded` and `postgresql_archive`
  versions `>= 0.20.3` are removed.

### Slot claim and build script

- A slot claim now holds `.claim-guard` across both the dead-slot sweep and the
  creation and locking of the next slot. Before, the sweep ran before the guard
  was taken, so a concurrent bootstrap could open and lock a newly created but
  not-yet-locked `.lock` file in the gap. The owner then failed with "slot lock
  is already held", and the shared test-cluster singleton cached that failure
  for the process. A regression test pauses the first claim in its sweep and
  after its slot is created and checks that a second claim waits for the guard.
- `build.rs` registers and emits `privileged_unix_platform` directly with
  `cargo:rustc-check-cfg` and `cargo:rustc-cfg`, and the `cfg_aliases` build
  dependency is gone. Its macro expansion triggered a future-incompatible
  trailing-semicolon warning on current toolchains. The cfg is set for Linux,
  Android, FreeBSD, OpenBSD and DragonFly targets, as before.

### Test timing

- Cluster tests get a 300 s per-test allowance, and every test that takes the
  cross-process scenario lock joins the one-slot `serial` group, so nextest
  queues it before the `slow-timeout` clock starts (#247). The tier is 2.25
  times the 132.893 s measured for `test_cluster_fixture`'s
  `fixture_exposes_connection_metadata` run alone; before it, one full
  `make test` timed out sixty cluster tests at 180.00 s. The binaries in the
  tier include the parent tests whose children bootstrap real clusters
  (`durability_defaults`, `fresh_cluster_per_process` and
  `per_cluster_directories`); their isolated roots keep them out of the
  `serial` group, because timeout-tier membership and lock-group membership are
  separate. A completed `flock` wait of one second or more is now reported on
  stderr, so a timeout separates lock queueing from cluster work; a test
  terminated while still blocked emits no line.
- `make test-scripts` now derives the binaries that take the scenario lock
  from the test sources and requires the `serial` group's filter to name them
  (#254). The derivation follows `#[path]` declarations into `tests/support`
  and excludes the lock module's own files, whose uses the group's embedded
  `serial::tests::*` term covers. A binary that starts calling `serial_guard`
  therefore fails the contract rather than timing out on a cold full run, and
  the same check refuses a `platform`-restricted serial override or a test
  group assigned ahead of it.

### Lint toolchain

- The pinned lint toolchain moves from `nightly-2026-04-25` to
  `nightly-2026-10-30` (#357, #371), and the new lints are fixed rather than
  silenced. The 10-30 nightly no longer raises `clippy::cognitive_complexity` on
  `caches_successful_initialization`, so its unfulfilled `#[expect]` is gone.
  `AtomicUsize::fetch_update` is deprecated in favour of `try_update`, but
  `try_update` is only stable from Rust 1.95, above this crate's declared
  minimum, so the privilege-drop counter decrements through a
  `compare_exchange` loop that behaves the same on every supported toolchain. A
  `#[deprecated]` item gains the `since` version the lint now requires, and
  `ExtensionName` gains the `FromStr` implementation Clippy expects alongside
  its existing `TryFrom<&str>`.

### Named time zones on every PostgreSQL release

- The default PostgreSQL version pin to `18.6.0` is dropped. From `18.6.1`
  onward the Linux and macOS archives pack most of `share/timezone` as tar hard
  links, which `postgresql_archive` before 0.22.0 silently dropped, so every
  session that named a zone failed with
  `invalid value for parameter "TimeZone": "UTC"` (#351, leynos/mxd#665).
  `postgresql_archive` 0.22.0 extracts hard links, so an unset `PG_VERSION_REQ`
  accepts any release again. `PG_VERSION_REQ` still selects a version. A cache
  entry that an older release extracted still lacks `share/timezone/UTC`;
  delete it once (see `docs/cache.md`). The named-time-zone regression test now
  runs against an unpinned cluster.
- An installation directory holding several version subdirectories now
  resolves to one the settings' version requirement accepts, instead of always
  taking the highest. Without this an exact pin would be undone by a newer
  directory left behind by an earlier run.

### Non-durable test clusters

- Test clusters are non-durable by default (#297). `TestCluster`,
  `shared_cluster_handle()` and `bootstrap_for_tests()` run `initdb --no-sync`
  and set `fsync`, `synchronous_commit` and `full_page_writes` off, which cuts
  cluster start times sharply on loaded or shared-disk hosts. The setup-only
  `run` function and the binary keep PostgreSQL's durable defaults. Set
  `PG_EMBED_DURABLE=1` to opt out; a test that depends on durability must. The
  first cluster in a cold install tree still runs the synced `initdb`, because
  upstream installs and initializes in one step.

### Orphaned servers

- **A killed test process no longer leaves its server running (Linux).** Before
  a cluster's server starts, the library spawns a small watcher,
  `setsid flock <slot.lock> sh -c …`, that blocks until the kernel releases the
  owner's slot lock and then stops the cluster's `postgres` with `SIGQUIT`, but
  only if `/proc/<pid>/comm` is `postgres` and `/proc/<pid>/cwd` is the data
  directory. It needs no helper binary, so a library-only test binary is
  covered. A cluster stopped normally, or one whose start fails, ends its
  watcher. Where `setsid` or `flock` is missing, as on macOS, the next
  bootstrap's sweep still reclaims the server (#287). Each watcher decision
  (disabled, not a slot, slot unknown, spawned, spawn failed, released, release
  failed) is also recorded as a `Metric::OrphanWatcher` count through the
  installed `MetricsRecorder`.

### Windows scenario lock

- The Windows scenario-lock test helper retries when creating its lock
  directory reports access denied, which Windows returns while another
  process's removal of the directory is still pending, instead of panicking. A
  path that really cannot be created still fails, at the deadline, with the
  last error in the message (#279).

### Zero-configuration load

- `PgEnvCfg::load()` no longer fails when no `PG_*` variable and no `.pg.toml`
  is present. The `ortho_config` 0.9 bump (#302) made an all-empty
  configuration fail with "invalid type: null, expected struct PgEnvCfg", so a
  bootstrap with no configuration at all errored out on `main`; it now yields
  the default configuration and a debug event records the fallback (#317). A
  configuration file that cannot be read still fails the load.

### Windows test targets

- `cargo test` with default features no longer fails to compile `tests/ui.rs`
  on Windows. The target includes fixtures that need the `cluster-unit-tests`
  surface, so it now declares `required-features` like the other test targets.
  CI checks every target with default features on Windows and macOS so a
  feature-dependent target cannot regress unnoticed (#291).

## 0.6.3

### Concurrent starts

- Concurrent cluster starts no longer take turns through `initdb`. A warm root
  serialized every start behind the install tree's setup lock, so start times
  under `cargo nextest` climbed linearly with the number of processes (#289).
  The lock is released after a binary-cache hit, and the cache copy no longer
  fails on a warm tree's symbolic links, which had made every warm start look
  like a cache miss.

## 0.6.2

### Fixed

- 0.6.1 could not be built on Rust 1.93 or earlier. A direct
  `postgresql_archive` requirement of 0.20.4 pulled in a release that needs
  Rust 1.94 (#286). The requirement is now `0.20.2`, the floor
  `postgresql_embedded` names, so a lockfile resolved for an older compiler can
  pick it.

### Minimum supported Rust version

- `rust-version` is now 1.92, the version `postgresql_embedded` 0.20.2 needs.
  The previous 1.85 was never buildable.

### Added

- `make msrv`, run in CI as the `msrv` job, builds every target at the
  declared `rust-version` against a lockfile resolved for it, so a dependency
  that raises the minimum fails CI instead of a downstream build.

## 0.6.1

### Changed

- Each cluster started from a derived root (`PG_EMBED_ROOT` or the per-user
  default) gets its own data directory under `<root>/data`, so concurrent
  processes no longer share one. See ADR 005 and the users' guide.
- A stale password file left by a reaped cluster is discarded, and a failed
  admin connection keeps its underlying error.
- A shared cluster retries a bootstrap that fails for a transient reason,
  a bounded number of times.
