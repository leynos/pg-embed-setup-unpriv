# Migration guide: v0.8.0 to v0.9.0

## Who should read this

Read this guide if you depend on `pg-embed-setup-unpriv` 0.8.0 and move to
0.9.0. The release changes configuration-file handling. A non-empty
`PG_CONFIG_PATH` becomes a required choice, scalar/object environment overlaps
become configuration errors, and `extends` chains become bounded. A project
that pins `ortho_config` itself should move to 0.12.

## Impact at a glance

| Priority           | Area               | What to do                                                      |
| ------------------ | ------------------ | --------------------------------------------------------------- |
| Required           | `pg_worker`        | Install it or supply its path; every lifecycle uses it.         |
| Required if called | `ScopedEnv`        | Replace with `MapEnv` and an environment-aware constructor.     |
| Required if called | `PG_CONFIG_PATH`   | Point it at a readable file, or unset it.                       |
| Required if called | Environment keys   | Remove a key that is both a scalar and an object.               |
| Review if enabled  | `extends` chains   | Keep each chain at 64 files or fewer.                           |
| Required if called | `TestCluster`      | Pass an injected source where the process environment was used. |
| Recommended        | Fixture imports    | Import from `fixtures`; the `test_support` paths still work.    |
| Recommended        | `ortho_config` pin | Move a project's own `ortho_config` pin to 0.12.                |
| Recommended        | Dependency version | Raise the requirement to `0.9.0`.                               |
| Review if enabled  | Extension metrics  | Forward the five new variants if mapped by name.                |

_Table 1: Obligations when moving from v0.8.0 to v0.9.0._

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

```sh
PG_CONFIG_PATH=/missing/app.toml
```

### After: unset the selector to use automatic discovery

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
chain fails with `OrthoError::ExtendsDepthExceeded` instead of loading without
a bound. Flatten the chain, or split it into shallower files.

## 4. Move a pinned `ortho_config` to 0.12

The crate requires `ortho_config` 0.12.0 (it was 0.11.0). A project that pins
`ortho_config` itself should move to 0.12 so that one copy resolves.

### Before: `ortho_config` pin

```toml
ortho_config = "0.11.0"
```

### After: `ortho_config` pin

```toml
ortho_config = "0.12.0"
```

## 5. Provide `pg_worker` for every lifecycle

Bootstrap preparation can still succeed without a worker for an unprivileged
caller, so settings can be inspected. Starting, stopping or cleaning up a
cluster now always launches `pg_worker`; without one it fails with
`BootstrapErrorKind::WorkerBinaryMissing`. As root on Linux the worker still
demotes itself to `nobody`; unprivileged runs execute it as the current user.

Install `pg_worker` on `PATH`, set `PG_EMBEDDED_WORKER`, or pass its path with
`TestBootstrapConfig::with_worker_binary`. A prebuilt release archive ships
both binaries.

## 6. Replace `ScopedEnv` with an injected source

The library no longer changes the caller's process environment. `ScopedEnv`,
`test_support::scoped_env` and `TestCluster::with_worker_guard` are removed.
The prepared environment travels to the worker in the request payload.

Every entry point that reads the process environment now has an injected
counterpart:

- `PgEnvCfg::load_with_env(Arc<E>)` (already present);
- `run_with_env(Arc<E>)` and `bootstrap_for_tests_with_env(Arc<E>)`;
- `bootstrap_for_tests_with_config_and_env(config, &env)`;
- the `TestCluster` injected constructors: `new_with_env`,
  `new_split_with_env`, and their `*_with_config_and_env` forms;
- with `async-api`, `start_async_with_env`, `start_async_split_with_env`,
  and their `*_with_config_and_env` forms.

A test that previously wrote variables with `scoped_env` now builds a `MapEnv`
from the process values plus its overrides and calls the injected constructor:

```rust,no_run
use std::sync::Arc;

use ortho_config::MapEnv;
use pg_embedded_setup_unpriv::TestCluster;

# fn example() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
let env = MapEnv::new()
    .with_var("PG_PORT", "5544")
    .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
let cluster = TestCluster::new_with_env(Arc::new(env))?;
drop(cluster);
# Ok(())
# }
```

## 7. Import the test fixtures from `fixtures`

The `rstest` fixtures and shared-cluster helpers now have a documented home:
`pg_embedded_setup_unpriv::fixtures`. It holds `test_cluster`,
`shared_test_cluster`, `shared_test_cluster_handle`, `shared_cluster`,
`shared_cluster_handle` and `shared_cluster_handle_with`; `BootstrapResult` is
now a documented root export. These items previously rendered nowhere on
docs.rs because they were re-exported from the internal `test_support` module,
which stays hidden.

The change is additive. Every existing `test_support::…` path still compiles,
so no import must change. Prefer the new path in new code, and move existing
imports when convenient:

### Before: the internal path

```rust,no_run
use pg_embedded_setup_unpriv::{test_support::test_cluster, TestCluster};
use rstest::rstest;

#[rstest]
fn smoke(test_cluster: TestCluster) {
    assert!(test_cluster.connection().metadata().port() > 0);
}
```

### After: the documented path

```rust,no_run
use pg_embedded_setup_unpriv::{fixtures::test_cluster, TestCluster};
use rstest::rstest;

#[rstest]
fn smoke(test_cluster: TestCluster) {
    assert!(test_cluster.connection().metadata().port() > 0);
}
```

## 8. Raise the dependency requirement

### Before: dependency requirement

```toml
pg-embed-setup-unpriv = "0.8.0"
```

### After: dependency requirement

```toml
pg-embed-setup-unpriv = "0.9.0"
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

`Metric` and the new value types are `#[non_exhaustive]`, so a recorder with a
wildcard arm keeps compiling. The labels are closed enums: no name, URL, path,
digest or message can reach a metric. A recorder that maps variants
individually can add the five new arms. See the metrics section of
[`docs/extensions.md`](extensions.md#metrics) and the Observability section of
[`docs/users-guide.md`](users-guide.md#observability) for the event boundaries.

## What does not need to change

The public `PgEnvCfg` fields, the `PG_*` environment names, `.pg.toml`
discovery, and the CLI help and exit contracts are unchanged. The existing
`TestCluster` constructors remain, now reading the process environment through
the default `ProcessEnv` source; the new injected constructors sit beside them.
What changes is how a selected configuration file fails, how configuration
files and environment keys merge, how deep an `extends` chain may grow, that
every lifecycle needs `pg_worker`, and that the library never changes the
caller's process environment.

`TestBootstrapSettings` gains an `orphan_watcher_enabled` field, and
`binary_cache_dir` now always holds the directory materialized during bootstrap
rather than only an explicit override.

## Migration checklist

- [ ] Install `pg_worker`, set `PG_EMBEDDED_WORKER`, or supply a worker path.
- [ ] Replace `ScopedEnv`/`scoped_env` with a `MapEnv` and an injected
      constructor.
- [ ] Make each non-empty `PG_CONFIG_PATH` readable, or unset it.
- [ ] Remove scalar/object environment overlaps.
- [ ] Keep each `extends` chain at 64 files or fewer.
- [ ] Move any project-level `ortho_config` pin to 0.12.0.
- [ ] Optionally move fixture imports from `test_support` to `fixtures`.
- [ ] Raise the `pg-embed-setup-unpriv` requirement to `0.9.0`.
- [ ] Review whether your recorder maps the five new extension metrics by name.

## Common errors and fixes

A selected file that does not exist:

```text
Configuration file error in '/path/to/selected.toml': required configuration file not found
```

- **Fix:** Point `PG_CONFIG_PATH` at a readable file, or unset it to return to
  automatic discovery (task 1).

A selected path that names a directory:

```text
Configuration file error in '/path/to/config-dir': configuration path is not a regular file
```

- **Fix:** Select a file rather than a directory, or unset the variable
  (task 1).

A selected file that is not valid TOML:

```text
Configuration file error in '/path/to/selected.toml': TOML parse error at line 1, column 1
```

- **Fix:** Correct the file, or select another file (task 1). The parse error
  names the line and column.

A scalar and an object at the same environment path. The report begins
`Failed to merge CLI with configuration:` and continues:

```text
environment key `port` conflicts: found object and number for key "PORT" in `PG_` environment variable(s)
```

- **Fix:** Remove or rename one of the overlapping variables (task 2).

An `extends` chain deeper than 64 files:

```text
extends chain exceeds the maximum depth of 64 files: /path/to/.pg.toml -> /path/to/parent.toml -> ...
```

- **Fix:** Flatten or split the chain so that it contains at most 64 files
  (task 3). The error lists the chain in order.

## Further reading

- The [users' guide](users-guide.md#configuration-files) documents the
  configuration-file contract.
- The
  [OrthoConfig v0.12.0 migration guide](ortho-config-v0-12-0-migration-guide.md)
  records the upstream changes in detail.
