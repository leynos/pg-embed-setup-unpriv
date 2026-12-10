//! Metric outcomes recorded by archive validation and file installation.

use color_eyre::eyre::{Result, ensure};
use rstest::rstest;
use serial_test::serial;

use super::{
    fixture::{Entry, write_file},
    install::{Prepared, fixture_entries, install, prepared},
    metrics_capture::{MetricsCapture, archive_outcomes, file_outcomes, metrics_capture},
};
use crate::observability::{ExtensionArchiveOutcomeMetric, ExtensionFileOutcomeMetric};

/// One archive-validation case and what it is expected to record.
#[derive(Debug, Clone, Copy)]
enum ArchiveCase {
    Accepted,
    EntryPathRefused,
    FileListMismatchExtra,
    FileListMismatchMissing,
    OtherRefusalSymlink,
    DigestMismatch,
}

/// Stages the archive `case` names beside a fresh tree.
fn prepare_case(case: ArchiveCase) -> Result<Prepared> {
    let mut entries = fixture_entries();
    match case {
        ArchiveCase::Accepted => return prepared(&entries),
        ArchiveCase::EntryPathRefused => entries.push(Entry::File("lib/../bin/psql", b"x")),
        ArchiveCase::FileListMismatchExtra => entries.push(Entry::File("lib/extra.so", b"x")),
        ArchiveCase::FileListMismatchMissing => {
            let _removed = entries.pop();
        }
        ArchiveCase::OtherRefusalSymlink => {
            entries.push(Entry::Symlink("lib/link.so", "fixture.so"));
        }
        ArchiveCase::DigestMismatch => {
            let prepared = prepared(&entries)?;
            std::fs::write(&prepared.archive, b"swapped after verification")?;
            return Ok(prepared);
        }
    }
    prepared(&entries)
}

/// The archive metric records the first refusal, or `Accepted` once the
/// archive validates in full.
#[rstest]
#[serial(metrics_recorder)]
#[case::accepted(ArchiveCase::Accepted, None)]
#[case::entry_path(
    ArchiveCase::EntryPathRefused,
    Some(ExtensionArchiveOutcomeMetric::EntryPathRefused)
)]
#[case::extra_file(
    ArchiveCase::FileListMismatchExtra,
    Some(ExtensionArchiveOutcomeMetric::FileListMismatch)
)]
#[case::missing_file(
    ArchiveCase::FileListMismatchMissing,
    Some(ExtensionArchiveOutcomeMetric::FileListMismatch)
)]
#[case::symlink(
    ArchiveCase::OtherRefusalSymlink,
    Some(ExtensionArchiveOutcomeMetric::OtherRefusal)
)]
#[case::digest(
    ArchiveCase::DigestMismatch,
    Some(ExtensionArchiveOutcomeMetric::DigestMismatch)
)]
fn install_archive_records_one_validation_outcome(
    #[from(metrics_capture)] capture: MetricsCapture,
    #[case] case: ArchiveCase,
    #[case] expected: Option<ExtensionArchiveOutcomeMetric>,
) -> Result<()> {
    let prepared = prepare_case(case)?;
    let result = install(&prepared);
    let outcomes = archive_outcomes(&capture.drain());
    if let Some(want) = expected {
        ensure!(result.is_err(), "a refused archive must fail");
        ensure!(
            outcomes == vec![want],
            "exactly one refusal is recorded, got {outcomes:?}"
        );
    } else {
        result?;
        ensure!(
            outcomes == vec![ExtensionArchiveOutcomeMetric::Accepted],
            "the accepted archive records Accepted, got {outcomes:?}"
        );
    }
    Ok(())
}

/// A first install records one written outcome per fixture file.
#[rstest]
#[serial(metrics_recorder)]
fn a_first_install_records_one_written_outcome_per_file(
    #[from(metrics_capture)] capture: MetricsCapture,
) -> Result<()> {
    let prepared = prepared(&fixture_entries())?;
    install(&prepared)?;
    let outcomes = file_outcomes(&capture.drain());
    ensure!(
        outcomes == vec![ExtensionFileOutcomeMetric::Written; 3],
        "expected three written outcomes, got {outcomes:?}"
    );
    Ok(())
}

/// A changed file is written and the unchanged files are reused, so the file
/// metric distinguishes the two outcomes within one install.
#[rstest]
#[serial(metrics_recorder)]
fn a_changed_file_is_written_and_identical_files_are_reused(
    #[from(metrics_capture)] capture: MetricsCapture,
) -> Result<()> {
    let prepared = prepared(&fixture_entries())?;
    install(&prepared)?;
    let first = file_outcomes(&capture.drain());
    ensure!(
        first == vec![ExtensionFileOutcomeMetric::Written; 3],
        "the first install writes every file, got {first:?}"
    );
    write_file(&prepared.install_dir, "lib/fixture.so", b"old contents")?;
    let second = metrics_capture();
    install(&prepared)?;
    let outcomes = file_outcomes(&second.drain());
    ensure!(
        outcomes
            == vec![
                ExtensionFileOutcomeMetric::Written,
                ExtensionFileOutcomeMetric::Reused,
                ExtensionFileOutcomeMetric::Reused
            ],
        "expected one written and two reused files, got {outcomes:?}"
    );
    Ok(())
}
