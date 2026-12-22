# Migration guide: v0.9.0 to v0.10.0

## Who should read this

Read this guide if a project uses `pgtestkit` 0.9.0, including through a test
helper, and loads JSON, JSON5 or YAML configuration files. Projects that use
only TOML need no changes.

## Impact at a glance

Table: Parser features required by configuration file extension.

| Obligation         | Applies when                     | What to do                |
| ------------------ | -------------------------------- | ------------------------- |
| Required if called | Files end in `.json` or `.json5` | Enable `pgtestkit/json5`. |
| Required if called | Files end in `.yaml` or `.yml`   | Enable `pgtestkit/yaml`.  |

## 1. Select the parsers the project uses

In `Cargo.toml`, add the required feature names to the existing `pgtestkit`
dependency. For example, use `features = ["json5", "yaml"]` for both families.
Keep a test-only dependency under `[dev-dependencies]`. TOML remains available
even with default features disabled because `ortho_config` 0.12.0 requires it.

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
pgtestkit = { version = "0.10.0", features = ["json5", "yaml"] }
```

Cargo combines features requested by dependencies that share the same
`ortho_config` instance. Another dependency may still enable either parser. If
the application itself uses `ortho_config`, declare the formats it needs
directly instead of relying on a test helper to enable them.

## 2. Verify configuration selection

Run the project's configuration tests with its usual feature selection. Check
that a value supplied only by the selected file takes effect. Automatic
discovery ignores files for disabled parsers. An explicit `PG_CONFIG_PATH`
selecting such a file fails with the file name and disabled feature, even when
a valid `.pg.toml` is available. See the [users' guide](users-guide.md) for
configuration precedence.

## What does not need to change

Keep existing file names, environment variables and command-line arguments.
Their precedence is unchanged.

## Migration checklist

- [ ] Identify which formats the project loads.
- [ ] Enable the required features on the dependency that uses them.
- [ ] Verify file discovery and explicit selection in the test suite.

## Common errors and fixes

- `json5 feature disabled: enable the 'json5' feature to support this file format`
  means the selected JSON or JSON5 file needs the `json5` feature. Enable it on
  `pgtestkit` or select a TOML file.
- `yaml feature disabled: enable the 'yaml' feature to support this file format`
  means the selected YAML file needs the `yaml` feature. Enable it on
  `pgtestkit` or select a TOML file.
