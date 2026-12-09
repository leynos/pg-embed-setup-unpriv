//! Download outcomes recorded by the bounded GET, case by case.
//!
//! Each case drives a real loopback server, so the recorded attempt count is
//! the one the retry loop actually made rather than one the test predicts
//! from a constant. The tests are fallible because `#[serial]` hides them from
//! `no_expect_outside_tests`, which cannot see through an attribute macro.

use color_eyre::eyre::{Result, ensure, eyre};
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

/// A successful download records `Completed`, and a transient status adds an
/// attempt before the success.
#[rstest]
#[serial(metrics_recorder)]
#[case::completed(None, 1)]
#[case::service_unavailable(Some("503 Service Unavailable"), 2)]
#[case::too_many_requests(Some("429 Too Many Requests"), 2)]
fn a_download_records_completed_with_its_attempts(
    #[from(metrics_capture)] capture: MetricsCapture,
    #[case] transient: Option<&'static str>,
    #[case] attempts: u8,
) -> Result<()> {
    let bytes = fixture_archive()?;
    let url = match transient {
        Some(status) => serve_sequence(vec![
            CannedResponse::status(status),
            CannedResponse::ok(bytes),
        ])?,
        None => serve_once(bytes)?,
    };
    let case = cache_case(&url)?;
    acquire(&case.cache, &case.artifact)?;
    let seen = download_metrics(&capture.drain());
    let expected = archive_download(ExtensionDownloadOutcomeMetric::Completed, attempts);
    ensure!(
        seen == vec![expected],
        "expected {expected:?}, got {seen:?}"
    );
    Ok(())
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
) -> Result<()> {
    let url = serve_sequence(CannedResponse::repeat_status(
        failure.status(),
        usize::from(failure.attempts()),
    ))?;
    let case = cache_case(&url)?;
    let err = acquire(&case.cache, &case.artifact)
        .err()
        .ok_or_else(|| eyre!("download must fail"))?;
    ensure!(
        err.kind() == BootstrapErrorKind::ExtensionArchiveUnavailable,
        "unexpected error kind: {err:?}"
    );
    let seen = download_metrics(&capture.drain());
    let expected = archive_download(failure.outcome(), failure.attempts());
    ensure!(
        seen == vec![expected],
        "expected {expected:?}, got {seen:?}"
    );
    Ok(())
}

/// A refused URL sends nothing, so it records zero attempts.
#[rstest]
#[serial(metrics_recorder)]
fn a_refused_url_records_not_sent(#[from(metrics_capture)] capture: MetricsCapture) -> Result<()> {
    let case = cache_case("http://example.invalid/fixture.tar.gz")?;
    let err = acquire(&case.cache, &case.artifact)
        .err()
        .ok_or_else(|| eyre!("plain http must be refused"))?;
    ensure!(
        err.kind() == BootstrapErrorKind::ExtensionArchiveUnavailable,
        "unexpected error kind: {err:?}"
    );
    let seen = download_metrics(&capture.drain());
    let expected = archive_download(ExtensionDownloadOutcomeMetric::NotSent, 0);
    ensure!(
        seen == vec![expected],
        "expected {expected:?}, got {seen:?}"
    );
    Ok(())
}

/// A body cut short of its advertised length records the read failure.
#[rstest]
#[serial(metrics_recorder)]
fn a_truncated_body_records_body_read_failed(
    #[from(metrics_capture)] capture: MetricsCapture,
) -> Result<()> {
    let bytes = fixture_archive()?;
    let advertised = bytes.len() as u64 + 4096;
    let url = serve_sequence(vec![CannedResponse::truncated(bytes, advertised)])?;
    let case = cache_case(&url)?;
    let err = acquire(&case.cache, &case.artifact)
        .err()
        .ok_or_else(|| eyre!("body must be short"))?;
    ensure!(
        err.kind() == BootstrapErrorKind::ExtensionArchiveUnavailable,
        "unexpected error kind: {err:?}"
    );
    let seen = download_metrics(&capture.drain());
    let expected = archive_download(ExtensionDownloadOutcomeMetric::BodyReadFailed, 1);
    ensure!(
        seen == vec![expected],
        "expected {expected:?}, got {seen:?}"
    );
    Ok(())
}

/// A manifest fetched over HTTP records the manifest target, not the archive
/// target, so a consumer can separate the two kinds of request.
#[rstest]
#[serial(metrics_recorder)]
fn a_manifest_fetch_records_the_manifest_target(
    #[from(metrics_capture)] capture: MetricsCapture,
) -> Result<()> {
    let url = serve_once(br#"{"schema_version":1}"#.to_vec())?;
    let bytes = fetch_url(&url)?;
    ensure!(!bytes.is_empty(), "the manifest body is returned");
    let seen = download_metrics(&capture.drain());
    let expected = ExtensionDownloadMetric::new(
        ExtensionDownloadOutcomeMetric::Completed,
        ExtensionDownloadTargetMetric::Manifest,
        1,
    );
    ensure!(
        seen == vec![expected],
        "expected {expected:?}, got {seen:?}"
    );
    Ok(())
}
