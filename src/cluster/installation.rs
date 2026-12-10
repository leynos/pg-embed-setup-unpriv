//! Installation directory and port resolution for `TestCluster`.
//!
//! Handles refreshing the installation directory and port after worker setup,
//! as well as reading `postmaster.pid` for port discovery.

use std::{path::Path, time::Duration};

use color_eyre::eyre::eyre;
use postgresql_embedded::{Settings, Version, VersionReq};

use crate::{TestBootstrapSettings, error::BootstrapResult, observability::LOG_TARGET};

/// Number of attempts to read the postmaster port.
pub(super) const POSTMASTER_PORT_ATTEMPTS: usize = 10;

/// Delay between postmaster port read attempts.
pub(super) const POSTMASTER_PORT_DELAY: Duration = Duration::from_millis(100);

/// Refreshes the installation directory after worker setup.
///
/// The worker helper may install `PostgreSQL` under a subdirectory, so we
/// re-resolve the installation directory before starting the server. This
/// applies whenever the worker runs the lifecycle, whatever its privileges.
pub(super) fn refresh_worker_installation_dir(bootstrap: &mut TestBootstrapSettings) {
    if bootstrap.execution_mode != crate::ExecutionMode::Subprocess {
        return;
    }

    if let Some(installed_dir) = resolve_installed_dir(&bootstrap.settings) {
        bootstrap.settings.installation_dir = installed_dir;
    }
}

/// Internal macro to implement `refresh_worker_port` logic.
macro_rules! refresh_worker_port_impl {
    ($bootstrap:expr, $retry_call:expr) => {{
        if $bootstrap.execution_mode != crate::ExecutionMode::Subprocess {
            return Ok(());
        }

        let pid_path = $bootstrap.settings.data_dir.join("postmaster.pid");
        if let Some(port) = $retry_call? {
            $bootstrap.settings.port = port;
            return Ok(());
        }

        tracing::debug!(
            target: LOG_TARGET,
            path = %pid_path.display(),
            "postmaster.pid missing after start; keeping configured port"
        );
        Ok(())
    }};
}

/// Refreshes the worker port (synchronous variant).
pub(super) fn refresh_worker_port(bootstrap: &mut TestBootstrapSettings) -> BootstrapResult<()> {
    refresh_worker_port_impl!(
        bootstrap,
        read_postmaster_port_with_retry(&bootstrap.settings.data_dir.join("postmaster.pid"))
    )
}

/// Refreshes the worker port (async variant).
#[cfg(feature = "async-api")]
pub(super) async fn refresh_worker_port_async(
    bootstrap: &mut TestBootstrapSettings,
) -> BootstrapResult<()> {
    refresh_worker_port_impl!(
        bootstrap,
        read_postmaster_port_with_retry_async(&bootstrap.settings.data_dir.join("postmaster.pid"))
            .await
    )
}

/// Reads the postmaster port with retry (synchronous).
fn read_postmaster_port_with_retry(pid_path: &Path) -> BootstrapResult<Option<u16>> {
    for _ in 0..POSTMASTER_PORT_ATTEMPTS {
        if let Some(port) = read_postmaster_port(pid_path)? {
            return Ok(Some(port));
        }
        std::thread::sleep(POSTMASTER_PORT_DELAY);
    }
    Ok(None)
}

/// Reads the postmaster port with retry (async).
#[cfg(feature = "async-api")]
async fn read_postmaster_port_with_retry_async(pid_path: &Path) -> BootstrapResult<Option<u16>> {
    for _ in 0..POSTMASTER_PORT_ATTEMPTS {
        if let Some(port) = read_postmaster_port_async(pid_path).await? {
            return Ok(Some(port));
        }
        tokio::time::sleep(POSTMASTER_PORT_DELAY).await;
    }
    Ok(None)
}

/// Reads the port from a postmaster.pid file (async).
///
/// Returns `Ok(None)` for retryable conditions: file not found, missing port line,
/// or unparsable port value. Returns `Err` only for unexpected I/O errors.
#[cfg(feature = "async-api")]
async fn read_postmaster_port_async(pid_path: &Path) -> BootstrapResult<Option<u16>> {
    let Some(contents) = read_pid_file_contents_async(pid_path).await? else {
        return Ok(None);
    };
    Ok(parse_port_from_pid_contents(&contents, pid_path))
}

/// Internal macro to implement `read_pid_file_contents` logic.
macro_rules! read_pid_file_contents_impl {
    ($read_fn:expr, $pid_path:expr) => {
        match $read_fn {
            Ok(contents) => Ok(Some(contents)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(crate::error::BootstrapError::from(eyre!(
                "failed to read postmaster pid at {}: {err}",
                $pid_path.display()
            ))),
        }
    };
}

/// Reads the contents of a postmaster.pid file if it exists (async).
#[cfg(feature = "async-api")]
async fn read_pid_file_contents_async(pid_path: &Path) -> BootstrapResult<Option<String>> {
    read_pid_file_contents_impl!(tokio::fs::read_to_string(pid_path).await, pid_path)
}

/// Reads the port from a postmaster.pid file.
///
/// Returns `Ok(None)` for retryable conditions: file not found, missing port line,
/// or unparsable port value. Returns `Err` only for unexpected I/O errors.
fn read_postmaster_port(pid_path: &Path) -> BootstrapResult<Option<u16>> {
    let Some(contents) = read_pid_file_contents(pid_path)? else {
        return Ok(None);
    };
    Ok(parse_port_from_pid_contents(&contents, pid_path))
}

/// Reads the contents of a postmaster.pid file if it exists.
fn read_pid_file_contents(pid_path: &Path) -> BootstrapResult<Option<String>> {
    read_pid_file_contents_impl!(std::fs::read_to_string(pid_path), pid_path)
}

/// Parses the port from postmaster.pid contents.
///
/// Returns `None` if the port line is missing or cannot be parsed.
fn parse_port_from_pid_contents(contents: &str, pid_path: &Path) -> Option<u16> {
    let port_line = contents.lines().nth(3)?;
    port_line
        .trim()
        .parse::<u16>()
        .inspect_err(|err| log_port_parse_failure(pid_path, err, port_line))
        .ok()
}

/// Logs a debug message when port parsing fails.
fn log_port_parse_failure(pid_path: &Path, err: &std::num::ParseIntError, port_line: &str) {
    tracing::debug!(
        target: LOG_TARGET,
        path = %pid_path.display(),
        error = %err,
        port_line = %port_line,
        "failed to parse postmaster port, will retry"
    );
}

/// Resolves the installed directory from settings.
///
/// Searches for a directory containing a `bin/` subdirectory within the
/// installation directory. A version-named child is only eligible when the
/// settings' version requirement accepts it, so an exact pin such as `=18.6.0`
/// cannot silently resolve to a newer release left in the same tree.
pub(crate) fn resolve_installed_dir(settings: &Settings) -> Option<std::path::PathBuf> {
    let install_dir = &settings.installation_dir;

    let (selected, outcome) = if install_dir.join("bin").is_dir() {
        (Some(install_dir.clone()), "direct")
    } else if settings.trust_installation_dir {
        (Some(install_dir.clone()), "trusted")
    } else {
        select_versioned_installation(install_dir, &settings.version)
    };
    log_installation_outcome(outcome);
    selected
}

/// Records the selection outcome without exposing installation paths.
fn log_installation_outcome(outcome: &str) {
    tracing::debug!(
        target: LOG_TARGET,
        operation = "resolve_installed_dir",
        outcome,
        "resolved PostgreSQL installation directory"
    );
}

/// Selects the highest eligible version or lexical fallback within a tree.
fn select_versioned_installation(
    install_dir: &Path,
    requirement: &VersionReq,
) -> (Option<std::path::PathBuf>, &'static str) {
    let mut candidates = eligible_candidates(install_dir, requirement);
    // `Option<Version>` orders `None` before `Some`, so the lexically
    // greatest name wins only when no semver name matches the requirement.
    candidates.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    match candidates.pop() {
        Some((Some(_), path)) => (Some(path), "versioned"),
        Some((None, path)) => (Some(path), "unversioned"),
        None => (None, "not_found"),
    }
}

/// Collects the installation subdirectories the requirement accepts.
///
/// Each entry pairs the parsed version with the path, or `None` when the
/// directory name is not semver at all. Those two cases are kept apart on
/// purpose: a semver name the requirement rejects is dropped, because falling
/// back to it lexically would undo the pin, while a name that never parses is
/// kept so a hand-made directory still resolves rather than being ignored.
fn eligible_candidates(
    install_dir: &Path,
    requirement: &VersionReq,
) -> Vec<(Option<Version>, std::path::PathBuf)> {
    let Ok(entries) = std::fs::read_dir(install_dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|dir_entry| {
            let entry = dir_entry.ok()?;
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let path = entry.path();
            if !path.join("bin").is_dir() {
                return None;
            }
            let file_name = entry.file_name();
            let Some(directory_name) = file_name.to_str() else {
                // A non-UTF-8 name cannot be semver; treat it lexically.
                return Some((None, path));
            };
            match Version::parse(directory_name) {
                Ok(version) if requirement.matches(&version) => Some((Some(version), path)),
                Ok(_) => None,
                Err(_) => Some((None, path)),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    //! Tests for cluster installation handling.
    use std::fs;

    use rstest::rstest;

    use super::*;
    use crate::{ExecutionPrivileges, test_support::dummy_settings};

    #[test]
    fn refresh_worker_port_reads_postmaster_pid() {
        let temp_dir = tempfile::tempdir().expect("tempdir");
        let pid_path = temp_dir.path().join("postmaster.pid");
        let contents = format!("12345\n{}\n1700000000\n54321\n", temp_dir.path().display());
        fs::write(&pid_path, contents).expect("write postmaster.pid");

        let mut bootstrap = dummy_settings(ExecutionPrivileges::Root);
        bootstrap.settings.data_dir = temp_dir.path().to_path_buf();
        bootstrap.settings.port = 0;

        refresh_worker_port(&mut bootstrap).expect("refresh worker port");
        assert_eq!(bootstrap.settings.port, 54321);
    }

    #[test]
    fn parse_port_reads_fourth_line() {
        let contents = "12345\n/data\n1700000000\n5544\n";
        assert_eq!(
            parse_port_from_pid_contents(contents, Path::new("postmaster.pid")),
            Some(5544),
        );
    }

    #[test]
    fn parse_port_returns_none_for_missing_or_unparseable_line() {
        assert_eq!(
            parse_port_from_pid_contents("12345\n/data\n", Path::new("p.pid")),
            None,
            "too few lines should yield None"
        );
        assert_eq!(
            parse_port_from_pid_contents("1\n2\n3\nnot-a-port\n", Path::new("p.pid")),
            None,
            "unparseable port line should yield None",
        );
    }

    #[test]
    fn read_postmaster_port_returns_none_when_file_absent() {
        let temp = tempfile::tempdir().expect("tempdir");
        let missing = temp.path().join("postmaster.pid");
        assert_eq!(
            read_postmaster_port(&missing).expect("absent pid file is not an error"),
            None,
        );
    }

    #[test]
    fn refresh_worker_port_is_noop_for_in_process_mode() {
        let mut bootstrap = dummy_settings(ExecutionPrivileges::Unprivileged);
        bootstrap.settings.port = 4321;
        refresh_worker_port(&mut bootstrap).expect("in-process refresh is a no-op");
        assert_eq!(bootstrap.settings.port, 4321, "port must be left unchanged");
    }

    #[test]
    fn refresh_installation_dir_is_noop_for_in_process_mode() {
        let mut bootstrap = dummy_settings(ExecutionPrivileges::Unprivileged);
        let original = bootstrap.settings.installation_dir.clone();
        refresh_worker_installation_dir(&mut bootstrap);
        assert_eq!(bootstrap.settings.installation_dir, original);
    }

    #[test]
    fn resolve_installed_dir_prefers_direct_bin_directory() {
        let temp = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(temp.path().join("bin")).expect("create bin");
        let settings = Settings {
            installation_dir: temp.path().to_path_buf(),
            ..Settings::default()
        };
        assert_eq!(
            resolve_installed_dir(&settings).as_deref(),
            Some(temp.path()),
        );
    }

    #[rstest]
    #[case::highest_matching_version(["16.0.0", "17.0.0"], None, "17.0.0")]
    #[case::exact_requirement(["18.6.0", "18.6.1"], Some("=18.6.0"), "18.6.0")]
    fn resolve_installed_dir_selects_an_eligible_version(
        #[case] versions: [&str; 2],
        #[case] requirement: Option<&str>,
        #[case] expected: &str,
    ) {
        let temp = tempfile::tempdir().expect("tempdir");
        for version in versions {
            fs::create_dir_all(temp.path().join(version).join("bin")).expect("create version bin");
        }
        let mut settings = Settings {
            installation_dir: temp.path().to_path_buf(),
            ..Settings::default()
        };
        if let Some(version_requirement) = requirement {
            settings.version = VersionReq::parse(version_requirement).expect("valid requirement");
        }
        let resolved = resolve_installed_dir(&settings).expect("an eligible dir is resolved");
        assert_eq!(
            resolved.file_name().and_then(|n| n.to_str()),
            Some(expected)
        );
    }

    #[test]
    fn resolve_installed_dir_returns_none_without_candidates() {
        let temp = tempfile::tempdir().expect("tempdir");
        let settings = Settings {
            installation_dir: temp.path().to_path_buf(),
            ..Settings::default()
        };
        assert_eq!(resolve_installed_dir(&settings), None);
    }
}

#[cfg(test)]
#[path = "installation_property_tests.rs"]
mod installation_property_tests;

#[cfg(test)]
#[path = "installation_observability_tests.rs"]
mod installation_observability_tests;
