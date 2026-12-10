# Migration guide: v0.8.0 to v0.9.0

## Who should read this

Read this guide if a project depends on `pg-embed-setup-unpriv` 0.8.0 and is
moving to `pgtestkit` 0.9.0. `pgtestkit` is the same project under a new name,
and v0.9.0 is its first release.

For most projects the move is a rename: change the dependency and the crate
path in `use` lines ([task 5](#5-move-the-dependency-to-pgtestkit)). Test code
that uses `TestCluster` or the `rstest` fixtures then compiles and behaves as
before. The other tasks matter only to a project that sets `PG_CONFIG_PATH`,
uses nested `PG_` environment names, chains configuration files with `extends`,
depends on `ortho_config` itself, or forwards metrics by variant name.

[Moving from `pg-embed-setup-unpriv`](#moving-from-pg-embed-setup-unpriv) lists
every name that changes, and the ones that do not.

## Impact at a glance

Find the rows that describe the project, and skip the rest.

| Applies when                                | What to do                                               | Task                                             |
| ------------------------------------------- | -------------------------------------------------------- | ------------------------------------------------ |
| Always                                      | Depend on `pgtestkit` `0.9.0` and rename the crate path. | [5](#5-move-the-dependency-to-pgtestkit)         |
| `PG_CONFIG_PATH` is set                     | Point it at a readable file, or unset it.                | [1](#1-make-an-explicit-pg_config_path-readable) |
| A `PG_` name is both a scalar and an object | Remove or rename one of the two variables.               | [2](#2-remove-scalarobject-environment-overlaps) |
| A configuration file uses `extends`         | Keep each chain at 64 files or fewer.                    | [3](#3-keep-extends-chains-within-64-files)      |
| The project uses `ortho_config` itself      | Move its requirement to 0.12.                            | [4](#4-move-a-pinned-ortho_config-to-012)        |
| A metrics recorder matches variants by name | Add arms for the five new variants, if wanted.           | [New extension metrics](#new-extension-metrics)  |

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
[Common errors and fixes](#common-errors-and-fixes). Flatten the chain, or
split it into shallower files.

## 4. Move a pinned `ortho_config` to 0.12

The crate requires `ortho_config` 0.12.0 (it was 0.11.0). `PgEnvCfg` derives
`ortho_config::OrthoConfig`, and `PgEnvCfg::load_with_env` is bounded on
`ortho_config`'s environment traits, so those are now the 0.12 traits.

- A project that passes its own `EnvSource` to `load_with_env`, calls
  `OrthoConfig` trait methods on `PgEnvCfg`, or downcasts to `OrthoError` must
  move its own `ortho_config` requirement to 0.12, or it will not compile.
- A project that merely depends on `ortho_config` for its own configuration
  should move as well, so that one copy resolves.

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

## 5. Move the dependency to `pgtestkit`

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

`pgtestkit` is the new name of `pg-embed-setup-unpriv`. v0.9.0 is the first
release published as `pgtestkit`, from <https://github.com/leynos/pgtestkit>.
The old name had one final release, also v0.9.0, carrying the same code; it
will not be used again, and every later release is published only as
`pgtestkit`.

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
Existing configuration, caches and CI environment therefore carry over
untouched.

A project that cannot rename yet can take `pg-embed-setup-unpriv` 0.9.0 first.
It has the same behaviour, so the other tasks in this guide can be finished
there and the rename done afterwards.

## What does not need to change

The public `PgEnvCfg` fields, the `PG_*` environment names, `.pg.toml`
discovery, the CLI help and exit contracts, and the `TestCluster` APIs are
unchanged. The one source-level caveat is the `ortho_config` trait bound in
[task 4](#4-move-a-pinned-ortho_config-to-012). What changes is how a selected
configuration file fails, how configuration files and environment keys merge,
and how deep an `extends` chain may grow.

## Migration checklist

- [ ] Make each non-empty `PG_CONFIG_PATH` readable, or unset it.
- [ ] Remove scalar/object environment overlaps.
- [ ] Keep each `extends` chain at 64 files or fewer.
- [ ] Move any project-level `ortho_config` pin to 0.12.0.
- [ ] Replace the `pg-embed-setup-unpriv` requirement with `pgtestkit` `0.9.0`.
- [ ] Change `pg_embedded_setup_unpriv` to `pgtestkit` in `use` lines and
      commands.
- [ ] Review whether your recorder maps the five new extension metrics by name.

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

- **Fix:** Flatten or split the chain so that it contains at most 64 files
  (task 3). The error lists the chain in order.

## Further reading

- The [users' guide](users-guide.md#configuration-files) documents the
  configuration-file contract.
- The
  [OrthoConfig v0.12.0 migration guide](ortho-config-v0-12-0-migration-guide.md)
  records the upstream changes in detail.
