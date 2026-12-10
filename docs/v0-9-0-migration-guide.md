# Migration guide: v0.8.0 to v0.9.0

## Who should read this

Read this guide if you depend on `pg-embed-setup-unpriv` 0.8.0 and move to
0.9.0. The release changes configuration-file handling. A non-empty
`PG_CONFIG_PATH` becomes a required choice, scalar/object environment overlaps
become configuration errors, and `extends` chains become bounded. A project
that pins `ortho_config` itself should move to 0.12.

## Impact at a glance

| Priority           | Area               | What to do                                        |
| ------------------ | ------------------ | ------------------------------------------------- |
| Required if called | `PG_CONFIG_PATH`   | Point it at a readable file, or unset it.         |
| Required if called | Environment keys   | Remove a key that is both a scalar and an object. |
| Review if enabled  | `extends` chains   | Keep each chain at 64 files or fewer.             |
| Recommended        | `ortho_config` pin | Move a project's own `ortho_config` pin to 0.12.  |
| Recommended        | Dependency version | Raise the requirement to `0.9.0`.                 |
| Review if enabled  | Extension metrics  | Forward the five new variants if mapped by name.  |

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

## 5. Raise the dependency requirement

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
discovery, the CLI help and exit contracts, and the `TestCluster` APIs are
unchanged. What changes is how a selected configuration file fails, how
configuration files and environment keys merge, and how deep an `extends` chain
may grow.

## Migration checklist

- [ ] Make each non-empty `PG_CONFIG_PATH` readable, or unset it.
- [ ] Remove scalar/object environment overlaps.
- [ ] Keep each `extends` chain at 64 files or fewer.
- [ ] Move any project-level `ortho_config` pin to 0.12.0.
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
