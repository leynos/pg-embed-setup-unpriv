//! Bounded metric types for prebuilt extension installation.
//!
//! Every type here is a closed label set: an enum, or a small label pair whose
//! values are enums. None carries a name, URL, path, digest, message, or any
//! other unbounded value, so a consumer forwarding these variants to its own
//! backend keeps the exported cardinality bounded by construction, the same
//! property [`PasswordReuseOutcomeMetric`](super::PasswordReuseOutcomeMetric)
//! gives the password-reuse count.
//!
//! Each type is `#[non_exhaustive]` so a later release can add an outcome
//! without breaking a consumer's `match`. The record sites and what each value
//! means at the event boundary are documented on the variants.

/// Terminal outcome of one post-setup extension hook.
///
/// Recorded exactly once per hook run that had extensions declared, by the
/// lifecycle in `cluster::extension_hook`. A hook whose bootstrap declares no
/// extensions records nothing at all. The success value is [`Self::Installed`];
/// every failure maps the [`BootstrapErrorKind`] that ended the hook, with
/// [`Self::OtherFailure`] for a non-extension kind such as a runtime check.
///
/// [`BootstrapErrorKind`]: crate::BootstrapErrorKind
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExtensionHookOutcomeMetric {
    /// Every declared extension was installed and the runtime check passed.
    Installed,
    /// `ExtensionConfigInvalid`: the `PG_EXTENSIONS*` declaration was
    /// incomplete or malformed.
    ConfigInvalid,
    /// `ExtensionManifestUnavailable`: the manifest path or URL could not be
    /// read.
    ManifestUnavailable,
    /// `ExtensionManifestDigestMismatch`: the manifest bytes did not hash to
    /// `PG_EXTENSIONS_MANIFEST_SHA256`.
    ManifestDigestMismatch,
    /// `ExtensionManifestInvalid`: the manifest was not valid schema-1 JSON.
    ManifestInvalid,
    /// `ExtensionUnavailable`: no artefact matched the name, running
    /// `PostgreSQL`, and compile target.
    Unavailable,
    /// `ExtensionArchiveUnavailable`: the archive could not be downloaded and
    /// no valid cached copy existed.
    ArchiveUnavailable,
    /// `ExtensionArchiveDigestMismatch`: the archive bytes did not hash to the
    /// manifest digest.
    ArchiveDigestMismatch,
    /// `ExtensionArchiveInvalid`: the archive held a forbidden entry or did
    /// not match the manifest file list.
    ArchiveInvalid,
    /// `ExtensionInstallFailed`: writing the extension files failed.
    InstallFailed,
    /// Any other failure that ended the hook, including one before
    /// installation such as a runtime preflight failure or an unavailable
    /// install lock.
    OtherFailure,
}

/// State of one extension archive cache entry, as classified on acquisition.
///
/// Recorded once per acquisition, after the entry has been inspected. The
/// label is captured while the per-digest cache lock is held, but delivered to
/// the recorder once the guard has dropped, so on a miss it arrives after the
/// cache cleanup attempt and, if reached, the replacement download; delivering
/// it under the lock would deadlock a recorder that re-enters acquisition for
/// the same key. Cache-directory and
/// lock failures are reported as errors only; they produce no value here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExtensionCacheStateMetric {
    /// No entry exists at the path, so the archive is downloaded.
    Missing,
    /// The entry exists and hashes to the manifest digest, so it is reused.
    Valid,
    /// The entry exists but its bytes hash to something else; it is replaced.
    Corrupt,
    /// The entry exists but cannot be read or is not a regular file; it is
    /// replaced.
    Unreadable,
}

/// Why one bounded HTTP GET for an extension document ended.
///
/// Recorded once per GET, whichever way it ended. [`Self::Completed`] is the
/// body copy finishing, not the document being accepted: size and digest
/// checks run afterwards and are reflected by the archive or manifest
/// outcome, not here. The archive path delivers the count after releasing the
/// cache lock, so it can arrive after those checks; the manifest path delivers
/// it immediately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExtensionDownloadOutcomeMetric {
    /// The bounded body copy finished. The outcome is captured before any size
    /// or digest check, so a document later refused for either still counts
    /// here.
    Completed,
    /// A non-retryable failure ended the download: a 4xx status other than
    /// 429, or a redirect to a URL the policy refuses.
    PermanentFailure,
    /// Every permitted attempt failed transiently: a connection failure, a
    /// 5xx response, or a 429 response.
    RetriesExhausted,
    /// No request was sent because the URL was refused or the HTTP client
    /// could not be built.
    NotSent,
    /// The response began but reading its body failed, as when the body is
    /// cut short of its advertised length.
    BodyReadFailed,
    /// The response body could not be written to the destination, as when the
    /// temporary filesystem is full or the writer reports a zero-byte write.
    /// The error text keeps the original `body read failed` wording for
    /// compatibility; this label, not the text, distinguishes the side.
    BodyWriteFailed,
}

/// Which extension document one download fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExtensionDownloadTargetMetric {
    /// The schema-1 manifest document.
    Manifest,
    /// A prebuilt extension archive.
    Archive,
}

/// One bounded HTTP GET and its retry count.
///
/// `attempts` is `0..=HTTP_ATTEMPTS` from `extensions::http`: zero when no
/// request was sent, otherwise the number of attempts actually made, which is
/// at most the retry limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ExtensionDownloadMetric {
    outcome: ExtensionDownloadOutcomeMetric,
    target: ExtensionDownloadTargetMetric,
    attempts: u8,
}

impl ExtensionDownloadMetric {
    /// Builds one download outcome.
    ///
    /// # Examples
    ///
    /// ```
    /// use pg_embedded_setup_unpriv::observability::{
    ///     ExtensionDownloadMetric,
    ///     ExtensionDownloadOutcomeMetric,
    ///     ExtensionDownloadTargetMetric,
    /// };
    ///
    /// let metric = ExtensionDownloadMetric::new(
    ///     ExtensionDownloadOutcomeMetric::Completed,
    ///     ExtensionDownloadTargetMetric::Archive,
    ///     1,
    /// );
    /// assert_eq!(metric.outcome(), ExtensionDownloadOutcomeMetric::Completed);
    /// assert_eq!(metric.target(), ExtensionDownloadTargetMetric::Archive);
    /// assert_eq!(metric.attempts(), 1);
    /// ```
    #[must_use]
    pub const fn new(
        outcome: ExtensionDownloadOutcomeMetric,
        target: ExtensionDownloadTargetMetric,
        attempts: u8,
    ) -> Self {
        Self {
            outcome,
            target,
            attempts,
        }
    }

    /// Returns why the GET ended.
    #[must_use]
    pub const fn outcome(&self) -> ExtensionDownloadOutcomeMetric { self.outcome }

    /// Returns which document the GET fetched.
    #[must_use]
    pub const fn target(&self) -> ExtensionDownloadTargetMetric { self.target }

    /// Returns the number of attempts made, zero when no request was sent.
    #[must_use]
    pub const fn attempts(&self) -> u8 { self.attempts }
}

/// Outcome of validating one extension archive before its files are written.
///
/// Recorded exactly once per archive: the first refusal that ended validation,
/// or [`Self::Accepted`] when validation completed. A failure while writing
/// the validated files is reported as `ExtensionInstallFailed` and does not
/// record a second value here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExtensionArchiveOutcomeMetric {
    /// Every entry was allowed and the file set matched the manifest; the
    /// write pass follows.
    Accepted,
    /// An entry name failed `classify_entry_path`: it was absolute, held a
    /// `..` component, or named a prefix outside `lib/` and
    /// `share/extension/`.
    EntryPathRefused,
    /// The archive's regular-file set differed from the manifest `files`
    /// list.
    FileListMismatch,
    /// The bytes read for installation no longer matched the manifest size or
    /// digest.
    DigestMismatch,
    /// An `ExtensionArchiveInvalid` refusal with another cause: a malformed
    /// archive, a non-regular entry such as a symlink, a duplicate entry, or a
    /// decompressed-size cap.
    OtherRefusal,
}

/// What installing one file did.
///
/// Recorded once per written file, after the operation succeeded. A file that
/// fails to write records nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExtensionFileOutcomeMetric {
    /// The file was written to a temporary sibling and renamed into place.
    Written,
    /// An identical file was already at the destination; its bytes were kept
    /// and only its mode and ownership were repaired.
    Reused,
}
