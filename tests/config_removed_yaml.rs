//! A YAML file that 0.9.0 would have loaded is refused, not ignored.
//!
//! No feature of this crate reads YAML. Where 0.9.0 would have taken its
//! settings from a YAML file the load fails and names it; where 0.9.0 would
//! have taken them from another file, the YAML file is nobody's concern.

use std::sync::Arc;

use color_eyre::eyre::{Result, ensure, eyre};
use ortho_config::MapEnv;
use pgtestkit::PgEnvCfg;
use rstest::rstest;
use tempfile::TempDir;

#[path = "support/ortho_env.rs"]
mod ortho_env;

use ortho_env::{empty, isolated_environment, write_config, write_pg_toml};

/// Load through `env`, returning the error report as text.
fn load(env: MapEnv) -> std::result::Result<PgEnvCfg, String> {
    PgEnvCfg::load_with_env(Arc::new(env)).map_err(|err| format!("{err:?}"))
}

/// Assert that loading through `env` refuses `name` and says what to do.
fn assert_refused(env: MapEnv, name: &str) -> Result<()> {
    match load(env) {
        Ok(cfg) => Err(eyre!("{name} was ignored and {cfg:?} loaded")),
        Err(report) => {
            ensure!(report.contains(name), "should name {name}: {report}");
            ensure!(
                report.contains("Use TOML or JSON5"),
                "should say what to do: {report}"
            );
            Ok(())
        }
    }
}

/// Discovery would have reached the YAML file, so the load fails.
#[rstest]
#[case::yaml("config.yaml")]
#[case::yml("config.yml")]
fn a_discovered_yaml_file_that_would_have_loaded_is_refused(
    empty: TempDir,
    #[case] name: &str,
) -> Result<()> {
    write_config(&empty, &format!("pg/{name}"), "port: 5550\n")?;
    assert_refused(isolated_environment(empty.path()), name)
}

/// A TOML file outranks the YAML file, as it did in 0.9.0.
#[rstest]
fn an_outranked_yaml_file_is_ignored(empty: TempDir) -> Result<()> {
    write_config(&empty, "pg/config.yaml", "port: 5550\n")?;
    write_pg_toml(&empty, "port = 5543\n")?;
    let cfg = load(isolated_environment(empty.path())).map_err(|report| eyre!("{report}"))?;
    ensure!(cfg.port == Some(5543), "expected the TOML port: {cfg:?}");
    Ok(())
}

/// `pg/config.toml` outranks the YAML file beside it.
#[rstest]
fn a_yaml_file_beside_config_toml_is_ignored(empty: TempDir) -> Result<()> {
    write_config(&empty, "pg/config.yaml", "port: 5550\n")?;
    write_config(&empty, "pg/config.toml", "port = 5545\n")?;
    let cfg = load(isolated_environment(empty.path())).map_err(|report| eyre!("{report}"))?;
    ensure!(
        cfg.port == Some(5545),
        "expected the config.toml port: {cfg:?}"
    );
    Ok(())
}

/// With the JSON5 parser off, a JSON5 file ahead of the YAML file cannot be
/// judged, so nothing is refused and discovery skips both, as it does any
/// format it cannot read.
#[cfg(not(feature = "json5"))]
#[rstest]
fn without_json5_a_yaml_file_behind_a_json5_file_is_ignored(empty: TempDir) -> Result<()> {
    write_config(&empty, "pg/config.json5", "{ port: 5551 }")?;
    write_config(&empty, "pg/config.yaml", "port: 5550\n")?;
    let cfg = load(isolated_environment(empty.path())).map_err(|report| eyre!("{report}"))?;
    ensure!(cfg.port.is_none(), "expected no settings: {cfg:?}");
    Ok(())
}

/// Selecting a YAML file fails even though a TOML file is available.
#[rstest]
fn a_selected_yaml_file_is_refused(empty: TempDir) -> Result<()> {
    write_pg_toml(&empty, "port = 5543\n")?;
    write_config(&empty, "selected.yaml", "port: 5550\n")?;
    let selector = empty.path().join("selected.yaml");
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    assert_refused(env, "selected.yaml")
}

/// A selected TOML file is what 0.9.0 loaded, whatever else is lying about.
#[rstest]
fn a_yaml_file_beside_a_selected_toml_file_is_ignored(empty: TempDir) -> Result<()> {
    write_config(&empty, "pg/config.yaml", "port: 5550\n")?;
    write_config(&empty, "selected.toml", "port = 5544\n")?;
    let selector = empty.path().join("selected.toml");
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    let cfg = load(env).map_err(|report| eyre!("{report}"))?;
    ensure!(
        cfg.port == Some(5544),
        "expected the selected port: {cfg:?}"
    );
    Ok(())
}

/// 0.9.0 never looked for these names, so they break nothing.
#[rstest]
#[case::outside_the_pg_directory("config.yaml")]
#[case::other_stem("pg/other.yaml")]
fn an_unrelated_yaml_file_is_ignored(empty: TempDir, #[case] name: &str) -> Result<()> {
    write_config(&empty, name, "port: 5550\n")?;
    let cfg = load(isolated_environment(empty.path())).map_err(|report| eyre!("{report}"))?;
    ensure!(cfg.port.is_none(), "expected no settings: {cfg:?}");
    Ok(())
}

/// 0.9.0 passed over an unparsable file, so it loaded the YAML file behind it.
#[cfg(feature = "json5")]
#[rstest]
#[case::json("config.json")]
#[case::json5("config.json5")]
fn a_malformed_json_file_does_not_hide_the_yaml_file(
    empty: TempDir,
    #[case] malformed: &str,
) -> Result<()> {
    write_config(&empty, &format!("pg/{malformed}"), "{ port: ")?;
    write_config(&empty, "pg/config.yaml", "port: 5550\n")?;
    assert_refused(isolated_environment(empty.path()), "config.yaml")
}

/// A valid JSON5 file outranks the YAML file, as it did in 0.9.0.
#[cfg(feature = "json5")]
#[rstest]
fn a_yaml_file_behind_a_valid_json5_file_is_ignored(empty: TempDir) -> Result<()> {
    write_config(&empty, "pg/config.json5", "{ port: 5551 }")?;
    write_config(&empty, "pg/config.yaml", "port: 5550\n")?;
    let cfg = load(isolated_environment(empty.path())).map_err(|report| eyre!("{report}"))?;
    ensure!(cfg.port == Some(5551), "expected the JSON5 port: {cfg:?}");
    Ok(())
}
