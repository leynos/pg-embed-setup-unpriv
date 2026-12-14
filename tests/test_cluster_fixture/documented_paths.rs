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

#[test]
fn the_guides_teach_the_documented_fixture_path() -> Result<()> {
    for (path, text) in DOCUMENTS_USING_ONLY_THE_DOCUMENTED_PATH {
        ensure!(
            text.contains(DOCUMENTED),
            "{path} should import the fixture as {DOCUMENTED}",
        );
        ensure!(
            !text.contains(INTERNAL),
            "{path} still teaches the internal {INTERNAL} path",
        );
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
