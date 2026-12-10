//! Mapping from extension outcomes to bounded metric labels.
//!
//! Recording sites call these wrappers so each label is derived where the
//! outcome is already known and nowhere else. Every wrapper is a thin call
//! into [`crate::observability::record`], which does nothing when no recorder
//! is installed.

use super::archive::CachedState;
use crate::{
    error::{BootstrapErrorKind, BootstrapResult},
    observability::{
        ExtensionArchiveOutcomeMetric,
        ExtensionCacheStateMetric,
        ExtensionDownloadMetric,
        ExtensionDownloadOutcomeMetric,
        ExtensionDownloadTargetMetric,
        ExtensionFileOutcomeMetric,
        ExtensionHookOutcomeMetric,
        Metric,
        record,
    },
};

/// Maps a cache-entry classification to its metric label.
///
/// Kept separate from [`record_cache_label`] so a caller can capture the label
/// while it holds the cache lock and deliver it after releasing the lock.
pub(super) const fn cache_state_label(state: &CachedState) -> ExtensionCacheStateMetric {
    match state {
        CachedState::Missing => ExtensionCacheStateMetric::Missing,
        CachedState::Valid => ExtensionCacheStateMetric::Valid,
        CachedState::Corrupt => ExtensionCacheStateMetric::Corrupt,
        CachedState::Unreadable(_) => ExtensionCacheStateMetric::Unreadable,
    }
}

/// Records one cache-entry classification.
pub(super) fn record_cache_label(label: ExtensionCacheStateMetric) {
    record(Metric::ExtensionCache(label));
}

/// Records one bounded GET, with its target and attempt count.
///
/// The retry limit (`HTTP_ATTEMPTS`, three) fits the metric's `u8`, so the
/// conversion cannot truncate; saturating keeps it total anyway.
pub(super) fn record_download(
    outcome: ExtensionDownloadOutcomeMetric,
    target: ExtensionDownloadTargetMetric,
    attempts: u32,
) {
    let bounded_attempts = u8::try_from(attempts).unwrap_or(u8::MAX);
    record(Metric::ExtensionDownload(ExtensionDownloadMetric::new(
        outcome,
        target,
        bounded_attempts,
    )));
}

/// Records the validation outcome of one extension archive.
pub(super) fn record_archive(outcome: ExtensionArchiveOutcomeMetric) {
    record(Metric::ExtensionArchive(outcome));
}

/// Records what installing one extension file did.
pub(super) fn record_file(outcome: ExtensionFileOutcomeMetric) {
    record(Metric::ExtensionFile(outcome));
}

/// Records the terminal outcome of one configured extension hook.
pub(crate) fn record_hook(result: &BootstrapResult<()>) {
    record(Metric::ExtensionHook(hook_outcome(result)));
}

/// Maps a hook result to its terminal label.
///
/// Every `BootstrapErrorKind::Extension*` kind maps to its own value; any
/// other kind is an [`ExtensionHookOutcomeMetric::OtherFailure`], because the
/// hook ended before or outside extension installation.
pub(super) const fn hook_outcome(result: &BootstrapResult<()>) -> ExtensionHookOutcomeMetric {
    match result {
        Ok(()) => ExtensionHookOutcomeMetric::Installed,
        Err(error) => kind_outcome(error.kind()),
    }
}

/// Maps one error kind to the hook's bounded label.
const fn kind_outcome(kind: BootstrapErrorKind) -> ExtensionHookOutcomeMetric {
    match kind {
        BootstrapErrorKind::ExtensionConfigInvalid => ExtensionHookOutcomeMetric::ConfigInvalid,
        BootstrapErrorKind::ExtensionManifestUnavailable => {
            ExtensionHookOutcomeMetric::ManifestUnavailable
        }
        BootstrapErrorKind::ExtensionManifestDigestMismatch => {
            ExtensionHookOutcomeMetric::ManifestDigestMismatch
        }
        BootstrapErrorKind::ExtensionManifestInvalid => ExtensionHookOutcomeMetric::ManifestInvalid,
        BootstrapErrorKind::ExtensionUnavailable => ExtensionHookOutcomeMetric::Unavailable,
        BootstrapErrorKind::ExtensionArchiveUnavailable => {
            ExtensionHookOutcomeMetric::ArchiveUnavailable
        }
        BootstrapErrorKind::ExtensionArchiveDigestMismatch => {
            ExtensionHookOutcomeMetric::ArchiveDigestMismatch
        }
        BootstrapErrorKind::ExtensionArchiveInvalid => ExtensionHookOutcomeMetric::ArchiveInvalid,
        BootstrapErrorKind::ExtensionInstallFailed => ExtensionHookOutcomeMetric::InstallFailed,
        BootstrapErrorKind::Other
        | BootstrapErrorKind::WorkerBinaryMissing
        | BootstrapErrorKind::WorkerBinaryPathNonUtf8
        | BootstrapErrorKind::ClusterPasswordMissing
        | BootstrapErrorKind::ClusterPasswordUnreadable
        | BootstrapErrorKind::ClusterPasswordEmpty
        | BootstrapErrorKind::RuntimeIncompatible
        | BootstrapErrorKind::RuntimeCheckIndeterminate => ExtensionHookOutcomeMetric::OtherFailure,
    }
}

#[cfg(test)]
mod tests {
    //! The kind-to-label mapping, exhaustive over the extension kinds.

    use color_eyre::eyre::eyre;
    use rstest::rstest;

    use super::{ExtensionHookOutcomeMetric, hook_outcome};
    use crate::error::{BootstrapError, BootstrapErrorKind};

    /// Every extension kind gets its own label, and a non-extension kind is
    /// `OtherFailure` rather than borrowing an extension label.
    #[rstest]
    #[case::config(
        BootstrapErrorKind::ExtensionConfigInvalid,
        ExtensionHookOutcomeMetric::ConfigInvalid
    )]
    #[case::manifest_unavailable(
        BootstrapErrorKind::ExtensionManifestUnavailable,
        ExtensionHookOutcomeMetric::ManifestUnavailable
    )]
    #[case::manifest_digest(
        BootstrapErrorKind::ExtensionManifestDigestMismatch,
        ExtensionHookOutcomeMetric::ManifestDigestMismatch
    )]
    #[case::manifest_invalid(
        BootstrapErrorKind::ExtensionManifestInvalid,
        ExtensionHookOutcomeMetric::ManifestInvalid
    )]
    #[case::unavailable(
        BootstrapErrorKind::ExtensionUnavailable,
        ExtensionHookOutcomeMetric::Unavailable
    )]
    #[case::archive_unavailable(
        BootstrapErrorKind::ExtensionArchiveUnavailable,
        ExtensionHookOutcomeMetric::ArchiveUnavailable
    )]
    #[case::archive_digest(
        BootstrapErrorKind::ExtensionArchiveDigestMismatch,
        ExtensionHookOutcomeMetric::ArchiveDigestMismatch
    )]
    #[case::archive_invalid(
        BootstrapErrorKind::ExtensionArchiveInvalid,
        ExtensionHookOutcomeMetric::ArchiveInvalid
    )]
    #[case::install_failed(
        BootstrapErrorKind::ExtensionInstallFailed,
        ExtensionHookOutcomeMetric::InstallFailed
    )]
    #[case::other(BootstrapErrorKind::Other, ExtensionHookOutcomeMetric::OtherFailure)]
    fn each_kind_maps_to_its_label(
        #[case] kind: BootstrapErrorKind,
        #[case] expected: ExtensionHookOutcomeMetric,
    ) {
        let result = Err(BootstrapError::new(kind, eyre!("fixture")));
        assert_eq!(hook_outcome(&result), expected);
    }

    /// A hook that finished without error is `Installed`.
    #[test]
    fn success_maps_to_installed() {
        assert_eq!(hook_outcome(&Ok(())), ExtensionHookOutcomeMetric::Installed);
    }
}
