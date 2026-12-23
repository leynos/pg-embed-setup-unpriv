# Migration guide: v0.8.0 to v0.9.0

Upgrading across several releases? Apply each guide in turn; see the
[migration guide index](migrations.md).

## Who should read this

Read this guide if a project depends on `pg-embed-setup-unpriv` 0.8.0 and is
moving to v0.9.0. This release is available under both the existing package
name and the new name, `pgtestkit`, with the same release code. The old package
name will not be used for later releases.

Projects that continue with the old package name can take its final 0.9.0
release without renaming imports. Projects moving to `pgtestkit` change the
package requirement, Rust crate path, and setup command as described in
[task 8](#8-move-the-dependency-to-pgtestkit). The other tasks apply when a
project uses the affected configuration, environment, worker, fixture,
`ortho_config`, or extension-metrics behaviour.

[Moving from `pg-embed-setup-unpriv`](#moving-from-pg-embed-setup-unpriv) lists
every name that changes, and the ones that do not.

## Impact at a glance

Find the rows that describe the project, and skip the rest.

| Obligation         | Applies when                                             | What to do                                               | Task                                                                      |
| ------------------ | -------------------------------------------------------- | -------------------------------------------------------- | ------------------------------------------------------------------------- |
| Required           | Moving to the new name                                   | Depend on `pgtestkit` `0.9.0` and rename crate paths.    | [8](#8-move-the-dependency-to-pgtestkit)                                  |
| Required           | Staying on the old name                                  | Upgrade to its final `0.9.0` release.                    | [Moving from `pg-embed-setup-unpriv`](#moving-from-pg-embed-setup-unpriv) |
| Required           | A lifecycle starts, stops, or cleans a cluster           | Install or configure `pg_worker`.                        | [5](#5-provide-pg_worker-for-every-lifecycle)                             |
| Required if called | Tests change process environment                         | Use an injected environment source.                      | [6](#6-inject-environment-changes)                                        |
| Required           | `PG_CONFIG_PATH` is non-empty                            | Point it at a readable file, or unset it.                | [1](#1-make-an-explicit-pg_config_path-readable)                          |
| Required if called | A `PG_` path is both a scalar and an object              | Remove or rename one of the two variables.               | [2](#2-remove-scalarobject-environment-overlaps)                          |
| Review if enabled  | A configuration file uses `extends`                      | Keep each chain at 64 files or fewer.                    | [3](#3-keep-extends-chains-within-64-files)                               |
| Required if called | `PgEnvCfg` uses an external `EnvSource` or trait methods | Use `ortho_config` 0.12.                                 | [4](#4-move-a-pinned-ortho_config-to-012)                                 |
| Recommended        | The project pins `ortho_config` for separate use         | Move its requirement to 0.12 so one copy resolves.       | [4](#4-move-a-pinned-ortho_config-to-012)                                 |
| Optional           | A metrics recorder maps variants by name                 | Add arms for the five new variants if they are useful.   | [New extension metrics](#new-extension-metrics)                           |
| Optional           | Fixture imports use `test_support`                       | Prefer the documented `fixtures` module for new imports. | [7](#7-use-the-documented-fixture-module)                                 |

_Table 1: What to do when moving from v0.8.0 to v0.9.0, by circumstance._

## 1. Make an explicit `PG_CONFIG_PATH` readable

The zero-configuration helpers still discover `.pg.toml` and the platform
configuration files. What changes is the meaning of a non-empty
`PG_CONFIG_PATH`: it is now a required selection.

- An unset or empty `PG_CONFIG_PATH` selects nothing, so automatic discovery
  remains in effect.
- A non-empty value must load. A missing, unreadable, malformed, or disabled
  format selected file fails the load even when a valid `.pg.toml` is also
  discoverable. So does a relative selector that the environment source cannot
  anchor, or a broken `extends` chain.

Remove a stale selector to return to automatic discovery, or point it at a
readable file in an enabled format.

### Before: a broken selector fell back to `.pg.toml`

<!-- tested-example: migration-broken-selector -->

```sh
PG_CONFIG_PATH=/missing/app.toml
```

### After: unset the selector to use automatic discovery

<!-- tested-example: migration-unset-selector -->

```sh
unset PG_CONFIG_PATH
```

## 2. Remove scalar/object environment overlaps

The derive splits `PG_` names on `__`, and sibling nested keys merge at any
depth. A path set as both a scalar and an object is now a configuration error.
For example, `PG_PORT=5432` beside `PG_PORT__NESTED=1` is rejected instead of
letting one value silently win.

Remove or rename one of the overlapping variables. The crate's own
configuration fields are flat, so this affects only a stray nested key or a
downstream configuration type.

## 3. Keep `extends` chains within 64 files

A configuration file may name a parent with `extends`. One chain may now
contain at most 64 files, counting the file that starts the chain. A deeper
chain fails instead of loading without a bound. The underlying cause is
`OrthoError::ExtendsDepthExceeded`; a caller of this crate sees it wrapped in
the crate's configuration error, so match on the message shown under
[Common errors and fixes](#common-errors-and-fixes). Consolidate adjacent files
in parent-to-child order so the selected file inherits the same settings. Keep
child overrides and resolve any relative paths from their new location.

## 4. Move a pinned `ortho_config` to 0.12

The crate requires `ortho_config` 0.12.0 (it was 0.11.0). That is a
compile-time requirement for callers that pass their own `EnvSource` to
`PgEnvCfg::load_with_env` or call `OrthoConfig` trait methods on `PgEnvCfg`.
Projects that pin `ortho_config` themselves should move that pin to 0.12 so
that one copy resolves.

### Before: `ortho_config` pin

<!-- tested-example: migration-ortho-config-before -->

```toml
ortho_config = "0.11.0"
```

### After: `ortho_config` pin

<!-- tested-example: migration-ortho-config-after -->

```toml
ortho_config = "0.12.0"
```

## 5. Provide `pg_worker` for every lifecycle

Bootstrap preparation can still succeed without a worker, so settings can be
inspected. Starting, stopping, or cleaning up a cluster always launches
`pg_worker`; without it, the operation fails with
`BootstrapErrorKind::WorkerBinaryMissing`. On root Linux runs, the worker still
demotes itself to `nobody`. Unprivileged runs execute it as the current user.

Install `pg_worker` on `PATH`, set `PG_EMBEDDED_WORKER`, or pass its path with
`TestBootstrapConfig::with_worker_binary`. Both release archives include the
matching setup binary and `pg_worker`.

## 6. Inject environment changes

The library no longer changes the caller's process environment. The prepared
`HOME`, XDG, `PGPASSFILE`, `TZ` and `TZDIR` values travel to the worker in its
request. `ScopedEnv`, `test_support::scoped_env`,
`test_support::ensure_worker_env`, `ClusterGuard::with_worker_guard`, and
`TestCluster::with_worker_guard` have been removed.

`ensure_worker_env()` set `PG_EMBEDDED_WORKER` for root test runs. Delete the
call and the guard it returned, and let discovery find the worker: set
`PG_EMBEDDED_WORKER` or `PATH` in the environment that starts the tests, or in
the injected environment, or name it with
`TestBootstrapConfig::with_worker_binary`. See
[Give test runs a path to `pg_worker`](users-guide.md#give-test-runs-a-path-to-pg_worker).
The two `with_worker_guard` methods need no replacement.

Environment-reading entry points now have injected counterparts, including
`run_with_env`, `bootstrap_for_tests_with_env`,
`bootstrap_for_tests_with_config_and_env`, and the `TestCluster` `*_with_env`
and `*_with_config_and_env` constructors. The async API provides matching
`start_async_*_with_env` constructors. `PgEnvCfg::load_with_env` was already
available.

A test that previously changed process variables can provide a `MapEnv` to an
injected constructor instead. For `pg-embed-setup-unpriv` 0.9.0, replace
`pgtestkit` with `pg_embedded_setup_unpriv` in both imports below.

<!-- tested-example: migration-environment-injection -->

```rust,no_run
use std::sync::Arc;

use pgtestkit::ortho_config::MapEnv;
use pgtestkit::{BootstrapResult, TestCluster};

fn example() -> BootstrapResult<()> {
    let env = MapEnv::new()
        .with_var("PG_PORT", "5544")
        .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    let cluster = TestCluster::new_with_env(Arc::new(env))?;
    drop(cluster);
    Ok(())
}
```

`TestBootstrapSettings` also gains `orphan_watcher_enabled`, and its
`binary_cache_dir` now always contains the directory materialized during
bootstrap rather than only an explicit override.

## 7. Use the documented fixture module

The `rstest` fixtures and shared-cluster helpers now have a documented home in
`pgtestkit::fixtures`. `BootstrapResult` is also a documented root export. The
existing `test_support::…` fixture paths remain available, so this change is
additive. New imports can use `fixtures::test_cluster`,
`fixtures::shared_test_cluster`, `fixtures::shared_test_cluster_handle`, and
the documented shared-cluster helpers.

The earlier import used the hidden `test_support` module. This path remains
available for compatibility, but new code should use `fixtures`. The examples
below assume task 8 is complete. If the old package name is retained, replace
`pgtestkit` with `pg_embedded_setup_unpriv` in each import; the old-name
package has the same v0.9.0 fixture paths.

<!-- tested-example: migration-fixtures-before -->

```rust,test_harness,no_run
use pgtestkit::{TestCluster, test_support::test_cluster};
use rstest::rstest;

#[rstest]
fn smoke(test_cluster: TestCluster) {
    assert!(test_cluster.connection().metadata().port() > 0);
}
```

<!-- tested-example: migration-fixtures-public-path -->

```rust,test_harness,no_run
use pgtestkit::{TestCluster, fixtures::test_cluster};
use rstest::rstest;

#[rstest]
fn smoke(test_cluster: TestCluster) {
    assert!(test_cluster.connection().metadata().port() > 0);
}
```

## 8. Move the dependency to `pgtestkit`

Replace the `pg-embed-setup-unpriv` requirement with `pgtestkit`, then change
the crate path in each `use` line from `pg_embedded_setup_unpriv` to
`pgtestkit`. A project that runs the setup binary changes that command name too;
[Moving from `pg-embed-setup-unpriv`](#moving-from-pg-embed-setup-unpriv) has
the full list.

### Before: dependency requirement

<!-- tested-example: migration-dependency-before -->

```toml
pg-embed-setup-unpriv = "0.8.0"
```

### After: dependency requirement

<!-- tested-example: migration-dependency-after -->

```toml
pgtestkit = "0.9.0"
```

## New extension metrics

`observability::Metric` gains five variants for prebuilt extension installation:

- `ExtensionHook(ExtensionHookOutcomeMetric)`, the hook's terminal outcome;
- `ExtensionCache(ExtensionCacheStateMetric)`, the cache-entry state;
- `ExtensionDownload(ExtensionDownloadMetric)`, one bounded GET with its
  outcome, target (`Manifest` or `Archive`) and attempt count;
- `ExtensionArchive(ExtensionArchiveOutcomeMetric)`, the archive-validation
  outcome;
- `ExtensionFile(ExtensionFileOutcomeMetric)`, whether one file was written or
  reused.

The download metric carries two further new enums,
`ExtensionDownloadOutcomeMetric` and `ExtensionDownloadTargetMetric`, read
through `outcome()`, `target()` and `attempts()`. That makes seven new public
types in `observability`.

`Metric` and the new value types are `#[non_exhaustive]`, so a recorder with a
wildcard arm keeps compiling. The labels are closed enums: no name, URL, path,
digest or message can reach a metric. A recorder that maps variants
individually can add the five new arms. See the metrics section of
[`docs/extensions.md`](extensions.md#metrics) and the Observability section of
[`docs/users-guide.md`](users-guide.md#observability) for the event boundaries.

## Moving from `pg-embed-setup-unpriv`

`pgtestkit` is the new package name for this project. Both package names have a
v0.9.0 release with the same code. The old name will not be used again, and
later releases will use only `pgtestkit`. The repository remains
<https://github.com/leynos/pg-embed-setup-unpriv>.

Three names change:

| What changes    | `pg-embed-setup-unpriv`    | `pgtestkit` |
| --------------- | -------------------------- | ----------- |
| Cargo package   | `pg-embed-setup-unpriv`    | `pgtestkit` |
| Rust crate path | `pg_embedded_setup_unpriv` | `pgtestkit` |
| Setup binary    | `pg_embedded_setup_unpriv` | `pgtestkit` |

_Table 2: Names that change with the move to `pgtestkit`._

In practice that is the dependency line in `Cargo.toml`, each
`use pg_embedded_setup_unpriv::…` line, and any script or CI step that runs or
installs the setup binary, such as `cargo binstall`.

Everything else keeps its name: the `pg_worker` binary, every `PG_*`
environment variable including `PG_EMBEDDED_WORKER`, the `.pg.toml` file, the
`pg_embed::observability` log target, and the cache and data directory layouts.
Existing configuration, caches and CI environment therefore carry over.
Projects that take the old-name v0.9.0 package can apply the other migration
actions now and change package, crate, and command names when they move to a
later `pgtestkit` release.

## What does not need to change

The public `PgEnvCfg` fields, the `PG_*` environment names, `.pg.toml`
discovery, and the CLI help and exit contracts keep their names and roles.
Existing `TestCluster` constructors remain available. The source-level caveat
is the `ortho_config` trait bound in
[task 4](#4-move-a-pinned-ortho_config-to-012). Configuration selection,
environment merge conflicts, `extends` depth, worker availability, and
process-environment handling have the changes described above.

## Migration checklist

- [ ] Install `pg_worker`, set `PG_EMBEDDED_WORKER`, or supply a worker path.
- [ ] Replace process-environment mutation helpers with an injected source.
- [ ] Make each non-empty `PG_CONFIG_PATH` readable, or unset it.
- [ ] Remove scalar/object environment overlaps.
- [ ] Keep each `extends` chain at 64 files or fewer.
- [ ] Move any project-level `ortho_config` pin to 0.12.0.
- [ ] Choose the old-name or `pgtestkit` v0.9.0 package. The old name has no
      later releases.
- [ ] When moving to `pgtestkit`, change the package, crate path, and setup
      command names.
- [ ] Optionally move fixture imports from `test_support` to `fixtures`.
- [ ] Review whether a metrics recorder maps the five new extension metrics by
      name.

## Common errors and fixes

A selected file that does not exist:

<!-- tested-example: migration-error-missing-file -->

```text
Configuration file error in '/path/to/selected.toml': required configuration file not found
```

- **Fix:** Point `PG_CONFIG_PATH` at a readable file, or unset it to return to
  automatic discovery (task 1).

A selected path that names a directory:

<!-- tested-example: migration-error-directory -->

```text
Configuration file error in '/path/to/config-dir': configuration path is not a regular file
```

- **Fix:** Select a file rather than a directory, or unset the variable
  (task 1).

A selected file that is not valid TOML:

<!-- tested-example: migration-error-malformed -->

```text
Configuration file error in '/path/to/selected.toml': TOML parse error at line 1, column 1
```

- **Fix:** Correct the file, or select another file (task 1). The parse error
  names the line and column, and the full message goes on to quote the
  offending line.

A scalar and an object at the same environment path. From the setup binary or
`PgEnvCfg::load()`, the line begins `Failed to merge CLI with configuration:`
and continues:

<!-- tested-example: migration-error-environment-conflict -->

```text
environment key `port` conflicts: found object and number for key "PORT" in `PG_` environment variable(s)
```

- **Fix:** Remove or rename one of the overlapping variables (task 2).

An `extends` chain deeper than 64 files:

<!-- tested-example: migration-error-extends-depth -->

```text
extends chain exceeds the maximum depth of 64 files: /path/to/.pg.toml -> /path/to/parent.toml -> ...
```

- **Fix:** Use the chain in the error to consolidate files in merge order.
  Keep the inherited settings and child overrides, and count the selected file
  towards the 64-file limit (task 3).

## Further reading

- The [users' guide](users-guide.md#configuration-files) documents the
  configuration-file contract.
- The
  [OrthoConfig v0.12.0 migration guide](ortho-config-v0-12-0-migration-guide.md)
  records the upstream changes in detail.
