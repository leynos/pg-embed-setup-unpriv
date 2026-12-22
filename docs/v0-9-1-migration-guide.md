# Migration guide: v0.9.0 to v0.9.1

## Who should read this

Read this guide if a project uses `pgtestkit` 0.9.0, including through a test
helper, and loads JSON, JSON5 or YAML configuration files. Projects that use
only TOML need no changes.

## Impact at a glance

Table: Obligations by configuration file extension.

| Obligation         | Applies when                     | What to do                     |
| ------------------ | -------------------------------- | ------------------------------ |
| Required if called | Files end in `.yaml` or `.yml`   | Rewrite them as TOML or JSON5. |
| Required if called | Files end in `.json` or `.json5` | Enable `pgtestkit/json5`.      |

## YAML configuration files are no longer read

`pgtestkit` 0.9.1 does not read YAML configuration files. The YAML parser that
`ortho_config` 0.12.0 uses can resolve to a release that needs a newer compiler
than the Rust 1.94 this crate declares. YAML is due to return as an option once
`ortho_config` has a release with a newer parser.

Until then, move the settings to TOML (`.pg.toml` or `config.toml`), which
needs no Cargo feature, or to JSON5 with the `json5` feature. The `yaml`
feature name remains so that existing manifests still resolve, but it does
nothing.

## 1. Select the parsers the project uses

To keep loading JSON or JSON5 files, add the `json5` feature to the existing
`pgtestkit` dependency. Keep a test-only dependency under `[dev-dependencies]`.
TOML remains available even with default features disabled because
`ortho_config` 0.12.0 requires it.

### Before

<!-- tested-example: migration-format-features-before -->
```toml
[dev-dependencies]
pgtestkit = "0.9.0"
```

### After

<!-- tested-example: migration-format-features-after -->
```toml
[dev-dependencies]
pgtestkit = { version = "0.9.1", features = ["json5"] }
```

Cargo combines features requested by dependencies that share the same
`ortho_config` instance. Another dependency may still enable either parser. If
the application itself uses `ortho_config`, declare the formats it needs
directly instead of relying on a test helper to enable them.

## 2. Verify configuration selection

Run the project's configuration tests with its usual feature selection. Check
that a value supplied only by the selected file takes effect. Automatic
discovery ignores JSON and JSON5 files while `json5` is off. An explicit
`PG_CONFIG_PATH` selecting such a file fails with the file name, even when a
valid `.pg.toml` is available. See the [users' guide](users-guide.md) for
configuration precedence.

## What does not need to change

Keep environment variables and command-line arguments. Their precedence is
unchanged.

## Migration checklist

- [ ] Identify which formats the project loads.
- [ ] Rewrite YAML files as TOML or JSON5.
- [ ] Enable `json5` on the dependency that loads JSON or JSON5 files.
- [ ] Verify file discovery and explicit selection in the test suite.

## Common errors and fixes

- `json5 feature disabled: enable the 'json5' feature to support this file format`
  means the selected JSON or JSON5 file needs the `json5` feature. Enable it on
  `pgtestkit` or select a TOML file.
- `... is a YAML configuration file, which pgtestkit 0.9.1 does not read` names
  a file that 0.9.0 would have loaded. Rewrite it as TOML or JSON5, or remove
  it if it is stale. A YAML file that another file outranks is ignored, as
  before.
