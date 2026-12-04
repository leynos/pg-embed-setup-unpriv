//! Windows-only path-shape tests for explicit configuration selectors.
//!
//! Linux cannot construct drive-relative or drive-less rooted paths, so the
//! Windows CI lane is their platform evidence.

#![cfg(windows)]

use std::{io::Write as _, sync::Arc};

use color_eyre::eyre::{Result, ensure, eyre};
use ortho_config::OrthoConfig;
use pg_embedded_setup_unpriv::PgEnvCfg;
use rstest::rstest;
use tempfile::{Builder, TempDir};

#[path = "support/ortho_env.rs"]
mod ortho_env;

use ortho_env::{empty, isolated_environment, write_pg_toml};

/// Assert that a Windows selector shape fails closed with a valid automatic
/// candidate present, and that the error names `expected`.
fn assert_windows_selector_fails_closed(
    empty: &TempDir,
    selector: &str,
    expected: &str,
) -> Result<()> {
    write_pg_toml(empty, "port = 5543\n")?;
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", selector);
    match PgEnvCfg::load_with_env(Arc::new(env)) {
        Ok(cfg) => Err(eyre!(
            "the Windows selector {selector} was accepted: {cfg:?}"
        )),
        Err(err) => {
            let report = format!("{err:?}");
            ensure!(
                report.contains(expected),
                "the error should name {expected}: {report}"
            );
            Ok(())
        }
    }
}

/// A drive-relative explicit selector cannot be anchored and fails closed.
#[rstest]
fn drive_relative_selector_fails_closed(empty: TempDir) -> Result<()> {
    let drive = empty
        .path()
        .components()
        .next()
        .expect("the temporary directory has a drive prefix")
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    let selector = format!("{drive}config.toml");
    assert_windows_selector_fails_closed(&empty, &selector, "config.toml")
}

/// A drive-less rooted explicit selector is anchored to the injected
/// directory's drive; a missing anchored file is still a required failure.
#[rstest]
fn drive_less_rooted_selector_fails_closed(empty: TempDir) -> Result<()> {
    let name = format!("ortho-463-{}.toml", std::process::id());
    let selector = format!("\\{name}");
    assert_windows_selector_fails_closed(&empty, &selector, &name)
}

/// A drive-less rooted selector naming an existing file on the drive root is
/// anchored to the injected directory's drive and loads that file.
///
/// A non-administrator Windows checkout records the drive-root limitation by
/// returning early. In CI a failure to create the temporary file is an error,
/// so a passing CI test proves the anchoring assertion ran. The temporary
/// file removes itself on every return path.
#[rstest]
fn drive_less_rooted_selector_loads_the_anchored_file(empty: TempDir) -> Result<()> {
    let drive = empty
        .path()
        .components()
        .next()
        .expect("the temporary directory has a drive prefix")
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    let root_path = format!("{drive}\\");
    let mut temporary = match Builder::new()
        .prefix("ortho-463-")
        .suffix(".toml")
        .tempfile_in(&root_path)
    {
        Ok(temporary) => temporary,
        Err(error) if std::env::var_os("CI").is_some() => {
            return Err(eyre!(
                "CI cannot create a drive-root temporary file in {root_path}: {error}"
            ));
        }
        Err(_) => return Ok(()),
    };
    temporary.write_all(b"port = 5544\n")?;
    temporary.flush()?;
    let name = temporary
        .path()
        .file_name()
        .expect("the temporary file has a name")
        .to_string_lossy()
        .into_owned();
    let selector = format!("\\{name}");
    write_pg_toml(&empty, "port = 5543\n")?;
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    let cfg = PgEnvCfg::load_with_env(Arc::new(env)).map_err(|err| eyre!("{err:?}"))?;
    ensure!(
        cfg.port == Some(5544),
        "expected the anchored file port 5544, got {:?}",
        cfg.port
    );
    Ok(())
}
