//! A typed error from a template's setup callback keeps its type and source.
//!
//! The users' guide shows this conversion (`guide-template-error-source`).

use std::cell::RefCell;

use color_eyre::eyre::{Result, ensure, eyre};
use pgtestkit::BootstrapError;
use rstest::rstest;

use super::{
    database_lifecycle_helpers::{
        DatabaseWorld,
        DatabaseWorldFixture,
        borrow_world,
        setup_sandboxed_cluster,
    },
    serial::{ScenarioSerialGuard, serial_guard},
};

const TEMPLATE: &str = "failed_migration_template";

#[derive(Debug, thiserror::Error)]
#[error("migration {version} failed")]
struct MigrationError {
    version: u32,
    #[source]
    cause: std::io::Error,
}

#[rstest]
fn a_setup_error_keeps_its_source_and_drops_the_template(
    serial_guard: ScenarioSerialGuard,
) -> Result<()> {
    let _guard = serial_guard;
    let world: DatabaseWorldFixture = Ok(RefCell::new(DatabaseWorld::new()?));
    setup_sandboxed_cluster(&world)?;
    let world_cell = borrow_world(&world)?;
    let world_ref = world_cell.borrow();
    if world_ref.is_skipped() {
        return Ok(());
    }
    let cluster = world_ref.cluster()?;

    let outcome = cluster.ensure_template_exists(TEMPLATE, |_| {
        Err(BootstrapError::from(color_eyre::Report::new(
            MigrationError {
                version: 3,
                cause: std::io::Error::other("relation is missing"),
            },
        )))
    });
    let Err(error) = outcome else {
        return Err(eyre!("the failing setup should fail the template"));
    };

    let report = error.into_report();
    let Some(migration) = report.downcast_ref::<MigrationError>() else {
        return Err(eyre!("the migration error lost its type: {report:?}"));
    };
    ensure!(migration.version == 3, "wrong error: {migration}");
    ensure!(
        migration.cause.to_string() == "relation is missing",
        "the source was lost"
    );
    ensure!(
        report.chain().count() == 2,
        "expected the error and its source: {report:?}"
    );
    ensure!(
        !cluster.database_exists(TEMPLATE)?,
        "the partial template should be dropped"
    );
    Ok(())
}
