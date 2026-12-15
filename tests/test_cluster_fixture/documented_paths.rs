//! Proves the user-facing documents teach the documented fixture path.
//!
//! The README, users' guide, migration guide and the two `rstest` companion
//! guides once imported the fixtures from the hidden `test_support` module.
//! These checks read the published text at compile time, so a later edit
//! cannot silently restore the internal path. They read no database, so no
//! cluster starts.

use color_eyre::eyre::{Result, ensure};

/// Documents that should name only the documented path.
const DOCUMENTS_USING_ONLY_THE_DOCUMENTED_PATH: &[(&str, &str)] = &[
    ("README.md", include_str!("../../README.md")),
    (
        "docs/users-guide.md",
        include_str!("../../docs/users-guide.md"),
    ),
    (
        "docs/rust-testing-with-rstest-fixtures.md",
        include_str!("../../docs/rust-testing-with-rstest-fixtures.md"),
    ),
    (
        "docs/rstest-bdd-users-guide.md",
        include_str!("../../docs/rstest-bdd-users-guide.md"),
    ),
];

/// The migration guide shows both paths, so a reader can see the old one work.
const MIGRATION_GUIDE: &str = include_str!("../../docs/v0-9-0-migration-guide.md");

/// The documented fixture import.
const DOCUMENTED: &str = "fixtures::test_cluster";

/// The internal fixture import the migration guide keeps as the "before" form.
const INTERNAL: &str = "test_support::test_cluster";

/// Every `use` line that reaches a fixture or shared-cluster helper through the
/// internal `test_support` module, whether named directly or in a nested group
/// such as `test_support::{test_cluster}` or `test_support::{shared_cluster}`.
///
/// A plain substring test for `test_support::test_cluster` would miss the
/// nested form, so the negative check below matches these markers.
const INTERNAL_IMPORT_MARKERS: &[&str] = &[
    "test_support::test_cluster",
    "test_support::shared_test_cluster",
    "test_support::shared_test_cluster_handle",
    "test_support::shared_cluster",
    "test_support::shared_cluster_handle",
    "{test_cluster}",
    "{shared_cluster}",
    "{shared_test_cluster}",
];

/// Returns the first internal-import marker `text` contains, if any.
fn internal_import_in(text: &str) -> Option<&'static str> {
    INTERNAL_IMPORT_MARKERS
        .iter()
        .copied()
        .find(|marker| text.contains(marker))
}

#[test]
fn the_guides_teach_the_documented_fixture_path() -> Result<()> {
    for (path, text) in DOCUMENTS_USING_ONLY_THE_DOCUMENTED_PATH {
        ensure!(
            text.lines()
                .any(|line| { line.trim_start().starts_with("use ") && line.contains(DOCUMENTED) }),
            "{path} should import the fixture on a `use` line as {DOCUMENTED}",
        );
        if let Some(marker) = internal_import_in(text) {
            return Err(color_eyre::eyre::eyre!(
                "{path} still teaches the internal path via `{marker}`",
            ));
        }
    }
    Ok(())
}

/// The migration guide documents the move rather than erasing the old path.
#[test]
fn the_migration_guide_shows_both_paths() -> Result<()> {
    ensure!(
        MIGRATION_GUIDE.contains(DOCUMENTED),
        "the migration guide should teach {DOCUMENTED}",
    );
    ensure!(
        MIGRATION_GUIDE.contains(INTERNAL),
        "the migration guide should keep {INTERNAL} as the working old path",
    );
    Ok(())
}

/// The crate root re-exports `BootstrapResult` without `#[doc(hidden)]`.
///
/// `#[doc(hidden)]` changes only what rustdoc renders, never name resolution,
/// so no compile-time test can tell a hidden re-export from a visible one. The
/// contract is therefore checked at the source, as the repository's other
/// source-contract tests do: the root `pub use error::{…}` block names
/// `BootstrapResult`, and no `#[doc(hidden)]` attribute sits on it. Restoring
/// the hidden attribute — which made the guide examples' return type vanish
/// from docs.rs — turns this test red.
#[test]
fn bootstrap_result_is_a_documented_root_export() -> Result<()> {
    const LIB_RS: &str = include_str!("../../src/lib.rs");
    let (before_block, from_block) = LIB_RS
        .split_once("pub use error::")
        .ok_or_else(|| color_eyre::eyre::eyre!("src/lib.rs has no `pub use error::` block"))?;
    // `split_once` leaves every earlier `pub use error::` possible only if the
    // first match lacks `BootstrapResult`; there is exactly one such block, and
    // the assertion below confirms it carries the alias.
    ensure!(
        !before_block.trim_end().ends_with("#[doc(hidden)]"),
        "the root `BootstrapResult` re-export must not be `#[doc(hidden)]`",
    );
    let (block, _) = from_block
        .split_once('}')
        .ok_or_else(|| color_eyre::eyre::eyre!("the `pub use error::` block is unterminated"))?;
    ensure!(
        block.contains("BootstrapResult"),
        "the root `pub use error::` block should re-export `BootstrapResult`",
    );
    Ok(())
}
