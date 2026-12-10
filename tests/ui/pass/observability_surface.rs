//! Compile-time fixture for the metrics public surface.
//!
//! `tests/ui.rs` uses this as a non-Windows trybuild pass fixture and as a
//! directly included Windows smoke-compile module, so the `observability`
//! module's exports stay reachable from a consumer crate: `Metric`, every
//! bounded outcome type it carries, the `MetricsRecorder` trait,
//! `install_metrics_recorder` and the guard it returns.
//!
//! The unit tests exercise the same items from inside the crate, where a
//! `pub(crate)` path or a `#[doc(hidden)]` re-export would still compile. Only
//! a fixture outside the crate proves a consumer can implement the trait on
//! its own type, install it, and match on what it receives.

use std::sync::{Arc, Mutex, PoisonError};

use pg_embedded_setup_unpriv::observability::{
    ExtensionArchiveOutcomeMetric,
    ExtensionCacheStateMetric,
    ExtensionDownloadMetric,
    ExtensionDownloadOutcomeMetric,
    ExtensionDownloadTargetMetric,
    ExtensionFileOutcomeMetric,
    ExtensionHookOutcomeMetric,
    Metric,
    MetricsRecorder,
    MetricsRecorderGuard,
    OrphanWatcherOutcomeMetric,
    PasswordReuseOutcomeMetric,
    install_metrics_recorder,
};

/// A consumer's recorder: an ordinary `Send + Sync` type, not a crate one.
#[derive(Default)]
struct Collected(Mutex<Vec<Metric>>);

impl MetricsRecorder for Collected {
    fn record(&self, metric: Metric) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(metric);
    }
}

/// Names every password-reuse outcome.
///
/// The enum is `#[non_exhaustive]`, so a consumer's `match` must carry a
/// wildcard arm. The fixture spells out every variant a consumer can name
/// today and proves the required wildcard arm compiles.
fn describe_outcome(outcome: PasswordReuseOutcomeMetric) -> &'static str {
    match outcome {
        PasswordReuseOutcomeMetric::Reused => "reused",
        PasswordReuseOutcomeMetric::ExplicitPassword => "explicit",
        PasswordReuseOutcomeMetric::NoCluster => "no_cluster",
        PasswordReuseOutcomeMetric::ProbeFailed => "probe_failed",
        PasswordReuseOutcomeMetric::MissingFile => "missing_file",
        PasswordReuseOutcomeMetric::UnreadableFile => "unreadable_file",
        PasswordReuseOutcomeMetric::EmptyFile => "empty_file",
        // `#[non_exhaustive]`, so a consumer's match needs this arm and the
        // fixture has to prove the arm is accepted.
        _ => "unknown",
    }
}

/// Names every orphan-watcher outcome the way a consumer would, with the
/// wildcard arm the `#[non_exhaustive]` enum requires.
fn describe_watcher_outcome(outcome: OrphanWatcherOutcomeMetric) -> &'static str {
    match outcome {
        OrphanWatcherOutcomeMetric::Disabled => "disabled",
        OrphanWatcherOutcomeMetric::NotASlot => "not_a_slot",
        OrphanWatcherOutcomeMetric::SlotUnknown => "slot_unknown",
        OrphanWatcherOutcomeMetric::Spawned => "spawned",
        OrphanWatcherOutcomeMetric::SpawnFailed => "spawn_failed",
        OrphanWatcherOutcomeMetric::Released => "released",
        OrphanWatcherOutcomeMetric::ReleaseFailed => "release_failed",
        _ => "unknown",
    }
}

/// Names every extension-hook outcome a consumer can match, with the
/// wildcard arm the `#[non_exhaustive]` enum requires.
fn describe_hook_outcome(outcome: ExtensionHookOutcomeMetric) -> &'static str {
    match outcome {
        ExtensionHookOutcomeMetric::Installed => "installed",
        ExtensionHookOutcomeMetric::ConfigInvalid => "config_invalid",
        ExtensionHookOutcomeMetric::ManifestUnavailable => "manifest_unavailable",
        ExtensionHookOutcomeMetric::ManifestDigestMismatch => "manifest_digest_mismatch",
        ExtensionHookOutcomeMetric::ManifestInvalid => "manifest_invalid",
        ExtensionHookOutcomeMetric::Unavailable => "unavailable",
        ExtensionHookOutcomeMetric::ArchiveUnavailable => "archive_unavailable",
        ExtensionHookOutcomeMetric::ArchiveDigestMismatch => "archive_digest_mismatch",
        ExtensionHookOutcomeMetric::ArchiveInvalid => "archive_invalid",
        ExtensionHookOutcomeMetric::InstallFailed => "install_failed",
        ExtensionHookOutcomeMetric::OtherFailure => "other_failure",
        _ => "unknown",
    }
}

/// Names every cache-entry state a consumer can match.
fn describe_cache_state(state: ExtensionCacheStateMetric) -> &'static str {
    match state {
        ExtensionCacheStateMetric::Missing => "missing",
        ExtensionCacheStateMetric::Valid => "valid",
        ExtensionCacheStateMetric::Corrupt => "corrupt",
        ExtensionCacheStateMetric::Unreadable => "unreadable",
        _ => "unknown",
    }
}

/// Names every download outcome a consumer can match.
fn describe_download_outcome(outcome: ExtensionDownloadOutcomeMetric) -> &'static str {
    match outcome {
        ExtensionDownloadOutcomeMetric::Completed => "completed",
        ExtensionDownloadOutcomeMetric::PermanentFailure => "permanent_failure",
        ExtensionDownloadOutcomeMetric::RetriesExhausted => "retries_exhausted",
        ExtensionDownloadOutcomeMetric::NotSent => "not_sent",
        ExtensionDownloadOutcomeMetric::BodyReadFailed => "body_read_failed",
        ExtensionDownloadOutcomeMetric::BodyWriteFailed => "body_write_failed",
        _ => "unknown",
    }
}

/// Names every download target a consumer can match.
fn describe_download_target(target: ExtensionDownloadTargetMetric) -> &'static str {
    match target {
        ExtensionDownloadTargetMetric::Manifest => "manifest",
        ExtensionDownloadTargetMetric::Archive => "archive",
        _ => "unknown",
    }
}

/// Names every archive-validation outcome a consumer can match.
fn describe_archive_outcome(outcome: ExtensionArchiveOutcomeMetric) -> &'static str {
    match outcome {
        ExtensionArchiveOutcomeMetric::Accepted => "accepted",
        ExtensionArchiveOutcomeMetric::EntryPathRefused => "entry_path_refused",
        ExtensionArchiveOutcomeMetric::FileListMismatch => "file_list_mismatch",
        ExtensionArchiveOutcomeMetric::DigestMismatch => "digest_mismatch",
        ExtensionArchiveOutcomeMetric::OtherRefusal => "other_refusal",
        _ => "unknown",
    }
}

/// Names every per-file outcome a consumer can match.
fn describe_file_outcome(outcome: ExtensionFileOutcomeMetric) -> &'static str {
    match outcome {
        ExtensionFileOutcomeMetric::Written => "written",
        ExtensionFileOutcomeMetric::Reused => "reused",
        _ => "unknown",
    }
}

/// Destructures a `Metric` the way a consumer forwarding to its own backend
/// would.
fn describe_metric(metric: Metric) -> &'static str {
    match metric {
        Metric::PasswordReuse(outcome) => describe_outcome(outcome),
        Metric::OrphanWatcher(outcome) => describe_watcher_outcome(outcome),
        Metric::ExtensionHook(outcome) => describe_hook_outcome(outcome),
        Metric::ExtensionCache(state) => describe_cache_state(state),
        Metric::ExtensionDownload(download) => describe_download_outcome(download.outcome()),
        Metric::ExtensionArchive(outcome) => describe_archive_outcome(outcome),
        Metric::ExtensionFile(outcome) => describe_file_outcome(outcome),
        _ => "unknown",
    }
}

/// Exercises the public signatures without starting anything.
pub fn verify_surface() {
    let recorder = Arc::new(Collected::default());
    let guard: MetricsRecorderGuard =
        install_metrics_recorder(Arc::clone(&recorder) as Arc<dyn MetricsRecorder>);

    // A consumer can construct the metric it expects to receive and compare.
    let expected = Metric::PasswordReuse(PasswordReuseOutcomeMetric::Reused);
    recorder.record(expected);
    assert_eq!(describe_metric(expected), "reused");
    assert_eq!(
        describe_outcome(PasswordReuseOutcomeMetric::EmptyFile),
        "empty_file"
    );

    // A consumer can construct and match the orphan-watcher metric too.
    let watcher = Metric::OrphanWatcher(OrphanWatcherOutcomeMetric::Spawned);
    assert_eq!(describe_metric(watcher), "spawned");

    // Every extension metric is constructible from a consumer crate, and the
    // download metric's accessors expose its three labels.
    assert_eq!(
        describe_metric(Metric::ExtensionHook(ExtensionHookOutcomeMetric::Installed)),
        "installed"
    );
    assert_eq!(
        describe_metric(Metric::ExtensionCache(ExtensionCacheStateMetric::Valid)),
        "valid"
    );
    let download = ExtensionDownloadMetric::new(
        ExtensionDownloadOutcomeMetric::Completed,
        ExtensionDownloadTargetMetric::Archive,
        1,
    );
    assert_eq!(
        download.outcome(),
        ExtensionDownloadOutcomeMetric::Completed
    );
    assert_eq!(download.target(), ExtensionDownloadTargetMetric::Archive);
    assert_eq!(download.attempts(), 1);
    assert_eq!(
        describe_metric(Metric::ExtensionDownload(download)),
        "completed"
    );
    assert_eq!(
        describe_metric(Metric::ExtensionArchive(
            ExtensionArchiveOutcomeMetric::Accepted
        )),
        "accepted"
    );
    assert_eq!(
        describe_metric(Metric::ExtensionFile(ExtensionFileOutcomeMetric::Written)),
        "written"
    );
    assert_eq!(
        describe_download_target(ExtensionDownloadTargetMetric::Manifest),
        "manifest"
    );

    // The guard is `#[must_use]`, so it has to be named and dropped.
    drop(guard);

    let seen = recorder.0.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(seen.as_slice(), &[expected]);
}

#[cfg(not(windows))]
fn main() { verify_surface(); }
