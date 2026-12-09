//! Download outcomes recorded by the bounded GET, case by case.
//!
//! Each case drives a real loopback server, so the recorded attempt count is
//! the one the retry loop actually made rather than one the test predicts
//! from a constant.

use rstest::rstest;
use serial_test::serial;

use super::{
    acquire::cache_case,
    fixture::{CannedResponse, fixture_archive, serve_once, serve_sequence},
    metrics_capture::{MetricsCapture, download_metrics, metrics_capture},
};
use crate::{
    error::BootstrapErrorKind,
    extensions::{archive::acquire, manifest::fetch::fetch_url},
    observability::{
        ExtensionDownloadMetric,
        ExtensionDownloadOutcomeMetric,
        ExtensionDownloadTargetMetric,
    },
};

/// The expected metric for an archive download.
const fn archive_download(
    outcome: ExtensionDownloadOutcomeMetric,
    attempts: u8,
) -> ExtensionDownloadMetric {
    ExtensionDownloadMetric::new(outcome, ExtensionDownloadTargetMetric::Archive, attempts)
}

/// A successful download records `Completed` with one attempt.
#[rstest]
#[serial(metrics_recorder)]
fn a_completed_archive_download_records_one_attempt(
    #[from(metrics_capture)] capture: MetricsCapture,
) {
    let bytes = fixture_archive().expect("fixture");
    let url = serve_once(bytes).expect("server");
    let case = cache_case(&url).expect("fixture");
    acquire(&case.cache, &case.artifact).expect("download");
    assert_eq!(
        download_metrics(&capture.drain()),
        vec![archive_download(
            ExtensionDownloadOutcomeMetric::Completed,
            1
        )]
    );
}

/// A transient status is retried, and the success records both attempts.
#[rstest]
#[serial(metrics_recorder)]
#[case::service_unavailable("503 Service Unavailable")]
#[case::too_many_requests("429 Too Many Requests")]
fn a_retried_download_records_completed_with_two_attempts(
    #[from(metrics_capture)] capture: MetricsCapture,
    #[case] status: &'static str,
) {
    let bytes = fixture_archive().expect("fixture");
    let url = serve_sequence(vec![
        CannedResponse::status(status),
        CannedResponse::ok(bytes),
    ])
    .expect("server");
    let case = cache_case(&url).expect("fixture");
    acquire(&case.cache, &case.artifact).expect("downloaded on retry");
    assert_eq!(
        download_metrics(&capture.drain()),
        vec![archive_download(
            ExtensionDownloadOutcomeMetric::Completed,
            2
        )]
    );
}

/// The two ways a download can end without a body to read.
#[derive(Debug, Clone, Copy)]
enum FailedDownload {
    /// Every permitted attempt returned a transient status.
    RetriesExhausted,
    /// A client error ended the download without a retry.
    Permanent,
}

impl FailedDownload {
    /// Status the server returns for this case.
    const fn status(self) -> &'static str {
        match self {
            Self::RetriesExhausted => "503 Service Unavailable",
            Self::Permanent => "404 Not Found",
        }
    }

    /// Responses to queue, equal to the attempts the client makes.
    const fn attempts(self) -> u8 {
        match self {
            Self::RetriesExhausted => 3,
            Self::Permanent => 1,
        }
    }

    /// The outcome the metric records.
    const fn outcome(self) -> ExtensionDownloadOutcomeMetric {
        match self {
            Self::RetriesExhausted => ExtensionDownloadOutcomeMetric::RetriesExhausted,
            Self::Permanent => ExtensionDownloadOutcomeMetric::PermanentFailure,
        }
    }
}

/// A failed download records whether retries were exhausted or the failure
/// was permanent, with the attempts it made.
#[rstest]
#[serial(metrics_recorder)]
#[case::retries_exhausted(FailedDownload::RetriesExhausted)]
#[case::permanent(FailedDownload::Permanent)]
fn a_failed_download_records_its_attempts(
    #[from(metrics_capture)] capture: MetricsCapture,
    #[case] failure: FailedDownload,
) {
    let url = serve_sequence(CannedResponse::repeat_status(
        failure.status(),
        usize::from(failure.attempts()),
    ))
    .expect("server");
    let case = cache_case(&url).expect("fixture");
    let err = acquire(&case.cache, &case.artifact).expect_err("download must fail");
    assert_eq!(err.kind(), BootstrapErrorKind::ExtensionArchiveUnavailable);
    assert_eq!(
        download_metrics(&capture.drain()),
        vec![archive_download(failure.outcome(), failure.attempts())]
    );
}

/// A refused URL sends nothing, so it records zero attempts.
#[rstest]
#[serial(metrics_recorder)]
fn a_refused_url_records_not_sent(#[from(metrics_capture)] capture: MetricsCapture) {
    let case = cache_case("http://example.invalid/fixture.tar.gz").expect("fixture");
    let err = acquire(&case.cache, &case.artifact).expect_err("plain http is refused");
    assert_eq!(err.kind(), BootstrapErrorKind::ExtensionArchiveUnavailable);
    assert_eq!(
        download_metrics(&capture.drain()),
        vec![archive_download(ExtensionDownloadOutcomeMetric::NotSent, 0)]
    );
}

/// A body cut short of its advertised length records the read failure.
#[rstest]
#[serial(metrics_recorder)]
fn a_truncated_body_records_body_read_failed(#[from(metrics_capture)] capture: MetricsCapture) {
    let bytes = fixture_archive().expect("fixture");
    let advertised = bytes.len() as u64 + 4096;
    let url = serve_sequence(vec![CannedResponse::truncated(bytes, advertised)]).expect("server");
    let case = cache_case(&url).expect("fixture");
    let err = acquire(&case.cache, &case.artifact).expect_err("body is short");
    assert_eq!(err.kind(), BootstrapErrorKind::ExtensionArchiveUnavailable);
    assert_eq!(
        download_metrics(&capture.drain()),
        vec![archive_download(
            ExtensionDownloadOutcomeMetric::BodyReadFailed,
            1
        )]
    );
}

/// A manifest fetched over HTTP records the manifest target, not the archive
/// target, so a consumer can separate the two kinds of request.
#[rstest]
#[serial(metrics_recorder)]
fn a_manifest_fetch_records_the_manifest_target(#[from(metrics_capture)] capture: MetricsCapture) {
    let url = serve_once(br#"{"schema_version":1}"#.to_vec()).expect("server");
    let bytes = fetch_url(&url).expect("fetched");
    assert!(!bytes.is_empty(), "the manifest body is returned");
    assert_eq!(
        download_metrics(&capture.drain()),
        vec![ExtensionDownloadMetric::new(
            ExtensionDownloadOutcomeMetric::Completed,
            ExtensionDownloadTargetMetric::Manifest,
            1,
        )]
    );
}
