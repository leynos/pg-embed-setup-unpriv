# Upgrade note: v0.9.0 to v0.9.1

`pgtestkit` 0.9.1 is a fix. YAML configuration files could not be supported on
the declared Rust 1.94, because the YAML parser can resolve to a release that
needs a newer compiler. YAML support is removed and is due to return once
`ortho_config` has a release with a newer parser.

## Who should read this

Anyone who depends on `pgtestkit` 0.9.0 and either uses a YAML configuration
file or sets `default-features = false` while loading JSON or JSON5 files.

## Impact at a glance

| Priority           | Area               | What to do                                  |
| ------------------ | ------------------ | ------------------------------------------- |
| Required if called | YAML configuration | Rewrite the file as TOML or JSON5 (1).      |
| Required if called | JSON and JSON5     | With default features off, add `json5` (2). |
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

## What does not need to change

TOML files, `PG_*` environment variables and, with default features, JSON5
files load as before.

## Migration checklist

- [ ] Rewrite any YAML configuration file as TOML or JSON5, and remove stale
      ones.
- [ ] Where `default-features = false` is set and `.json` or `.json5` files are
      loaded, add `json5` to the features.

## Common errors and fixes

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
