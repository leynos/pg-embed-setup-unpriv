# Upgrade note: v0.9.0 to v0.9.1

`pgtestkit` 0.9.1 is a fix. YAML configuration files could not be supported on
the declared Rust 1.94, because the YAML parser can resolve to a release that
needs a newer compiler. YAML support is removed and is due to return once
`ortho_config` has a release with a newer parser.

## If a project uses YAML configuration files

Rewrite them as TOML (`.pg.toml` or `config.toml`) or as JSON5
(`config.json5`). Where 0.9.0 would have loaded a YAML file, loading now fails
and names it. A YAML file that another file outranks is ignored, as before. The
`yaml` feature name remains so that existing manifests still resolve, but it
does nothing.

## If a project already sets `default-features = false`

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
