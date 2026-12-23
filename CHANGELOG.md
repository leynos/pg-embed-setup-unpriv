# Changelog

All notable changes to this crate are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## 0.9.1

A compatibility release for `pgtestkit`. A project that loads YAML
configuration, sets `default-features = false`, or keeps an old installation
directory should read the [v0.9.1 upgrade note](docs/v0-9-1-migration-guide.md)
first.

### Configuration formats

- Fix: YAML support could not be built on the declared Rust 1.94: its parser can
  resolve, for a consumer on Cargo resolver 2, to a release that needs a newer
  compiler. YAML configuration files are no longer read; use TOML or JSON5.
  Loading fails, naming the file, where 0.9.0 would have loaded one. YAML is
  due to return once `ortho_config` has a release with a newer parser. The
  `yaml` feature name remains, empty, so that manifests naming it still
  resolve. The YAML items are also gone from the `pgtestkit::ortho_config`
  re-export.
- The `json5` and `toml` Cargo features now control the matching `ortho_config`
  format features. `json5` is a default feature, and TOML stays enabled because
  `ortho_config` 0.12.0 requires it, so a consumer can turn JSON5 off with
  `default-features = false` (#531). **A project that already sets
  `default-features = false` and loads `.json` or `.json5` files must now ask
  for `json5`.** See the [v0.9.1 upgrade note](docs/v0-9-1-migration-guide.md).

### Supplied environments

- `fixtures::shared_cluster_handle_in` and
  `fixtures::shared_cluster_handle_with_config_in` build the shared cluster
  from a supplied environment. A later call whose environment differs in a
  value bootstrap read returns a configuration error that names the variables.
- `fixtures::injected_env` and `fixtures::injected_env_with` build those
  environments from the process values and stage the worker binary.

### Stale binary cache entries

- A binary cache entry that lacks `share/timezone/UTC` or `Etc/UTC`, as releases
  0.4.0 to 0.6.3 could write, is no longer served. It counts as a miss and is
  repaired from a fresh copy
  ([#552](https://github.com/leynos/pg-embed-setup-unpriv/issues/552)). An
  installation directory in the same state that no good cache entry overwrites
  now fails the bootstrap with an error naming it. Before deleting it, follow
  the
  [v0.9.1 upgrade note](docs/v0-9-1-migration-guide.md#3-delete-a-stale-installation-directory),
  which protects data and the stored password. See
  [binary cache troubleshooting](docs/cache.md#cache-entries-and-stale-time-zone-data).
- A tree that cannot be read is not treated as stale. An unreadable cache entry
  is left alone with a warning, and an unreadable installation fails the
  bootstrap with the I/O error.
- Copying into the cache or an installation directory replaces a symlink rather
  than writing through it.

### Changed messages

- The missing-worker error now says how to install `pg_worker` with
  `cargo binstall`, as well as from source, and names
  `TestBootstrapConfig::with_worker_binary`.

### Cleanup fixes

- `TemporaryDatabase::drop_database` and `force_drop` clean up once. The
  consumed guard no longer tries again, which logged a spurious warning (#542).

### Platform support

- Ubuntu 26.04 is supported according to the PostgreSQL archive version; the
  users' guide records which archives need host libraries (#534).

### Documentation

- The users' guide explains how to name `pg_worker` for test launchers that do
  not inherit `PATH` (#520), and that the `pgtestkit` command needs it (#526).
- The v0.9.0 migration guide and this change log list every removed public item
  (#521).
- A [migration guide index](docs/migrations.md) covers upgrades across several
  releases (#524).
- The users' guide corrects how far a shared cluster is shared under
  `cargo nextest`, distinguishes the two shared clusters, and shows cloning a
  template through a handle and keeping the source of a migration error (#553).

## 0.9.0

The v0.9.0 release targets both `pg-embed-setup-unpriv` and `pgtestkit`, with
the same release code. The old package name will not be used again. Later
releases use only `pgtestkit`.

### Renamed

- The Cargo package, Rust crate path, and setup binary are `pgtestkit` in the
  new-name package. The old-name package retains its historical names.
- The GitHub repository remains
  <https://github.com/leynos/pg-embed-setup-unpriv>.
- The `pg_worker` binary, `PG_*` environment variables, `.pg.toml`,
  `pg_embed::observability` log target, and cache and data directory layouts
  keep their names. See the
  [v0.9.0 migration guide](docs/v0-9-0-migration-guide.md) for the name mapping
  and migration steps.

### Breaking changes

- Every cluster lifecycle now runs in `pg_worker`, including unprivileged
  execution and Windows. Bootstrap preparation can still succeed without a
  worker so settings can be inspected, but starting, stopping, or cleaning up a
  cluster reports `BootstrapErrorKind::WorkerBinaryMissing` when no worker is
  available. Install `pg_worker` on `PATH`, set `PG_EMBEDDED_WORKER`, or pass
  its path with `TestBootstrapConfig::with_worker_binary`.
- The library no longer changes the caller's process environment. The prepared
  `HOME`, XDG, `PGPASSFILE`, `TZ`, and `TZDIR` values travel to the worker in
  the request payload. `ScopedEnv`, `test_support::scoped_env`,
  `test_support::ensure_worker_env`, `ClusterGuard::with_worker_guard`, and
  `TestCluster::with_worker_guard` are removed. In place of
  `ensure_worker_env`, name the worker with `PG_EMBEDDED_WORKER`, `PATH`, or
  `TestBootstrapConfig::with_worker_binary`.
- Environment-aware entry points are added: `run_with_env`,
  `bootstrap_for_tests_with_env`, `bootstrap_for_tests_with_config_and_env`, the
  `TestCluster` `*_with_env` and `*_with_config_and_env` constructors, and
  their async counterparts. They accept an `ortho_config::EnvSource` instead of
  reading the process environment.
- `TestBootstrapSettings` gains `orphan_watcher_enabled`, and
  `binary_cache_dir` always names the directory materialized during bootstrap.
- A non-empty `PG_CONFIG_PATH` now names a required configuration file. A
  missing, unreadable, or malformed selection fails the load even when a valid
  `.pg.toml` is available. An unset or empty `PG_CONFIG_PATH` still selects
  nothing, and automatic `.pg.toml` discovery is unchanged.
- Nested environment keys merge as siblings. A path set as both a scalar and
  an object is now a configuration error. `PG_` names split on `__`, so
  `PG_PORT` beside `PG_PORT__NESTED` is rejected instead of silently resolved.
- An `extends` chain in a user `.pg.toml` may name at most 64 files, counting
  the file that starts the chain. A deeper chain fails with
  `OrthoError::ExtendsDepthExceeded`.

### Extension metrics

- `observability::Metric` gains five variants for prebuilt extension
  installation: `ExtensionHook`, `ExtensionCache`, `ExtensionDownload`,
  `ExtensionArchive`, and `ExtensionFile`, with seven new public value types
  beside them. Their labels are closed enums, so no name, URL, path, or digest
  can reach a metric. `Metric` is `#[non_exhaustive]`, so a recorder with a
  wildcard arm keeps compiling.

### Documentation and public fixtures

- The `rstest` fixtures and shared-cluster helpers now appear on docs.rs under
  the documented `fixtures` module. Existing `test_support::…` fixture paths
  remain available as re-exports. `BootstrapResult` is a documented root export.
- The users' guide opens with a first passing test and a goal-to-section table.
  The README follows the same first-test structure.
- Every fenced example in the README, users' guide, and v0.9.0 migration guide
  is tested. Rust examples compile under `make test-doc`, and other examples
  are checked against the manifest, binary, and real error messages. This
  corrects three examples that imported the private `error` module and one that
  called the now-`unsafe` `std::env::set_var`.

### Fixes

- The unprivileged bootstrap clears upstream's `temporary` flag for every
  layout, so `CleanupMode::None` preserves the data directory as documented.

### Dependency updates

- The crate requires `ortho_config` 0.12.0 (it was 0.11.0). A project that
  passes its own environment source to `PgEnvCfg::load_with_env` or calls
  `OrthoConfig` trait methods on `PgEnvCfg` must use the matching 0.12 traits.
  The `json5`, `yaml`, and `toml` features remain enabled.

### Release process

- After the initial manual upload of `pgtestkit`, the release workflow uses
  crates.io Trusted Publishing. It verifies registry bytes before making the
  GitHub release public. The final old-name package has a separate manual
  route. See [Releasing the crate](docs/releasing.md) and
  [ADR 007](docs/adrs/adr-0007-publish-through-trusted-publishing.md).
- A tag push is the `Release` workflow's only trigger. An interrupted release
  is completed by re-running the failed jobs of the same run.
- Every pull request runs a `Release dry run` workflow, which packages the
  crate as a release would without holding a publication credential.
- `make all` includes `test-release-scripts`. `make package-crates` and
  `make publish-check` package the crate and rehearse publication locally.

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
