//! A thread-scoped capture of extension metrics for tests.
//!
//! The installed recorder is process-wide, so it keeps only counts recorded
//! on the thread that installed it, and only the extension variants. That
//! leaves the password and orphan-watcher counts to their own tests, which
//! install their own collectors, and it ignores work a test may run on a
//! helper thread. Every test using this fixture carries
//! `#[serial(metrics_recorder)]`, because two tests installing a recorder at
//! once would otherwise collect each other's counts.

use std::{
    sync::{Arc, Mutex, PoisonError},
    thread::ThreadId,
};

use rstest::fixture;

use crate::observability::{
    ExtensionArchiveOutcomeMetric,
    ExtensionCacheStateMetric,
    ExtensionDownloadMetric,
    ExtensionFileOutcomeMetric,
    ExtensionHookOutcomeMetric,
    Metric,
    MetricsRecorder,
    MetricsRecorderGuard,
    install_metrics_recorder,
};

/// Keeps the extension metrics recorded on the installing thread.
struct ThreadScoped {
    thread: ThreadId,
    seen: Arc<Mutex<Vec<Metric>>>,
}

impl MetricsRecorder for ThreadScoped {
    fn record(&self, metric: Metric) {
        if std::thread::current().id() == self.thread && is_extension(&metric) {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(metric);
        }
    }
}

/// Whether `metric` is one of the extension-install counts.
const fn is_extension(metric: &Metric) -> bool {
    matches!(
        metric,
        Metric::ExtensionHook(_)
            | Metric::ExtensionCache(_)
            | Metric::ExtensionDownload(_)
            | Metric::ExtensionArchive(_)
            | Metric::ExtensionFile(_)
    )
}

/// One test's installed recorder and everything it kept.
pub(crate) struct MetricsCapture {
    seen: Arc<Mutex<Vec<Metric>>>,
    guard: Option<MetricsRecorderGuard>,
}

impl MetricsCapture {
    /// Uninstalls the recorder and returns everything it kept.
    pub(crate) fn drain(mut self) -> Vec<Metric> {
        drop(self.guard.take());
        std::mem::take(&mut *self.seen.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Installs a [`MetricsCapture`] for the calling thread.
#[fixture]
pub(crate) fn metrics_capture() -> MetricsCapture {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::new(ThreadScoped {
        thread: std::thread::current().id(),
        seen: Arc::clone(&seen),
    });
    let guard = install_metrics_recorder(recorder as Arc<dyn MetricsRecorder>);
    MetricsCapture {
        seen,
        guard: Some(guard),
    }
}

/// Keeps only cache-state labels.
pub(crate) fn cache_states(metrics: &[Metric]) -> Vec<ExtensionCacheStateMetric> {
    metrics
        .iter()
        .filter_map(|metric| match metric {
            Metric::ExtensionCache(state) => Some(*state),
            _ => None,
        })
        .collect()
}

/// Keeps only download counts.
pub(crate) fn download_metrics(metrics: &[Metric]) -> Vec<ExtensionDownloadMetric> {
    metrics
        .iter()
        .filter_map(|metric| match metric {
            Metric::ExtensionDownload(download) => Some(*download),
            _ => None,
        })
        .collect()
}

/// Keeps only archive-validation outcomes.
pub(crate) fn archive_outcomes(metrics: &[Metric]) -> Vec<ExtensionArchiveOutcomeMetric> {
    metrics
        .iter()
        .filter_map(|metric| match metric {
            Metric::ExtensionArchive(outcome) => Some(*outcome),
            _ => None,
        })
        .collect()
}

/// Keeps only per-file outcomes.
pub(crate) fn file_outcomes(metrics: &[Metric]) -> Vec<ExtensionFileOutcomeMetric> {
    metrics
        .iter()
        .filter_map(|metric| match metric {
            Metric::ExtensionFile(outcome) => Some(*outcome),
            _ => None,
        })
        .collect()
}

/// Keeps only hook terminal outcomes.
pub(crate) fn hook_outcomes(metrics: &[Metric]) -> Vec<ExtensionHookOutcomeMetric> {
    metrics
        .iter()
        .filter_map(|metric| match metric {
            Metric::ExtensionHook(outcome) => Some(*outcome),
            _ => None,
        })
        .collect()
}
