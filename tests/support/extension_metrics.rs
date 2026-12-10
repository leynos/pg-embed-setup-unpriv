//! Metric capture and label filters for the extension-install scenarios.
//!
//! The integration test binary is its own crate, so it cannot reuse the
//! library's test-only capture fixture; this is the same idea against the
//! public surface. Scenarios in the binary are serialized on one key, because
//! the recorder is process-wide.

use std::sync::{Arc, Mutex, PoisonError};

use pg_embedded_setup_unpriv::observability::{
    ExtensionCacheStateMetric,
    ExtensionDownloadMetric,
    ExtensionFileOutcomeMetric,
    Metric,
    MetricsRecorder,
    MetricsRecorderGuard,
    install_metrics_recorder,
};

/// A recorder installed for one scenario, restored when this value drops.
pub struct ScenarioMetrics {
    collector: Arc<Collected>,
    _guard: MetricsRecorderGuard,
}

impl ScenarioMetrics {
    /// Installs a recorder that keeps every metric it is given.
    #[must_use]
    pub fn install() -> Self {
        let collector = Arc::new(Collected::default());
        let guard = install_metrics_recorder(Arc::clone(&collector) as Arc<dyn MetricsRecorder>);
        Self {
            collector,
            _guard: guard,
        }
    }

    /// Returns everything recorded since the previous take.
    #[must_use]
    pub fn take(&self) -> Vec<Metric> { self.collector.take() }
}

/// A recorder that keeps every metric it is given.
#[derive(Default)]
struct Collected(Mutex<Vec<Metric>>);

impl Collected {
    fn take(&self) -> Vec<Metric> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl MetricsRecorder for Collected {
    fn record(&self, metric: Metric) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(metric);
    }
}

/// Keeps only cache-state labels.
pub fn cache_states(metrics: &[Metric]) -> Vec<ExtensionCacheStateMetric> {
    metrics
        .iter()
        .filter_map(|metric| match metric {
            Metric::ExtensionCache(state) => Some(*state),
            _ => None,
        })
        .collect()
}

/// Keeps only download counts.
pub fn download_metrics(metrics: &[Metric]) -> Vec<ExtensionDownloadMetric> {
    metrics
        .iter()
        .filter_map(|metric| match metric {
            Metric::ExtensionDownload(download) => Some(*download),
            _ => None,
        })
        .collect()
}

/// Keeps only per-file outcomes.
pub fn file_outcomes(metrics: &[Metric]) -> Vec<ExtensionFileOutcomeMetric> {
    metrics
        .iter()
        .filter_map(|metric| match metric {
            Metric::ExtensionFile(outcome) => Some(*outcome),
            _ => None,
        })
        .collect()
}
