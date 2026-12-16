//! Shared injected-environment and configuration-file helpers.
//!
//! These helpers keep discovery tests off the process environment and the
//! host configuration directories. Include the module with
//! `#[path = "support/ortho_env.rs"] mod ortho_env;`.

use std::path::Path;

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::Result;
use ortho_config::MapEnv;
use rstest::fixture;
use tempfile::TempDir;

/// Locations where `ortho_config` looks for a user-level configuration file.
///
/// Every entry names the isolated temporary directory, because an unset
/// `XDG_CONFIG_DIRS` would make the loader search `/etc/xdg`.
pub const DISCOVERY_VARS: [&str; 5] = [
    "XDG_CONFIG_HOME",
    "XDG_CONFIG_DIRS",
    "HOME",
    "APPDATA",
    "USERPROFILE",
];

/// An environment with nothing configured, rooted at `empty`.
#[must_use]
pub fn isolated_environment(empty: &Path) -> MapEnv {
    DISCOVERY_VARS
        .into_iter()
        .fold(MapEnv::new().with_current_dir(empty), |env, name| {
            env.with_var(name, empty)
        })
}

/// Write a configuration file named `name` with `contents` into `dir`.
///
/// `name` may carry directories, such as `pg/config.json5`: automatic
/// discovery looks for format variants beneath the application directory, so
/// the parents are created before the file is written.
///
/// # Errors
///
/// Returns an error when the directory cannot be opened, a parent directory
/// cannot be created, or the file cannot be written.
pub fn write_config(dir: &TempDir, name: &str, contents: &str) -> Result<()> {
    let root = Dir::open_ambient_dir(dir.path(), ambient_authority())?;
    if let Some(parent) = Path::new(name)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        root.create_dir_all(parent)?;
    }
    root.write(name, contents)?;
    Ok(())
}

/// Write `.pg.toml` with `contents` into `dir`.
///
/// # Errors
///
/// Returns an error when the directory cannot be opened or the file cannot be
/// written.
pub fn write_pg_toml(dir: &TempDir, contents: &str) -> Result<()> {
    write_config(dir, ".pg.toml", contents)
}

/// An empty directory that doubles as the injected working directory.
#[fixture]
pub fn empty() -> TempDir {
    let dir = TempDir::new().expect("create an empty working directory");
    assert!(dir.path().is_dir(), "the working directory should exist");
    dir
}
