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

/// Fixture and shared-cluster helper names that a document must reach through
/// `fixtures`, never through the internal `test_support` module.
const FIXTURE_NAMES: &[&str] = &[
    "test_cluster",
    "shared_test_cluster",
    "shared_test_cluster_handle",
    "shared_cluster",
    "shared_cluster_handle",
    "shared_cluster_handle_with",
];

/// Direct `test_support::<name>` paths, which are always internal.
const DIRECT_INTERNAL_MARKERS: &[&str] = &[
    "test_support::test_cluster",
    "test_support::shared_test_cluster",
    "test_support::shared_test_cluster_handle",
    "test_support::shared_cluster",
    "test_support::shared_cluster_handle",
    "test_support::shared_cluster_handle_with",
];

/// Returns the first internal-import marker `text` contains, if any.
///
/// A nested group such as `test_support::{test_cluster}` names the same
/// internal item as the direct path, so it must be rejected too. Only a
/// `test_support::{…}` group is treated as internal: a documented grouped
/// import such as `fixtures::{shared_cluster}` is legitimate and must pass.
fn internal_import_in(text: &str) -> Option<&'static str> {
    if let Some(marker) = DIRECT_INTERNAL_MARKERS
        .iter()
        .copied()
        .find(|marker| text.contains(marker))
    {
        return Some(marker);
    }
    // Each tail begins just after a `test_support::{`; its leading text up to
    // the next `}` is that group's contents.
    for tail in text.split("test_support::{").skip(1) {
        if let Some(group) = tail.split('}').next()
            && FIXTURE_NAMES.iter().any(|name| group.contains(name))
        {
            return Some("test_support::{…}");
        }
    }
    None
}

/// Returns whether `text` has a `use` line that reaches `test_cluster` through
/// the documented `fixtures` path, directly or in a grouped import.
///
/// Both `use …::fixtures::test_cluster;` and `use …::fixtures::{test_cluster};`
/// are the documented path, so the positive check must accept the grouped form
/// just as the negative check treats the grouped `test_support` form as
/// internal.
fn documented_import_in(text: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("use ")
            && (trimmed.contains("fixtures::test_cluster")
                || trimmed.split("fixtures::{").skip(1).any(|tail| {
                    tail.split('}')
                        .next()
                        .is_some_and(|group| group.contains("test_cluster"))
                }))
    })
}

#[test]
fn the_guides_teach_the_documented_fixture_path() -> Result<()> {
    for (path, text) in DOCUMENTS_USING_ONLY_THE_DOCUMENTED_PATH {
        ensure!(
            documented_import_in(text),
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
        documented_import_in(MIGRATION_GUIDE),
        "the migration guide should teach {DOCUMENTED} on a `use` line",
    );
    ensure!(
        MIGRATION_GUIDE.contains(INTERNAL),
        "the migration guide should keep {INTERNAL} as the working old path",
    );
    Ok(())
}

/// The internal-import guard rejects only `test_support` imports.
///
/// A documented grouped import such as `fixtures::{shared_cluster}` shares the
/// `{shared_cluster}` text with the internal `test_support::{shared_cluster}`
/// form, so the guard must key on the `test_support::` path, not the brace
/// alone. This pins both directions so a later edit cannot regress to a bare
/// brace match, which would fail a correct documented import.
#[rstest::rstest]
#[case::direct_internal("use pg_embedded_setup_unpriv::test_support::test_cluster;", true)]
#[case::grouped_internal(
    "use pg_embedded_setup_unpriv::test_support::{shared_cluster, test_cluster};",
    true
)]
#[case::grouped_internal_single("use x::test_support::{shared_test_cluster};", true)]
#[case::documented_direct("use pg_embedded_setup_unpriv::fixtures::test_cluster;", false)]
#[case::documented_grouped("use pg_embedded_setup_unpriv::fixtures::{shared_cluster};", false)]
#[case::documented_grouped_many(
    "use pg_embedded_setup_unpriv::fixtures::{shared_cluster_handle, test_cluster};",
    false
)]
fn the_import_guard_accepts_only_internal_imports(#[case] line: &str, #[case] is_internal: bool) {
    assert_eq!(
        internal_import_in(line).is_some(),
        is_internal,
        "wrong verdict for {line:?}",
    );
}

/// The documented-path guard accepts the grouped `fixtures::{…}` form.
///
/// The positive check must see a grouped documented import as documented, so
/// the two guards stay symmetric. A line that reaches `test_cluster` through
/// `test_support`, or through no `fixtures` path at all, is not documented.
#[rstest::rstest]
#[case::direct("use pg_embedded_setup_unpriv::fixtures::test_cluster;", true)]
#[case::grouped("use pg_embedded_setup_unpriv::fixtures::{test_cluster};", true)]
#[case::grouped_many(
    "use pg_embedded_setup_unpriv::fixtures::{shared_cluster, test_cluster};",
    true
)]
#[case::internal_not_documented("use pg_embedded_setup_unpriv::test_support::test_cluster;", false)]
#[case::grouped_other_only("use pg_embedded_setup_unpriv::fixtures::{shared_cluster};", false)]
#[case::prose_not_a_use_line("Import `fixtures::test_cluster` in your test.", false)]
fn the_wrong_verdict_for_documented_imports(#[case] text: &str, #[case] is_documented: bool) {
    assert_eq!(
        documented_import_in(text),
        is_documented,
        "wrong verdict for {text:?}",
    );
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
