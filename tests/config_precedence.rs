//! Layered precedence across file, environment, and explicit CLI sources.
//!
//! These tests call the generated `PgEnvCfg::load_from_iter_with_env` with an
//! explicit argument list, so they exercise the CLI tier without reading or
//! changing the process environment. `PgEnvCfg` has no configured field
//! defaults, aliases, or collection merge strategies, so the only applicable
//! rows are the scalar precedence tiers: file, then environment, then CLI.

use std::{path::Path, sync::Arc};

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Result, ensure, eyre};
use ortho_config::{MapEnv, OrthoConfig};
use pg_embedded_setup_unpriv::PgEnvCfg;
use proptest::prelude::*;
use rstest::{fixture, rstest};
use tempfile::TempDir;

/// Locations where `ortho_config` looks for a user-level configuration file.
///
/// Every entry names the isolated temporary directory, because an unset
/// `XDG_CONFIG_DIRS` would make the loader search `/etc/xdg`.
const DISCOVERY_VARS: [&str; 5] = [
    "XDG_CONFIG_HOME",
    "XDG_CONFIG_DIRS",
    "HOME",
    "APPDATA",
    "USERPROFILE",
];

/// An environment with nothing configured, rooted at `empty`.
fn isolated_environment(empty: &Path) -> MapEnv {
    DISCOVERY_VARS
        .into_iter()
        .fold(MapEnv::new().with_current_dir(empty), |env, name| {
            env.with_var(name, empty)
        })
}

/// Write `.pg.toml` with `contents` into `dir`.
fn write_pg_toml(dir: &Path, contents: &str) -> Result<()> {
    let root = Dir::open_ambient_dir(dir, ambient_authority())?;
    root.write(".pg.toml", contents)?;
    Ok(())
}

/// An empty directory that doubles as the injected working directory.
#[fixture]
fn empty() -> TempDir {
    let dir = TempDir::new().expect("create an empty working directory");
    assert!(dir.path().is_dir(), "the working directory should exist");
    dir
}

/// The file supplies the value when no higher layer does.
#[rstest]
fn file_supplies_the_value_when_no_higher_layer_does(empty: TempDir) -> Result<()> {
    write_pg_toml(empty.path(), "port = 5543\n")?;
    let cfg = PgEnvCfg::load_from_iter_with_env(
        ["pg-embedded-setup-unpriv"],
        Arc::new(isolated_environment(empty.path())),
    )
    .map_err(|err| eyre!("{err:?}"))?;
    ensure!(
        cfg.port == Some(5543),
        "expected the file port 5543, got {:?}",
        cfg.port
    );
    Ok(())
}

/// An environment variable overrides the file.
#[rstest]
fn environment_overrides_the_file(empty: TempDir) -> Result<()> {
    write_pg_toml(empty.path(), "port = 5543\n")?;
    let env = isolated_environment(empty.path()).with_var("PG_PORT", "5544");
    let cfg = PgEnvCfg::load_from_iter_with_env(["pg-embedded-setup-unpriv"], Arc::new(env))
        .map_err(|err| eyre!("{err:?}"))?;
    ensure!(
        cfg.port == Some(5544),
        "expected the environment port 5544, got {:?}",
        cfg.port
    );
    Ok(())
}

/// An explicit CLI option overrides both the environment and the file.
#[rstest]
fn explicit_cli_overrides_environment_and_file(empty: TempDir) -> Result<()> {
    write_pg_toml(empty.path(), "port = 5543\n")?;
    let env = isolated_environment(empty.path()).with_var("PG_PORT", "5544");
    let cfg = PgEnvCfg::load_from_iter_with_env(
        ["pg-embedded-setup-unpriv", "--port", "5545"],
        Arc::new(env),
    )
    .map_err(|err| eyre!("{err:?}"))?;
    ensure!(
        cfg.port == Some(5545),
        "expected the CLI port 5545, got {:?}",
        cfg.port
    );
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    /// The highest layer that supplies a port wins, and no layer means no
    /// value.
    #[test]
    fn the_highest_present_layer_wins(
        file in proptest::option::of(1024u16..=65535),
        environment in proptest::option::of(1024u16..=65535),
        cli in proptest::option::of(1024u16..=65535),
    ) {
        let empty = TempDir::new().expect("create the working directory");
        if let Some(port) = file {
            write_pg_toml(empty.path(), &format!("port = {port}\n"))
                .expect("write the file layer");
        }
        let mut env = isolated_environment(empty.path());
        if let Some(port) = environment {
            env = env.with_var("PG_PORT", port.to_string());
        }
        let args = cli.map_or_else(
            || vec![String::from("pg-embedded-setup-unpriv")],
            |port| {
                vec![
                    String::from("pg-embedded-setup-unpriv"),
                    String::from("--port"),
                    port.to_string(),
                ]
            },
        );
        let cfg = PgEnvCfg::load_from_iter_with_env(args, Arc::new(env))
            .expect("load the layered configuration");
        prop_assert_eq!(cfg.port, cli.or(environment).or(file));
    }
}
