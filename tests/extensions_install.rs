//! Behavioural coverage for installing prebuilt extension archives into a
//! scratch `PostgreSQL` tree through `install_extensions`.

use std::cell::RefCell;

use color_eyre::eyre::{Result, ensure, eyre};
use pg_embedded_setup_unpriv::{
    BootstrapErrorKind,
    extensions::{Sha256Hex, install_extensions},
    observability::{
        ExtensionCacheStateMetric,
        ExtensionDownloadMetric,
        ExtensionDownloadOutcomeMetric,
        ExtensionDownloadTargetMetric,
        ExtensionFileOutcomeMetric,
    },
};
use rstest::fixture;
use rstest_bdd_macros::{given, scenario, then, when};
use serial_test::serial;

#[path = "support/extension_metrics.rs"]
mod extension_metrics;
#[path = "support/extensions_install_helpers.rs"]
mod extensions_install_helpers;
#[path = "support/scenario.rs"]
mod scenario;

use extension_metrics::{cache_states, download_metrics, file_outcomes};
use extensions_install_helpers::{
    ESCAPE_DESTINATION,
    ExtensionWorld,
    ExtensionWorldFixture,
    FIXTURE_FILES,
    borrow_world,
    fixture_archive,
    inode_of,
};
use scenario::expect_fixture;

#[fixture]
fn world() -> ExtensionWorldFixture {
    let world = ExtensionWorld::new()?;
    Ok(RefCell::new(world))
}

#[given("a scratch PostgreSQL tree and a manifest describing a fixture archive")]
fn given_scratch_tree(world: &ExtensionWorldFixture) -> Result<()> {
    let state = borrow_world(world)?.borrow();
    ensure!(
        state.install_dir.join("lib").is_dir(),
        "scratch tree missing lib/"
    );
    ensure!(state.manifest_path.is_file(), "manifest missing");
    Ok(())
}

#[given("the manifest records the wrong archive digest")]
fn given_wrong_digest(world: &ExtensionWorldFixture) -> Result<()> {
    let mut state = borrow_world(world)?.borrow_mut();
    state.publish(Some(Sha256Hex::of_bytes(b"not the archive")))
}

#[given("the request also names an extension the manifest lacks")]
fn given_unknown_name(world: &ExtensionWorldFixture) -> Result<()> {
    borrow_world(world)?.borrow_mut().names.push("missing");
    Ok(())
}

#[given("the manifest file is removed")]
fn given_manifest_removed(world: &ExtensionWorldFixture) -> Result<()> {
    let state = borrow_world(world)?.borrow();
    std::fs::remove_file(&state.manifest_path)?;
    Ok(())
}

#[given("the archive gains an entry that escapes to the parent directory")]
fn given_escaping_entry(world: &ExtensionWorldFixture) -> Result<()> {
    let mut state = borrow_world(world)?.borrow_mut();
    state.archive_bytes = fixture_archive(true)?;
    state.publish(None)
}

#[given("a metrics recorder is installed")]
fn given_metrics_recorder(world: &ExtensionWorldFixture) -> Result<()> {
    let mut state = borrow_world(world)?.borrow_mut();
    state.clear_cache_entry()?;
    state.start_metrics_recorder();
    Ok(())
}

fn run_install(world: &ExtensionWorldFixture) -> Result<()> {
    let cell = borrow_world(world)?;
    let request = cell.borrow().request()?;
    let install_dir = cell.borrow().install_dir.clone();
    let outcome = install_extensions(&request, &install_dir);
    {
        let mut state = cell.borrow_mut();
        state.result = Some(outcome);
        state.drain_metrics();
    }
    Ok(())
}

#[when("the declared extensions are installed")]
fn when_installed(world: &ExtensionWorldFixture) -> Result<()> { run_install(world) }

#[when("the declared extensions are installed again")]
fn when_installed_again(world: &ExtensionWorldFixture) -> Result<()> {
    {
        let mut world_ref = borrow_world(world)?.borrow_mut();
        let path = world_ref.install_dir.join("lib/fixture.so");
        world_ref.inode_before = Some(inode_of(&path)?);
    }
    run_install(world)
}

#[then("the three fixture files exist with library and share modes")]
fn then_files_exist(world: &ExtensionWorldFixture) -> Result<()> {
    let state = borrow_world(world)?.borrow();
    for (name, body) in FIXTURE_FILES {
        let path = state.install_dir.join(name);
        ensure!(std::fs::read(&path)? == body, "{name} content differs");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)?.permissions().mode() & 0o777;
            let expected = if name.starts_with("lib/") {
                0o755
            } else {
                0o644
            };
            ensure!(
                mode == expected,
                "{name} has mode {mode:o}, expected {expected:o}"
            );
        }
    }
    Ok(())
}

#[then("the report lists the fixture extension with three files")]
fn then_report_lists(world: &ExtensionWorldFixture) -> Result<()> {
    let state = borrow_world(world)?.borrow();
    let installed = match &state.result {
        Some(Ok(installed)) => installed,
        Some(Err(err)) => return Err(eyre!("install failed: {err}")),
        None => return Err(eyre!("no install ran")),
    };
    ensure!(
        installed.len() == 1,
        "expected one report, got {}",
        installed.len()
    );
    let report = installed.first().ok_or_else(|| eyre!("empty report"))?;
    ensure!(report.name.as_str() == "fixture", "unexpected name");
    ensure!(report.files.len() == 3, "expected three files");
    Ok(())
}

#[then("the fixture files are unchanged")]
fn then_files_unchanged(world: &ExtensionWorldFixture) -> Result<()> {
    let state = borrow_world(world)?.borrow();
    let after = inode_of(&state.install_dir.join("lib/fixture.so"))?;
    ensure!(
        state.inode_before == Some(after),
        "an identical file was rewritten"
    );
    Ok(())
}

#[then("the install fails with kind ExtensionArchiveDigestMismatch")]
fn then_archive_digest_mismatch(world: &ExtensionWorldFixture) -> Result<()> {
    expect_kind(world, BootstrapErrorKind::ExtensionArchiveDigestMismatch)
}

#[then("the install fails with kind ExtensionUnavailable")]
fn then_unavailable(world: &ExtensionWorldFixture) -> Result<()> {
    expect_kind(world, BootstrapErrorKind::ExtensionUnavailable)
}

#[then("the install fails with kind ExtensionManifestUnavailable")]
fn then_manifest_unavailable(world: &ExtensionWorldFixture) -> Result<()> {
    expect_kind(world, BootstrapErrorKind::ExtensionManifestUnavailable)
}

#[then("the install fails with kind ExtensionArchiveInvalid")]
fn then_archive_invalid(world: &ExtensionWorldFixture) -> Result<()> {
    expect_kind(world, BootstrapErrorKind::ExtensionArchiveInvalid)
}

fn expect_kind(world: &ExtensionWorldFixture, expected: BootstrapErrorKind) -> Result<()> {
    let kind = borrow_world(world)?.borrow().failure_kind()?;
    ensure!(kind == expected, "expected {expected:?}, got {kind:?}");
    Ok(())
}

#[then("the scratch tree is untouched")]
fn then_tree_untouched(world: &ExtensionWorldFixture) -> Result<()> {
    let state = borrow_world(world)?.borrow();
    ensure!(
        !state.tree_has_fixture_files(),
        "files were written despite the failure"
    );
    // The escaping entry normalizes to `bin/evil` inside the tree rather than
    // outside it, so nothing about the sandbox boundary prevents that write.
    // The three fixture paths above say nothing about it, and the scenario
    // that plants it would pass whether or not it landed.
    ensure!(
        !state.tree_has_escape_destination(),
        "the escaping archive entry was written to {}",
        ESCAPE_DESTINATION
    );
    Ok(())
}

#[then("the install metrics report a cache miss, a completed download and written files")]
fn then_first_install_metrics(world: &ExtensionWorldFixture) -> Result<()> {
    let state = borrow_world(world)?.borrow();
    let metrics = state
        .install_metrics
        .first()
        .ok_or_else(|| eyre!("the first install recorded no metrics"))?;
    let states = cache_states(metrics);
    ensure!(
        states == [ExtensionCacheStateMetric::Missing],
        "expected one cache miss, got {states:?}"
    );
    let downloads = download_metrics(metrics);
    ensure!(
        downloads
            == [ExtensionDownloadMetric::new(
                ExtensionDownloadOutcomeMetric::Completed,
                ExtensionDownloadTargetMetric::Archive,
                1,
            )],
        "expected one completed download, got {downloads:?}"
    );
    let files = file_outcomes(metrics);
    ensure!(
        files == [ExtensionFileOutcomeMetric::Written; 3],
        "expected three written files, got {files:?}"
    );
    Ok(())
}

#[then("the reinstall metrics report a cache hit, reused files and no download")]
fn then_reinstall_metrics(world: &ExtensionWorldFixture) -> Result<()> {
    let state = borrow_world(world)?.borrow();
    let metrics = state
        .install_metrics
        .get(1)
        .ok_or_else(|| eyre!("the reinstall recorded no metrics"))?;
    let states = cache_states(metrics);
    ensure!(
        states == [ExtensionCacheStateMetric::Valid],
        "expected one cache hit, got {states:?}"
    );
    let files = file_outcomes(metrics);
    ensure!(
        files == [ExtensionFileOutcomeMetric::Reused; 3],
        "expected three reused files, got {files:?}"
    );
    let downloads = download_metrics(metrics);
    ensure!(
        downloads.is_empty(),
        "a cache hit must download nothing, got {downloads:?}"
    );
    Ok(())
}

#[scenario(path = "tests/features/extensions_install.feature", index = 0)]
#[serial(metrics_recorder)]
fn scenario_install(world: ExtensionWorldFixture) {
    let _ = expect_fixture(world, "extension install world");
}

#[scenario(path = "tests/features/extensions_install.feature", index = 1)]
#[serial(metrics_recorder)]
fn scenario_reinstall(world: ExtensionWorldFixture) {
    let _ = expect_fixture(world, "extension install world");
}

#[scenario(path = "tests/features/extensions_install.feature", index = 2)]
#[serial(metrics_recorder)]
fn scenario_digest_mismatch(world: ExtensionWorldFixture) {
    let _ = expect_fixture(world, "extension install world");
}

#[scenario(path = "tests/features/extensions_install.feature", index = 3)]
#[serial(metrics_recorder)]
fn scenario_unknown_name(world: ExtensionWorldFixture) {
    let _ = expect_fixture(world, "extension install world");
}

#[scenario(path = "tests/features/extensions_install.feature", index = 4)]
#[serial(metrics_recorder)]
fn scenario_missing_manifest(world: ExtensionWorldFixture) {
    let _ = expect_fixture(world, "extension install world");
}

#[scenario(path = "tests/features/extensions_install.feature", index = 5)]
#[serial(metrics_recorder)]
fn scenario_escaping_entry(world: ExtensionWorldFixture) {
    let _ = expect_fixture(world, "extension install world");
}

#[scenario(path = "tests/features/extensions_install.feature", index = 6)]
#[serial(metrics_recorder)]
fn scenario_metrics(world: ExtensionWorldFixture) {
    let _ = expect_fixture(world, "extension install world");
}
