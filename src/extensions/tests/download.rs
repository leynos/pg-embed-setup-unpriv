//! Download outcomes recorded by the bounded GET, case by case.
//!
//! Each case drives a real loopback server, so the recorded attempt count is
//! the one the retry loop actually made rather than one the test predicts
//! from a constant. The tests are fallible because `#[serial]` hides them from
//! `no_expect_outside_tests`, which cannot see through an attribute macro.

use color_eyre::eyre::{Result, ensure, eyre};
use proptest::prelude::*;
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
    ensure!(
        err.to_string().contains("body read failed"),
        "the original read-failure message is kept: {err}"
    );
    let seen = download_metrics(&capture.drain());
    let expected = archive_download(ExtensionDownloadOutcomeMetric::BodyReadFailed, 1);
    ensure!(
        seen == vec![expected],
        "expected {expected:?}, got {seen:?}"
    );
    Ok(())
}

/// How the test writer refuses the body.
#[derive(Debug, Clone, Copy)]
enum WriterFailure {
    /// Every write returns an error.
    Error,
    /// Every write claims zero bytes were written.
    Zero,
}

/// A writer that fails in the way its variant names.
struct FailingWriter(WriterFailure);

impl std::io::Write for FailingWriter {
    fn write(&mut self, _buffer: &[u8]) -> std::io::Result<usize> {
        match self.0 {
            WriterFailure::Error => Err(std::io::Error::other("destination full")),
            WriterFailure::Zero => Ok(0),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

/// A destination that cannot be written records the write failure, while the
/// error text keeps the original body-read wording.
#[rstest]
#[serial(metrics_recorder)]
#[case::error(WriterFailure::Error)]
#[case::zero(WriterFailure::Zero)]
fn a_failing_writer_records_body_write_failed(
    #[from(metrics_capture)] capture: MetricsCapture,
    #[case] kind: WriterFailure,
) -> Result<()> {
    let bytes = fixture_archive()?;
    let cap = u64::try_from(bytes.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let url = serve_once(bytes)?;
    let err = crate::extensions::http::http_get(
        &url,
        ExtensionDownloadTargetMetric::Archive,
        cap,
        &mut FailingWriter(kind),
    )
    .err()
    .ok_or_else(|| eyre!("the writer must fail"))?;
    ensure!(
        err.to_string().contains("body read failed"),
        "the original read-failure message is kept: {err}"
    );
    let seen = download_metrics(&capture.drain());
    let expected = archive_download(ExtensionDownloadOutcomeMetric::BodyWriteFailed, 1);
    ensure!(
        seen == vec![expected],
        "expected {expected:?}, got {seen:?}"
    );
    Ok(())
}

/// One status a retry-sequence property server can return.
#[derive(Debug, Clone, Copy)]
enum RetryStatus {
    Success,
    Transient503,
    Transient429,
    Permanent404,
}

impl RetryStatus {
    /// Maps a generated byte to a status.
    const fn from_byte(byte: u8) -> Self {
        match byte & 3 {
            0 => Self::Success,
            1 => Self::Transient503,
            2 => Self::Transient429,
            _ => Self::Permanent404,
        }
    }

    /// The status line for a non-success response.
    const fn status_line(self) -> &'static str {
        match self {
            Self::Success => "200 OK",
            Self::Transient503 => "503 Service Unavailable",
            Self::Transient429 => "429 Too Many Requests",
            Self::Permanent404 => "404 Not Found",
        }
    }

    /// Whether the GET succeeds on this response.
    const fn is_success(self) -> bool { matches!(self, Self::Success) }
}

/// The expected metric outcome, attempt count and success for a sequence.
fn expected_outcome(statuses: &[RetryStatus]) -> (ExtensionDownloadOutcomeMetric, u8, bool) {
    for (index, status) in statuses.iter().enumerate() {
        let attempts = match index {
            0 => 1,
            1 => 2,
            _ => 3,
        };
        match status {
            RetryStatus::Success => {
                return (ExtensionDownloadOutcomeMetric::Completed, attempts, true);
            }
            RetryStatus::Permanent404 => {
                return (
                    ExtensionDownloadOutcomeMetric::PermanentFailure,
                    attempts,
                    false,
                );
            }
            RetryStatus::Transient503 | RetryStatus::Transient429 => {}
        }
    }
    (ExtensionDownloadOutcomeMetric::RetriesExhausted, 3, false)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 12, ..ProptestConfig::default() })]

    /// The recorded attempts follow the first terminal response, and an
    /// all-transient sequence exhausts the retry limit.
    #[test]
    #[serial(metrics_recorder)]
    fn recorded_attempts_follow_the_retry_sequence(
        status_bytes in proptest::collection::vec(0_u8..4, 1..=3),
    ) {
        let capture = metrics_capture();
        let statuses: Vec<RetryStatus> =
            status_bytes.into_iter().map(RetryStatus::from_byte).collect();
        let archive = fixture_archive().expect("fixture");
        let responses = statuses
            .iter()
            .map(|status| {
                if status.is_success() {
                    CannedResponse::ok(archive.clone())
                } else {
                    CannedResponse::status(status.status_line())
                }
            })
            .collect();
        let url = serve_sequence(responses).expect("server");
        let case = cache_case(&url).expect("fixture");
        let result = acquire(&case.cache, &case.artifact);
        let (outcome, attempts, succeeds) = expected_outcome(&statuses);
        prop_assert_eq!(result.is_ok(), succeeds);
        prop_assert_eq!(
            download_metrics(&capture.drain()),
            vec![archive_download(outcome, attempts)],
            "statuses {:?}",
            statuses
        );
    }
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
