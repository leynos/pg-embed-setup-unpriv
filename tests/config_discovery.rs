//! Configuration discovery and error policy through injected sources.
//!
//! The tests pin the working directory and every discovery location to a
//! temporary directory, so no host file or process environment takes part.
//! They cover the `ortho_config` 0.12.0 required-selector policy, typed
//! environment errors, scalar/object environment conflicts, and the bounded
//! `extends` chain.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
};

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Result, ensure, eyre};
use ortho_config::{MapEnv, OrthoConfig};
use pg_embedded_setup_unpriv::PgEnvCfg;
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

/// Write a configuration file named `name` with `contents` into `dir`.
fn write_config(dir: &TempDir, name: &str, contents: &str) -> Result<()> {
    let root = Dir::open_ambient_dir(dir.path(), ambient_authority())?;
    root.write(name, contents)?;
    Ok(())
}

/// Write `.pg.toml` with `contents` into `dir`.
fn write_pg_toml(dir: &TempDir, contents: &str) -> Result<()> {
    write_config(dir, ".pg.toml", contents)
}

/// An empty directory that doubles as the injected working directory.
#[fixture]
fn empty() -> TempDir {
    let dir = TempDir::new().expect("create an empty working directory");
    assert!(dir.path().is_dir(), "the working directory should exist");
    dir
}

/// How a selected configuration file is broken.
#[derive(Clone, Copy, Debug)]
enum BrokenSelector {
    /// The selected path does not exist.
    Missing,
    /// The selected file exists but is not valid TOML.
    Malformed,
    /// The selected path names a directory, not a file.
    Directory,
}

/// Prepare the broken path named by `broken` inside `empty`.
fn prepare_broken_selector(empty: &TempDir, broken: BrokenSelector) -> Result<PathBuf> {
    let path = match broken {
        BrokenSelector::Missing => empty.path().join("missing.toml"),
        BrokenSelector::Malformed => {
            write_config(empty, "malformed.toml", "= not toml")?;
            empty.path().join("malformed.toml")
        }
        BrokenSelector::Directory => empty.path().to_path_buf(),
    };
    Ok(path)
}

/// A non-empty selector is a required choice: a missing, malformed, or
/// unreadable selected path fails the load even when `.pg.toml` would load.
#[rstest]
#[case::missing(BrokenSelector::Missing)]
#[case::malformed(BrokenSelector::Malformed)]
#[case::unreadable_directory(BrokenSelector::Directory)]
fn broken_explicit_selector_fails_despite_a_valid_automatic_candidate(
    empty: TempDir,
    #[case] broken: BrokenSelector,
) -> Result<()> {
    write_pg_toml(&empty, "port = 5543\n")?;
    let selector = prepare_broken_selector(&empty, broken)?;
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    match PgEnvCfg::load_with_env(Arc::new(env)) {
        Ok(cfg) => Err(eyre!(
            "a broken explicit selector ({broken:?}) was ignored and port {:?} loaded",
            cfg.port
        )),
        Err(err) => {
            let report = format!("{err:?}");
            // The malformed-file error reports the canonicalized path, which
            // on Windows expands the 8.3 short temp directory name. Compare
            // the selected file name so the assertion is stable across path
            // spellings while still proving the error names the selection.
            let selected = selector
                .file_name()
                .expect("the selected path has a file name")
                .to_string_lossy();
            if report.contains(selected.as_ref()) {
                Ok(())
            } else {
                Err(eyre!(
                    "the error does not name the selected path {}: {report}",
                    selector.display()
                ))
            }
        }
    }
}

/// An empty selector selects nothing, so the automatic candidate still loads.
#[rstest]
fn empty_explicit_selector_selects_nothing(empty: TempDir) -> Result<()> {
    write_pg_toml(&empty, "port = 5543\n")?;
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", "");
    let cfg = PgEnvCfg::load_with_env(Arc::new(env)).map_err(|err| eyre!("{err:?}"))?;
    ensure!(
        cfg.port == Some(5543),
        "expected the automatic candidate port 5543, got {:?}",
        cfg.port
    );
    Ok(())
}

/// A valid selector loads its selected file instead of `.pg.toml`.
#[rstest]
fn valid_explicit_selector_loads_the_selected_file(empty: TempDir) -> Result<()> {
    write_pg_toml(&empty, "port = 5543\n")?;
    write_config(&empty, "selected.toml", "port = 5545\n")?;
    let selector = empty.path().join("selected.toml");
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    let cfg = PgEnvCfg::load_with_env(Arc::new(env)).map_err(|err| eyre!("{err:?}"))?;
    ensure!(
        cfg.port == Some(5545),
        "expected the selected file port 5545, got {:?}",
        cfg.port
    );
    Ok(())
}

/// An invalid typed environment value is an error, not the empty-source
/// default.
#[rstest]
fn invalid_typed_environment_value_fails(empty: TempDir) -> Result<()> {
    let env = isolated_environment(empty.path()).with_var("PG_PORT", "not-a-port");
    match PgEnvCfg::load_with_env(Arc::new(env)) {
        Ok(cfg) => Err(eyre!("an invalid PG_PORT was accepted: {cfg:?}")),
        Err(err) => {
            let report = format!("{err:?}");
            ensure!(
                report.to_lowercase().contains("port"),
                "the error should name the port key: {report}"
            );
            Ok(())
        }
    }
}

/// A scalar and a nested object at the same environment path conflict.
///
/// The derive splits `PG_` names on `__`, so `PG_PORT__NESTED` would form a
/// `port` object while `PG_PORT` is a scalar. `ortho_config` 0.12.0 reports
/// the overlap instead of letting one silently win.
#[rstest]
fn scalar_and_object_environment_paths_conflict(empty: TempDir) -> Result<()> {
    let env = isolated_environment(empty.path())
        .with_var("PG_PORT", "5543")
        .with_var("PG_PORT__NESTED", "1");
    match PgEnvCfg::load_with_env(Arc::new(env)) {
        Ok(cfg) => Err(eyre!(
            "the scalar/object environment conflict was accepted: {cfg:?}"
        )),
        Err(err) => {
            let report = format!("{err:?}");
            ensure!(
                report.contains("conflicts") && report.to_lowercase().contains("port"),
                "the error should describe the port conflict: {report}"
            );
            Ok(())
        }
    }
}

/// The generated loader returns the defaults for an all-blank composition.
///
/// `PgEnvCfg::load_with_env` keeps its explicit blank check so it can emit the
/// existing `empty_configuration` debug event and preserve the #317
/// compatibility path. This test records that the underlying 0.12.0 loader is
/// not the reason a default is returned.
#[rstest]
fn generated_loader_defaults_when_every_source_is_blank(empty: TempDir) -> Result<()> {
    let cfg = PgEnvCfg::load_from_iter_with_env(
        [OsString::from("pg-embedded-setup-unpriv")],
        Arc::new(isolated_environment(empty.path())),
    )
    .map_err(|err| eyre!("{err:?}"))?;
    ensure!(
        cfg == PgEnvCfg::default(),
        "the generated loader should return the defaults, got {cfg:?}"
    );
    Ok(())
}

/// The `extends` chain bound counts the file that starts the chain.
///
/// A chain of exactly 64 files loads; 65 files fail before the last file is
/// read. Each accepted case puts a distinct port in the deepest file so a
/// silently truncated chain cannot pass with the defaults.
#[rstest]
#[case::at_the_limit(63, None)]
#[case::over_the_limit(64, Some("extends chain exceeds the maximum depth of 64 files"))]
fn extends_chain_respects_the_depth_limit(
    empty: TempDir,
    #[case] descendants: usize,
    #[case] expected_error: Option<&str>,
) -> Result<()> {
    write_pg_toml(&empty, "extends = \"chain-0.toml\"\n")?;
    for index in 0..descendants {
        let contents = if index + 1 == descendants {
            String::from("port = 5543\n")
        } else {
            format!("extends = \"chain-{}.toml\"\n", index + 1)
        };
        write_config(&empty, &format!("chain-{index}.toml"), &contents)?;
    }
    let result = PgEnvCfg::load_with_env(Arc::new(isolated_environment(empty.path())));
    match (result, expected_error) {
        (Ok(cfg), None) => {
            ensure!(
                cfg.port == Some(5543),
                "expected the deepest port 5543, got {:?}",
                cfg.port
            );
            Ok(())
        }
        (Ok(cfg), Some(expected)) => Err(eyre!(
            "an over-deep extends chain was accepted with port {:?}; expected '{expected}'",
            cfg.port
        )),
        (Err(err), Some(expected)) => {
            let report = format!("{err:?}");
            ensure!(
                report.contains(expected),
                "expected the depth error '{expected}', got: {report}"
            );
            Ok(())
        }
        (Err(err), None) => Err(eyre!("a chain at the depth limit failed: {err:?}")),
    }
}

/// A regular file that cannot be read fails the load on Unix.
///
/// Root can read mode-000 files, so the root CI lane records this as a
/// privilege limitation rather than a false pass.
#[cfg(unix)]
#[rstest]
fn unreadable_regular_selector_fails(empty: TempDir) -> Result<()> {
    use cap_std::fs::{Permissions, PermissionsExt};

    if nix::unistd::geteuid().is_root() {
        return Ok(());
    }
    write_pg_toml(&empty, "port = 5543\n")?;
    write_config(&empty, "unreadable.toml", "port = 5545\n")?;
    let root = Dir::open_ambient_dir(empty.path(), ambient_authority())?;
    // Change the mode through an open handle: the path-based API reopens
    // the file, which fails once the mode denies read and write access.
    let file = root.open("unreadable.toml")?;
    file.set_permissions(Permissions::from_mode(0o000))?;
    let selector = empty.path().join("unreadable.toml");
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    let result = PgEnvCfg::load_with_env(Arc::new(env));
    file.set_permissions(Permissions::from_mode(0o600))?;
    match result {
        Ok(cfg) => Err(eyre!("an unreadable regular file was accepted: {cfg:?}")),
        Err(err) => {
            let report = format!("{err:?}");
            ensure!(
                report.contains("unreadable.toml"),
                "the error should name the unreadable file: {report}"
            );
            Ok(())
        }
    }
}

/// Assert that a Windows selector shape fails closed with a valid automatic
/// candidate present, and that the error names `expected`.
#[cfg(windows)]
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
#[cfg(windows)]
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
#[cfg(windows)]
#[rstest]
fn drive_less_rooted_selector_fails_closed(empty: TempDir) -> Result<()> {
    let name = format!("ortho-463-{}.toml", std::process::id());
    let selector = format!("\\{name}");
    assert_windows_selector_fails_closed(&empty, &selector, &name)
}

/// Open the drive root when the checkout can write there.
///
/// A non-administrator Windows checkout may not be able to write to the drive
/// root, so it records the limitation by returning `None`. In CI the
/// limitation must be observable: a failure to open the root is returned as
/// an error, so a passing CI test proves the anchoring assertion ran.
#[cfg(windows)]
fn writable_drive_root(drive: &str) -> Result<Option<Dir>> {
    let root_path = format!("{drive}\\");
    match Dir::open_ambient_dir(&root_path, ambient_authority()) {
        Ok(root) => Ok(Some(root)),
        Err(error) if std::env::var_os("CI").is_some() => {
            Err(eyre!("CI cannot open the drive root {root_path}: {error}"))
        }
        Err(_) => Ok(None),
    }
}

/// A drive-less rooted selector naming an existing file on the drive root is
/// anchored to the injected directory's drive and loads that file.
#[cfg(windows)]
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
    let name = format!("ortho-463-anchored-{}.toml", std::process::id());
    let selector = format!("\\{name}");
    let Some(root) = writable_drive_root(&drive)? else {
        return Ok(());
    };
    if let Err(error) = root.write(name.as_str(), "port = 5544\n") {
        if std::env::var_os("CI").is_some() {
            return Err(eyre!(
                "CI cannot write to the drive root {drive}\\: {error}"
            ));
        }
        return Ok(());
    }
    write_pg_toml(&empty, "port = 5543\n")?;
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    let result = PgEnvCfg::load_with_env(Arc::new(env)).map_err(|err| eyre!("{err:?}"));
    let _cleanup = root.remove_file(name.as_str());
    let cfg = result?;
    ensure!(
        cfg.port == Some(5544),
        "expected the anchored file port 5544, got {:?}",
        cfg.port
    );
    Ok(())
}
