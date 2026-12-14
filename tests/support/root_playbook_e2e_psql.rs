//! Drives the installed `psql` for the root-playbook example end-to-end test.
//!
//! The example test runs the client the playbook documents — not only the
//! Diesel driver — against the cluster it started. In the root CI lane the
//! cluster is worker-backed, so this also exercises `psql` through the worker.

use std::{path::PathBuf, process::Command};

use camino::Utf8Path;

/// The wrong password that must be rejected.
const WRONG_PASSWORD: &str = "definitely-not-the-cluster-password";

/// An authentication attempt that did not behave as expected.
#[derive(Debug)]
pub(crate) struct PsqlFailure(pub(crate) String);

impl std::fmt::Display for PsqlFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The printed connection details `psql` needs.
pub(crate) struct Target<'a> {
    /// The printed host.
    pub(crate) host: &'a str,
    /// The printed port.
    pub(crate) port: &'a str,
    /// The printed superuser name.
    pub(crate) user: &'a str,
}

/// Runs `psql` with `secret`, then a wrong one that must fail with an
/// authentication error.
///
/// # Errors
///
/// Returns a failure when no `psql` is installed, `secret` is rejected, or the
/// wrong password is accepted or fails for another reason.
pub(crate) fn accepts_and_rejects(
    install_dir: &Utf8Path,
    target: &Target<'_>,
    secret: &str,
) -> std::result::Result<(), PsqlFailure> {
    let psql = find_psql(install_dir)
        .ok_or_else(|| PsqlFailure(format!("no psql under {install_dir}")))?;
    let ok = run(&psql, target, secret)?;
    if !ok.status.success() {
        return Err(PsqlFailure(format!(
            "psql rejected the correct password:\n{}",
            redact(&String::from_utf8_lossy(&ok.stderr), secret),
        )));
    }
    let wrong = run(&psql, target, WRONG_PASSWORD)?;
    let stderr = String::from_utf8_lossy(&wrong.stderr);
    if wrong.status.success() || !stderr.contains("password authentication failed") {
        return Err(PsqlFailure(format!(
            "psql did not reject the wrong password with an authentication error:\n{}",
            redact(&stderr, secret),
        )));
    }
    Ok(())
}

/// Runs `psql` once with `password`, selecting a constant row.
fn run(
    psql: &PathBuf,
    target: &Target<'_>,
    password: &str,
) -> std::result::Result<std::process::Output, PsqlFailure> {
    Command::new(psql)
        // `-X` skips `.psqlrc`, so a personal startup script cannot discard
        // the probe's connection or otherwise change its behaviour.
        .args([
            "-X",
            "-h",
            target.host,
            "-p",
            target.port,
            "-U",
            target.user,
            "-d",
            "postgres",
            "-tAc",
            "SELECT 1",
        ])
        .env("PGPASSWORD", password)
        .output()
        .map_err(|err| PsqlFailure(format!("run psql: {err}")))
}

/// Finds an installed `psql` in the cluster's installation tree.
fn find_psql(install_dir: &Utf8Path) -> Option<PathBuf> {
    let direct = install_dir.join("bin/psql");
    if direct.is_file() {
        return Some(direct.into_std_path_buf());
    }
    std::fs::read_dir(install_dir)
        .ok()?
        .filter_map(Result::ok)
        .find_map(|entry| {
            let candidate = entry.path().join("bin/psql");
            candidate.is_file().then_some(candidate)
        })
}

/// Redacts the synthetic password before it reaches a diagnostics message.
fn redact(text: &str, secret: &str) -> String { text.replace(secret, "[REDACTED]") }
