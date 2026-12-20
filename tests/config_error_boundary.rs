//! The setup binary reports configuration errors on stderr and exits non-zero.
//!
//! These child-process tests isolate the public binary boundary from the test
//! process environment. An invalid configuration fails before any bootstrap
//! work, so no PostgreSQL download or cluster start is attempted.

use std::{path::Path, process::Command};

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Result, ensure};
use pgtestkit::test_support::resolve_test_binary;
use rstest::{fixture, rstest};
use tempfile::TempDir;

/// An empty working directory that also holds the discovery locations.
#[fixture]
fn empty() -> TempDir {
    let dir = TempDir::new().expect("create an empty working directory");
    assert!(dir.path().is_dir(), "the working directory should exist");
    dir
}

/// Build a command for the setup binary with an isolated environment.
fn isolated_command(empty: &Path) -> Command {
    let binary = resolve_test_binary("pgtestkit", Some(env!("CARGO_BIN_EXE_pgtestkit")))
        .expect("pgtestkit binary should be available to tests");
    let mut command = Command::new(binary);
    command
        .current_dir(empty)
        .env_clear()
        .env("HOME", empty)
        .env("USERPROFILE", empty)
        .env("XDG_CONFIG_HOME", empty)
        .env("XDG_CONFIG_DIRS", empty)
        .env("APPDATA", empty);
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

/// Assert that `command` fails with status 1, empty stdout, and `expected`
/// in stderr.
fn assert_configuration_failure(mut command: Command, expected: &str) -> Result<()> {
    let output = command.output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    ensure!(
        !output.status.success(),
        "the binary accepted an invalid configuration; stderr: {stderr}"
    );
    ensure!(
        output.status.code() == Some(1),
        "expected exit status 1, got {:?}; stderr: {stderr}",
        output.status
    );
    ensure!(stdout.is_empty(), "expected empty stdout, got: {stdout}");
    ensure!(
        stderr.to_lowercase().contains(expected),
        "stderr should contain {expected:?}: {stderr}"
    );
    Ok(())
}

/// An invalid typed environment value fails at the binary boundary.
#[rstest]
fn invalid_environment_value_fails_at_the_binary_boundary(empty: TempDir) -> Result<()> {
    let mut command = isolated_command(empty.path());
    command.env("PG_PORT", "not-a-port");
    assert_configuration_failure(command, "port")
}

/// A broken explicit selector fails at the binary boundary even when a valid
/// `.pg.toml` is present.
#[rstest]
fn broken_config_path_fails_at_the_binary_boundary(empty: TempDir) -> Result<()> {
    let root = Dir::open_ambient_dir(empty.path(), ambient_authority())?;
    root.write(".pg.toml", "port = 5543\n")?;
    let missing = empty.path().join("missing.toml");
    let mut command = isolated_command(empty.path());
    command.env("PG_CONFIG_PATH", missing);
    assert_configuration_failure(command, "missing.toml")
}
