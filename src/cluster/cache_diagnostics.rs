//! What a bootstrap says about cached entries the admission check passed over.
//!
//! Nothing here changes a tree. It only warns, or adds to a failure's report.

use camino::Utf8Path;
use postgresql_embedded::{Settings, Version, VersionReq};
use tracing::warn;

use super::installation;
use crate::{
    cache::{BinaryCacheConfig, RejectedEntry, find_rejected_entry},
    error::BootstrapError,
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
#[path = "cache_diagnostics_tests.rs"]
mod tests;
