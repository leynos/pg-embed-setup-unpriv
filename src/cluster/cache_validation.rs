//! What a bootstrap does about trees that fail the cache admission check.
//!
//! The check itself lives with the cache. This module decides the consequences:
//! which installations are refused, which fresh extractions are accepted, and
//! what a failed run says about an entry it passed over.

use camino::Utf8Path;
use color_eyre::eyre::eyre;
use postgresql_embedded::{Settings, Version, VersionReq};
use tracing::warn;

use super::installation;
use crate::{
    TestBootstrapSettings,
    cache::{
        BinaryCacheConfig,
        FRESH_EXTRACTION_MARKER,
        RejectedEntry,
        find_rejected_entry,
        missing_timezone_file,
    },
    error::{BootstrapError, BootstrapResult},
    observability::LOG_TARGET,
};

/// Says which cached entry was passed over when a lifecycle without a cache
/// hit fails, so that an offline run does not report only a network error.
pub(super) fn note_rejected_entry(
    config: &BinaryCacheConfig,
    version_req: &VersionReq,
    settings: &Settings,
    err: BootstrapError,
) -> BootstrapError {
    // With a tree installed, from the cache or otherwise, nothing needed
    // fetching and the entry is not why the run failed.
    if err.kind().is_extension() || installation::resolve_installed_dir(settings).is_some() {
        return err;
    }
    let Some(RejectedEntry { path, missing }) = find_rejected_entry(&config.cache_dir, version_req)
    else {
        return err;
    };
    let kind = err.kind();
    BootstrapError::new(
        kind,
        err.into_report().wrap_err(format!(
            "the cached entry at {path} was rejected because share/timezone/{missing} is missing, \
             so a fresh copy was needed; restore network access and retry, or delete that \
             directory and let a connected run refill it"
        )),
    )
}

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
    let missing = match missing_timezone_file(installed_dir) {
        Ok(Some(missing)) => missing,
        Ok(None) => return,
        Err(err) => {
            warn!(target: LOG_TARGET, path = %installed_dir, error = %err,
                "cannot check the extracted archive");
            return;
        }
    };
    warn!(
        target: LOG_TARGET,
        path = %installed_dir,
        missing = %missing,
        "the extracted archive lacks a time zone file; using it as it is"
    );
    if let Err(err) = std::fs::write(installed_dir.join(FRESH_EXTRACTION_MARKER), "") {
        warn!(target: LOG_TARGET, error = %err, "failed to record the extraction");
    }
}

/// Warns when `chosen` was taken over a newer entry that lacks time zone files.
pub(super) fn warn_skipped_entry(cache_dir: &Utf8Path, version_req: &VersionReq, chosen: &str) {
    let Some(RejectedEntry { path, missing }) = find_rejected_entry(cache_dir, version_req) else {
        return;
    };
    let newer = path
        .file_name()
        .and_then(|name| Version::parse(name).ok())
        .zip(Version::parse(chosen).ok())
        .is_some_and(|(skipped, used)| skipped > used);
    if newer {
        warn!(
            target: LOG_TARGET,
            path = %path,
            missing = %missing,
            used = %chosen,
            "passing over a newer cached entry that lacks a time zone file"
        );
    }
}

/// Warns when a matching entry was passed over for lacking time zone files.
pub(super) fn warn_rejected_entry(cache_dir: &Utf8Path, version_req: &VersionReq) {
    if let Some(RejectedEntry { path, missing }) = find_rejected_entry(cache_dir, version_req) {
        warn!(
            target: LOG_TARGET,
            path = %path,
            missing = %missing,
            "ignoring a cached entry that lacks a time zone file; it will be replaced"
        );
    }
}

#[cfg(test)]
#[path = "cache_validation_tests.rs"]
mod tests;
