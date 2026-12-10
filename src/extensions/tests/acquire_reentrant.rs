//! A recorder that re-enters acquisition must not deadlock on the cache lock.

use std::{
    sync::{
        Arc,
        Mutex,
        PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    thread::ThreadId,
};

use camino::Utf8PathBuf;
use color_eyre::eyre::{Result, ensure, eyre};
use rstest::rstest;
use serial_test::serial;

use super::{
    acquire::cache_case,
    fixture::{fixture_archive, serve_once},
};
use crate::{
    error::BootstrapResult,
    extensions::{
        ArchiveOrigin,
        ManifestArtifact,
        archive::{AcquiredArchive, acquire},
    },
    observability::{Metric, MetricsRecorder, install_metrics_recorder},
};

/// A recorder that re-enters acquisition once, triggered by a download metric.
struct ReentrantAcquire {
    thread: ThreadId,
    cache: Utf8PathBuf,
    artifact: ManifestArtifact,
    calls: AtomicUsize,
    inner: Mutex<Option<BootstrapResult<AcquiredArchive>>>,
}

impl MetricsRecorder for ReentrantAcquire {
    fn record(&self, metric: Metric) {
        if std::thread::current().id() != self.thread {
            return;
        }
        if !matches!(metric, Metric::ExtensionDownload(_)) {
            return;
        }
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            let result = acquire(&self.cache, &self.artifact);
            *self.inner.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        }
    }
}

/// A recorder that re-enters acquisition from a download metric must not
/// deadlock on the cache lock held by the outer acquisition.
#[rstest]
#[serial(metrics_recorder)]
fn a_reentrant_recorder_does_not_deadlock_on_a_download_metric() -> Result<()> {
    let bytes = fixture_archive()?;
    let url = serve_once(bytes)?;
    let case = cache_case(&url)?;
    let recorder = Arc::new(ReentrantAcquire {
        thread: std::thread::current().id(),
        cache: case.cache.clone(),
        artifact: case.artifact.clone(),
        calls: AtomicUsize::new(0),
        inner: Mutex::new(None),
    });
    let guard = install_metrics_recorder(Arc::clone(&recorder) as Arc<dyn MetricsRecorder>);
    let acquired = acquire(&case.cache, &case.artifact);
    drop(guard);
    acquired?;
    let inner = recorder
        .inner
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .ok_or_else(|| eyre!("the recorder did not re-enter acquisition"))??;
    ensure!(
        inner.origin == ArchiveOrigin::Cached,
        "the inner acquisition sees the downloaded entry"
    );
    Ok(())
}
