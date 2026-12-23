//! What a bootstrap does about trees that fail the cache admission check.
//!
//! The check itself lives with the cache. This module decides the consequences:
//! which installations are refused and which fresh extractions are accepted.
//! `cache_diagnostics` says what a run reports about an entry it passed over.

use camino::Utf8Path;
use color_eyre::eyre::eyre;
use postgresql_embedded::Settings;
use tracing::warn;

use super::installation;
use crate::{
    TestBootstrapSettings,
    cache::{FRESH_EXTRACTION_MARKER, missing_timezone_file},
    error::{BootstrapError, BootstrapResult},
    observability::LOG_TARGET,
};

/// What `Setup` will find in the installation directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InstallOrigin {
    /// A tree that is already there, or one copied from the cache.
    Reused,
    /// Nothing yet: `Setup` will extract an archive.
    Extracted,
}

/// Checks the installation `Setup` would reuse, and records whether there is one.
///
/// # Errors
///
/// Fails when an existing tree lacks time zone files and the cache did not
/// overwrite it. A server may be running from that tree, so it is neither
/// repaired nor removed here.
pub(super) fn inspect_install(
    bootstrap: &TestBootstrapSettings,
    cache_hit: bool,
) -> BootstrapResult<InstallOrigin> {
    let Some(dir) = installation::resolve_installed_dir(&bootstrap.settings) else {
        return Ok(InstallOrigin::Extracted);
    };
    let Some(utf8_dir) = Utf8Path::from_path(&dir) else {
        return Ok(InstallOrigin::Reused);
    };
    let check = missing_timezone_file(utf8_dir).map_err(|err| {
        BootstrapError::from(eyre!(
            "could not check the PostgreSQL installation at {utf8_dir}: {err}"
        ))
    })?;
    match check {
        Some(missing) if !cache_hit => Err(BootstrapError::from(eyre!(
            "the PostgreSQL installation at {utf8_dir} is missing share/timezone/{missing}; stop \
             any server running from it, move out any data directory inside it, keep the password \
             in its .pgpass file if a cluster still needs it, then delete that directory and retry"
        ))),
        _ => Ok(InstallOrigin::Reused),
    }
}

/// Accepts the tree this run extracted even if it fails the check, and records
/// that in it, so that an archive built that way is not rejected, and fetched
/// again, on every run.
pub(super) fn accept_extracted_tree(settings: &Settings) {
    let Some(dir) = installation::resolve_installed_dir(settings) else {
        return;
    };
    let Some(installed_dir) = Utf8Path::from_path(&dir) else {
        return;
    };
    let Some(missing) = extracted_tree_needing_note(installed_dir) else {
        return;
    };
    warn!(
        target: LOG_TARGET,
        path = %installed_dir,
        missing = %missing,
        "the extracted archive lacks a time zone file; using it as it is"
    );
    record_extracted_tree(installed_dir);
}

/// Returns the file a freshly extracted tree lacks, when it needs the note.
fn extracted_tree_needing_note(installed_dir: &Utf8Path) -> Option<&'static str> {
    missing_timezone_file(installed_dir).unwrap_or_else(|err| {
        warn!(target: LOG_TARGET, path = %installed_dir, error = %err,
            "cannot check the extracted archive");
        None
    })
}

/// Writes the note into the tree. Best effort: a note that cannot be written
/// must not fail a working cluster.
fn record_extracted_tree(installed_dir: &Utf8Path) {
    if let Err(err) = std::fs::write(installed_dir.join(FRESH_EXTRACTION_MARKER), "") {
        warn!(target: LOG_TARGET, error = %err, "failed to record the extraction");
    }
}

#[cfg(test)]
#[path = "cache_validation_tests.rs"]
mod tests;
