//! Filesystem adapter for the password-reuse port.
//!
//! The adapter resolves the `PG_VERSION` marker and the password file, and
//! turns their I/O results into [`PasswordQueryFailure`] values. It owns every
//! `std::fs` call, the bounded read, and the path-bearing error messages, so
//! the policy in the parent module never names a filesystem type.

use std::{
    fs::File,
    io::{ErrorKind, Read},
};

use camino::Utf8Path;
use color_eyre::eyre::{Report, eyre};

use super::{PasswordQueryFailure, policy::PasswordStore};
use crate::{
    error::{BootstrapError, BootstrapErrorKind},
    observability::PasswordReuseOutcomeMetric,
};

/// Marker `initdb` leaves in a data directory.
pub(super) const PG_VERSION_MARKER: &str = "PG_VERSION";

/// Most a password file may hold before the read is refused.
///
/// `postgresql_embedded` writes one password and a newline, so the real file
/// is tens of bytes. The cap exists because `stored_cluster_password` is
/// public and takes any path: without it a caller could aim the bootstrap at
/// an arbitrarily large file and the read would allocate all of it before
/// anything rejected the contents. Four kibibytes leaves room for any password
/// a person or a generator would produce.
pub(super) const MAX_PASSWORD_FILE_BYTES: u64 = 4096;

/// Reads cluster state from the real filesystem.
///
/// The adapter borrows both locations for the lifetime of one query or
/// command. Constructing it performs no I/O.
pub(super) struct FilesystemPasswordStore<'a> {
    data_dir: &'a Utf8Path,
    password_file: &'a Utf8Path,
}

impl<'a> FilesystemPasswordStore<'a> {
    /// Borrows `data_dir` and `password_file`; I/O happens only when a method
    /// runs.
    pub(super) const fn new(data_dir: &'a Utf8Path, password_file: &'a Utf8Path) -> Self {
        Self {
            data_dir,
            password_file,
        }
    }
}

impl PasswordStore for FilesystemPasswordStore<'_> {
    fn has_cluster(&self) -> Result<bool, PasswordQueryFailure> { has_cluster(self.data_dir) }

    fn stored_password(&self) -> Result<String, PasswordQueryFailure> {
        read_stored_password(self.password_file, self.data_dir)
    }
}

/// Probes the `PG_VERSION` marker, treating only "not found" as "no
/// cluster"; a permission failure or any other I/O error is propagated so a
/// temporarily unsearchable data directory cannot masquerade as a fresh one.
///
/// A marker counts only when it is a regular file: a directory or other
/// nonregular entry named `PG_VERSION` yields no cluster. Among probe errors,
/// only `NotFound` means absence; every other error is a failure.
///
/// This free function is the one probe conversion. Password reuse reaches it
/// through [`PasswordStore::has_cluster`], and stale-password cleanup calls it
/// directly; neither path opens the password file.
pub(super) fn has_cluster(data_dir: &Utf8Path) -> Result<bool, PasswordQueryFailure> {
    match std::fs::metadata(data_dir.join(PG_VERSION_MARKER)) {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(probe_failure(data_dir, err)),
    }
}

/// Categorizes a failed marker probe, the conversion both cluster-state
/// callers share. A probe never opens the password file.
fn probe_failure(data_dir: &Utf8Path, err: std::io::Error) -> PasswordQueryFailure {
    PasswordQueryFailure {
        outcome: "probe_failed",
        metric: PasswordReuseOutcomeMetric::ProbeFailed,
        error: BootstrapError::new(
            BootstrapErrorKind::ClusterPasswordUnreadable,
            Report::new(err).wrap_err(format!(
                "cannot probe {data_dir} for an existing cluster ({PG_VERSION_MARKER})"
            )),
        ),
    }
}

/// Reads and trims the stored password, turning I/O and emptiness into a
/// categorized error that keeps the original `io::Error` as its source.
fn read_stored_password(
    password_file: &Utf8Path,
    data_dir: &Utf8Path,
) -> Result<String, PasswordQueryFailure> {
    let raw = read_bounded(password_file).map_err(|err| {
        let (kind, hint, outcome, metric) = if err.kind() == ErrorKind::NotFound {
            (
                BootstrapErrorKind::ClusterPasswordMissing,
                "is missing",
                "missing_file",
                PasswordReuseOutcomeMetric::MissingFile,
            )
        } else {
            (
                BootstrapErrorKind::ClusterPasswordUnreadable,
                "cannot be read",
                "unreadable_file",
                PasswordReuseOutcomeMetric::UnreadableFile,
            )
        };
        PasswordQueryFailure {
            outcome,
            metric,
            error: BootstrapError::new(
                kind,
                Report::new(err).wrap_err(format!(
                    "data directory {data_dir} already holds a cluster but its password file \
                     {password_file} {hint}; set PG_PASSWORD to the password that initialized it, \
                     or remove the stale cluster"
                )),
            ),
        }
    })?;
    let stored = raw.trim_end_matches(['\n', '\r']).to_owned();
    if stored.is_empty() {
        return Err(PasswordQueryFailure {
            outcome: "empty_file",
            metric: PasswordReuseOutcomeMetric::EmptyFile,
            error: BootstrapError::new(
                BootstrapErrorKind::ClusterPasswordEmpty,
                eyre!(
                    "password file {password_file} is empty; set PG_PASSWORD or remove the stale \
                     cluster at {data_dir}"
                ),
            ),
        });
    }
    Ok(stored)
}

/// Opens the password file without blocking on a FIFO.
///
/// `O_NONBLOCK` makes the open return at once even when the path names a FIFO
/// with no writer, so the handle can be classified rather than the bootstrap
/// hanging. Read-only is the direction that matters: a read-only open of a
/// writerless FIFO succeeds immediately under `O_NONBLOCK`, and the caller
/// then refuses it on the handle's own type. The flag changes nothing for a
/// regular file, which is the only kind the caller goes on to read.
#[cfg(unix)]
fn open_without_blocking(password_file: &Utf8Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;

    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(password_file)
}

/// Opens the password file; no flag is needed off Unix.
///
/// Windows has no filesystem FIFO, so an ordinary open already returns
/// without waiting for a peer and the caller's classification of the opened
/// handle carries the same guarantee.
#[cfg(not(unix))]
fn open_without_blocking(password_file: &Utf8Path) -> std::io::Result<File> {
    File::open(password_file)
}

/// Reads at most [`MAX_PASSWORD_FILE_BYTES`] from a regular file.
///
/// Three refusals, all reported as ordinary [`std::io::Error`]s so the caller
/// keeps its existing "missing" versus "unreadable" split:
///
/// - anything that is not a regular file, which is decided from the opened handle rather than from
///   the path. Classifying the path and then opening it leaves a window in which the path is
///   replaced, and a FIFO substituted into that window would hang the bootstrap on Unix; opening
///   first with `O_NONBLOCK` closes the window without reintroducing the hang, because the
///   classification and the read then use the one file the open resolved.
/// - a file whose recorded length already exceeds the cap, which is refused without reading a byte.
/// - a file that grows past the cap between the two, which the bounded read catches by asking for
///   one byte more than the cap and rejecting a full buffer.
fn read_bounded(password_file: &Utf8Path) -> std::io::Result<String> {
    let file = open_without_blocking(password_file)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            format!("{password_file} is not a regular file"),
        ));
    }
    if metadata.len() > MAX_PASSWORD_FILE_BYTES {
        return Err(oversized(password_file, metadata.len()));
    }

    let mut raw = String::new();
    file.take(MAX_PASSWORD_FILE_BYTES + 1)
        .read_to_string(&mut raw)?;
    if raw.len() as u64 > MAX_PASSWORD_FILE_BYTES {
        return Err(oversized(password_file, raw.len() as u64));
    }
    Ok(raw)
}

/// The error both size refusals report.
fn oversized(password_file: &Utf8Path, observed: u64) -> std::io::Error {
    std::io::Error::new(
        ErrorKind::InvalidData,
        format!(
            "password file {password_file} is {observed} bytes, above the \
             {MAX_PASSWORD_FILE_BYTES}-byte limit"
        ),
    )
}
