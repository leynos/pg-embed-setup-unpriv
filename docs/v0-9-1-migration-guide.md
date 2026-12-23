# Upgrade note: v0.9.0 to v0.9.1

`pgtestkit` 0.9.1 is a fix. YAML configuration files could not be supported on
the declared Rust 1.94, because the YAML parser can resolve to a release that
needs a newer compiler. YAML support is removed and is due to return once
`ortho_config` has a release with a newer parser.

Upgrading across several releases? Apply each guide in turn; see the
[migration guide index](migrations.md).

## Who should read this

Anyone who depends on `pgtestkit` 0.9.0 and either uses a YAML configuration
file, sets `default-features = false` while loading JSON or JSON5 files, or
keeps a PostgreSQL installation directory that 0.4.0 to 0.6.3 wrote.

## Impact at a glance

| Priority           | Area               | What to do                                  |
| ------------------ | ------------------ | ------------------------------------------- |
| Required if called | YAML configuration | Rewrite the file as TOML or JSON5 (1).      |
| Required if called | JSON and JSON5     | With default features off, add `json5` (2). |
| Required if called | Stale installation | If an error names one, follow section 3.    |
| Optional           | Unused YAML files  | Remove stale files.                         |

_Table 1: Obligations when moving from v0.9.0 to v0.9.1._

## 1. Rewrite YAML configuration files

Rewrite them as TOML (`.pg.toml` or `config.toml`) or as JSON5
(`config.json5`). Where 0.9.0 would have loaded a YAML file, loading now fails
and names it. A YAML file that another file outranks is ignored, as before. The
`yaml` feature name remains so that existing manifests still resolve, but it
does nothing.

## 2. Ask for `json5` when default features are off

JSON5 is now a default feature. Projects that keep the defaults need no change.
A project that turns them off and loads `.json` or `.json5` files must ask for
`json5`; automatic discovery otherwise skips those files.

### Before

<!-- tested-example: migration-format-features-before -->
```toml
[dev-dependencies]
pgtestkit = { version = "0.9.0", default-features = false }
```

### After

<!-- tested-example: migration-format-features-after -->
```toml
[dev-dependencies]
pgtestkit = { version = "0.9.1", default-features = false, features = ["json5"] }
```

Cargo combines features requested by dependencies that share the same
`ortho_config` instance, so another dependency may still enable a parser. A
project that uses `ortho_config` itself should declare the formats it needs.
TOML is always enabled, because `ortho_config` 0.12.0 requires it.

## 3. Delete a stale installation directory

Releases 0.4.0 to 0.6.3 could write PostgreSQL trees without
`share/timezone/UTC` or `Etc/UTC`. A stale binary cache entry is now skipped
with a warning and repaired, without any action. An installation directory in
that state, with no good cache entry to overwrite it, is refused: the bootstrap
fails with an error naming the directory and listing the precautions below. A
tree that cannot be read is not called stale; the bootstrap reports the I/O
error instead, and the remedy is to fix access to it, not to delete it.

Deleting a stale installation directory can destroy data and the only stored
copy of a password, so take these steps in order:

1. Stop any server running from the directory.
2. Move out anything worth keeping that is inside it, such as a `PG_DATA_DIR`,
   and update the configured path to match.
3. If a retained cluster's password is in `<install>/.pgpass`, keep it
   securely, or supply it through `PG_PASSWORD`. An explicit `PG_DATA_DIR`, and
   a setup-only `run()` or command-line bootstrap with a derived root, use that
   file. It is not written again for an existing cluster, so without the
   password the retry fails, and later runs need `PG_PASSWORD` too.
4. Delete the directory and retry.

See
[binary cache troubleshooting](cache.md#cache-entries-and-stale-time-zone-data).

## What does not need to change

TOML files, `PG_*` environment variables and, with default features, JSON5
files load as before.

## Migration checklist

- [ ] Rewrite any YAML configuration file as TOML or JSON5, and remove stale
      ones.
- [ ] Where `default-features = false` is set and `.json` or `.json5` files are
      loaded, add `json5` to the features.
- [ ] If a bootstrap names a stale installation directory, follow
      [all the steps in section 3](#3-delete-a-stale-installation-directory)
      before deleting it.

## Common errors and fixes

- **Error:**
  `the PostgreSQL installation at <dir> is missing share/timezone/<name>`
  - **Fix:** follow
    [all the steps in section 3](#3-delete-a-stale-installation-directory):
    stop its servers, move retained data out and update its configured path,
    and keep the cluster password, before deleting the directory and retrying.
- **Error:**
  `could not check the PostgreSQL installation at <dir>: <error>`
  - **Fix:** resolve the reported I/O error, for instance the permissions on the
    directory. The tree has not been judged stale, so do not delete it.
- **Error:** `is a YAML configuration file, which pgtestkit does not read`
  - **Fix:** rewrite the named file as TOML or JSON5, or remove it if stale.
- **Error:**
  `json5 feature disabled: enable the 'json5' feature to support this file format`,
  from a file named by `PG_CONFIG_PATH`
  - **Fix:** enable `pgtestkit`'s `json5` feature.
- **Error:**
  `yaml feature disabled: enable the 'yaml' feature to support this file format`,
  from a TOML file that extends a YAML parent
  - **Fix:** rewrite the parent as TOML or JSON5; the `yaml` feature does
    nothing.
- **Symptom:** YAML settings are silently missing when `PgEnvCfg` is loaded
  through the derived `OrthoConfig` methods, such as `load_from_iter`
  - **Fix:** rewrite the file; only `PgEnvCfg::load` and
    `PgEnvCfg::load_with_env` refuse it.
