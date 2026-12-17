//! Reuses the superuser password of an existing cluster.
//!
//! `postgresql_embedded::Settings::default()` generates a fresh random password
//! on every bootstrap, but a data directory that already holds a cluster keeps
//! the password its `initdb` was given. Without this step every later
//! bootstrap on a host with prior state starts a server nobody can log in to.
//! The password `initdb` used is the one `postgresql_embedded` wrote to the
//! password file, so it is read back from there.
//!
//! This module is the facade: the public query and command, their tracing and
//! metric emission, and the failure type shared with the adapter. The decision
//! lives in the private `policy` submodule, which reaches the outside world
//! only through its `PasswordStore` port; the private `filesystem` submodule is
//! the production adapter.

mod filesystem;
mod policy;

use camino::Utf8Path;
#[cfg(test)]
use color_eyre::eyre::eyre;
use postgresql_embedded::Settings;
use tracing::{info, warn};

#[cfg(test)]
use self::filesystem::{MAX_PASSWORD_FILE_BYTES, PG_VERSION_MARKER};
use self::{
    filesystem::FilesystemPasswordStore,
    policy::{PasswordDecision, decide_password, query_stored_password},
};
#[cfg(test)]
use crate::error::BootstrapErrorKind;
use crate::{
    error::{BootstrapError, BootstrapResult},
    observability::{self, LOG_TARGET, Metric, PasswordReuseOutcomeMetric},
};

/// Why the bootstrap did or did not adopt a stored password; a bounded label
/// for the `password_reuse` tracing event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordReuseOutcome {
    /// The stored password was adopted.
    Reused,
    /// The caller supplied `PG_PASSWORD`, which always wins.
    ExplicitPassword,
    /// The data directory holds no cluster, so a fresh password is fine.
    NoCluster,
}

/// A failed query, carrying the bounded label its event would use.
///
/// The label travels with the error instead of being emitted by the query, so
/// the query stays free of side effects and the command decides what to
/// publish. The filesystem adapter builds it; the policy passes it through
/// unchanged.
#[derive(Debug)]
pub(super) struct PasswordQueryFailure {
    /// Bounded `outcome` label: `probe_failed`, `missing_file`,
    /// `unreadable_file` or `empty_file`.
    outcome: &'static str,
    /// The same outcome as a bounded metric label.
    metric: PasswordReuseOutcomeMetric,
    /// The categorized error to return.
    error: BootstrapError,
}

/// Reads the password an existing cluster in `data_dir` was initialized with.
///
/// This is the query half of password reuse: it reads the filesystem and
/// changes nothing, including emitting nothing. A caller that wants the
/// `password_reuse` failure event calls [`reuse_existing_password`], which is
/// the command half and publishes on every branch. `Ok(None)` means the data directory holds no
/// cluster (no `PG_VERSION` marker). A cluster whose password file is missing,
/// unreadable, or empty is an error, because a server started against it
/// could not be logged in to.
///
/// # Errors
///
/// Returns an error naming the data directory, the password file and the
/// remedies (`PG_PASSWORD`, or removing the stale cluster).
///
/// # Examples
///
/// ```no_run
/// use camino::Utf8Path;
/// use pg_embedded_setup_unpriv::stored_cluster_password;
///
/// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
/// let stored = stored_cluster_password(
///     Utf8Path::new("/var/tmp/pg-embed-1000/data"),
///     Utf8Path::new("/var/tmp/pg-embed-1000/install/.pgpass"),
/// )?;
/// assert!(stored.is_none() || stored.is_some_and(|password| !password.is_empty()));
/// # Ok(())
/// # }
/// ```
pub fn stored_cluster_password(
    data_dir: &Utf8Path,
    password_file: &Utf8Path,
) -> BootstrapResult<Option<String>> {
    let store = FilesystemPasswordStore::new(data_dir, password_file);
    query_stored_password(&store).map_err(|failure| failure.error)
}

/// Probes the `PG_VERSION` marker through the filesystem adapter's single
/// probe conversion, so stale-password cleanup and password reuse cannot
/// disagree about what "no cluster" means. The probe never opens the password
/// file.
///
/// # Errors
///
/// Returns the categorized probe failure when the marker cannot be examined
/// for any reason other than "not found".
pub(super) fn has_cluster_marker(data_dir: &Utf8Path) -> BootstrapResult<bool> {
    filesystem::has_cluster(data_dir).map_err(|failure| failure.error)
}

/// Aligns `settings.password` with the cluster already present in
/// `data_dir`, unless the caller supplied an explicit password.
///
/// This is the command half: it consults the query, mutates only
/// `settings.password`, and is the only place a `password_reuse` event is
/// emitted or a [`Metric::PasswordReuse`] recorded, on success and on every
/// failure branch. Exactly one of each per call. Returns the outcome so
/// callers and the event can report which branch was taken.
///
/// # Errors
///
/// Propagates [`stored_cluster_password`]'s error when the data directory
/// holds a cluster but its password file is missing, unreadable or empty.
///
/// # Examples
///
/// ```no_run
/// use camino::Utf8Path;
/// use pg_embedded_setup_unpriv::{PasswordReuseOutcome, PgEnvCfg, reuse_existing_password};
/// use postgresql_embedded::Settings;
///
/// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
/// let cfg = PgEnvCfg::default();
/// let mut settings = cfg.to_settings()?;
/// let outcome = reuse_existing_password(
///     &mut settings,
///     Utf8Path::new("/var/tmp/pg-embed-1000/data"),
///     Utf8Path::new("/var/tmp/pg-embed-1000/install/.pgpass"),
///     cfg.password.is_some(),
/// )?;
/// assert!(outcome != PasswordReuseOutcome::Reused || !settings.password.is_empty());
/// # Ok(())
/// # }
/// ```
pub fn reuse_existing_password(
    settings: &mut Settings,
    data_dir: &Utf8Path,
    password_file: &Utf8Path,
    is_password_explicit: bool,
) -> BootstrapResult<PasswordReuseOutcome> {
    let store = FilesystemPasswordStore::new(data_dir, password_file);
    let outcome = match decide_password(&store, is_password_explicit) {
        Ok(PasswordDecision::Reuse(stored)) => {
            settings.password = stored;
            PasswordReuseOutcome::Reused
        }
        Ok(PasswordDecision::ExplicitPassword) => PasswordReuseOutcome::ExplicitPassword,
        Ok(PasswordDecision::NoCluster) => PasswordReuseOutcome::NoCluster,
        // The query publishes nothing, so the command emits the failure event
        // on its behalf before propagating the error.
        Err(failure) => {
            log_failure(failure.outcome, data_dir, password_file);
            observability::record(Metric::PasswordReuse(failure.metric));
            return Err(failure.error);
        }
    };
    log_outcome(outcome, data_dir, password_file);
    observability::record(Metric::PasswordReuse(metric_for(outcome)));
    Ok(outcome)
}

/// Maps a success outcome onto its bounded metric label.
const fn metric_for(outcome: PasswordReuseOutcome) -> PasswordReuseOutcomeMetric {
    match outcome {
        PasswordReuseOutcome::Reused => PasswordReuseOutcomeMetric::Reused,
        PasswordReuseOutcome::ExplicitPassword => PasswordReuseOutcomeMetric::ExplicitPassword,
        PasswordReuseOutcome::NoCluster => PasswordReuseOutcomeMetric::NoCluster,
    }
}

/// Emits the bounded `password_reuse` event; no path or secret is a label.
fn log_outcome(outcome: PasswordReuseOutcome, data_dir: &Utf8Path, password_file: &Utf8Path) {
    info!(
        target: LOG_TARGET,
        outcome = ?outcome,
        data_dir = %data_dir,
        password_file = %password_file,
        "password_reuse"
    );
}

/// Emits the bounded `password_reuse` failure event before the error is
/// returned; `outcome` is one of `probe_failed`, `missing_file`,
/// `unreadable_file` or `empty_file`, and no secret is ever a label.
fn log_failure(outcome: &'static str, data_dir: &Utf8Path, password_file: &Utf8Path) {
    warn!(
        target: LOG_TARGET,
        outcome,
        data_dir = %data_dir,
        password_file = %password_file,
        "password_reuse"
    );
}

#[cfg(test)]
#[path = "../password_tests.rs"]
mod tests;
