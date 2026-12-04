# Migration guide: v0.8.0 to v0.9.0

## Who should read this

Read this guide if you depend on `pg-embed-setup-unpriv` 0.8.0 and move to
0.9.0. The release changes configuration-file handling. A non-empty
`PG_CONFIG_PATH` becomes a required choice, scalar/object environment overlaps
become configuration errors, and `extends` chains become bounded. A project
that pins `ortho_config` itself should move to 0.12.

## Impact at a glance

| Priority         | Area               | What to do                                        |
| ---------------- | ------------------ | ------------------------------------------------- |
| Required if used | `PG_CONFIG_PATH`   | Point it at a readable file, or unset it.         |
| Review           | Environment keys   | Remove a key that is both a scalar and an object. |
| Review if deep   | `extends` chains   | Keep each chain at 64 files or fewer.             |
| Recommended      | `ortho_config` pin | Move a project's own `ortho_config` pin to 0.12.  |
| Recommended      | Dependency version | Raise the requirement to `0.9.0`.                 |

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

## What does not need to change

The public `PgEnvCfg` fields, the `PG_*` environment names, `.pg.toml`
discovery, the CLI help and exit contracts, and the `TestCluster` APIs are
unchanged. Only configuration-file handling changes.

## Migration checklist

- [ ] Make each non-empty `PG_CONFIG_PATH` readable, or unset it.
- [ ] Remove scalar/object environment overlaps.
- [ ] Keep each `extends` chain at 64 files or fewer.
- [ ] Move any project-level `ortho_config` pin to 0.12.0.
- [ ] Raise the `pg-embed-setup-unpriv` requirement to `0.9.0`.

## Further reading

- The [users' guide](users-guide.md#configuration-files) documents the
  configuration-file contract.
- The
  [OrthoConfig v0.12.0 migration guide](ortho-config-v0-12-0-migration-guide.md)
  records the upstream changes in detail.
