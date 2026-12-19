//! Behavioural coverage for single-shot explicit temporary database cleanup.

use std::cell::RefCell;

use color_eyre::eyre::{Context, Result, ensure, eyre};
use pgtestkit::test_support::capture_info_logs_with_spans;
use postgres::NoTls;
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

const IMPLICIT_DROP_WARNING: &str = "failed to drop temporary database";
const REQUIRE_LIVE_ENV: &str = "PG_EMBED_REQUIRE_LIVE";

/// One explicit cleanup operation and the database it targets.
#[derive(Clone, Copy)]
struct CleanupCase {
    db_name: &'static str,
    operation: CleanupOperation,
}

/// The consuming cleanup method exercised by a case.
#[derive(Clone, Copy)]
enum CleanupOperation {
    DropDatabase,
    ForceDrop,
}

impl CleanupOperation {
    const fn span_name(self) -> &'static str {
        match self {
            Self::DropDatabase => "drop_database",
            Self::ForceDrop => "force_drop_database",
        }
    }

    const fn needs_open_session(self) -> bool { matches!(self, Self::ForceDrop) }
}

fn sandboxed_world() -> Result<DatabaseWorldFixture> {
    let world: DatabaseWorldFixture = Ok(RefCell::new(DatabaseWorld::new()?));
    setup_sandboxed_cluster(&world)?;
    Ok(world)
}

/// Returns whether this run may skip an unavailable cluster.
///
/// A required CI lane sets `PG_EMBED_REQUIRE_LIVE`, so a skip there would let
/// the live cleanup assertion pass without ever exercising PostgreSQL.
fn skipped_world_is_allowed(world: &DatabaseWorld) -> Result<bool> {
    if !world.is_skipped() {
        return Ok(false);
    }
    if std::env::var_os(REQUIRE_LIVE_ENV).is_some() {
        return Err(eyre!(
            "live temporary database cleanup was required but the fixture skipped: {}",
            world.skip_reason.as_deref().unwrap_or("no reason recorded")
        ));
    }
    Ok(true)
}

/// Counts span-entry records for `span_name` naming the case's database.
///
/// The log helper records span close events too, so counting a bare span name
/// would double every attempt. Tokens split on non-word characters keep
/// `force_drop_database` distinct from `drop_database`.
fn cleanup_span_entries(logs: &[String], span_name: &str, db_name: &str) -> usize {
    let is_separator = |ch: char| !(ch.is_ascii_alphanumeric() || ch == '_');
    logs.iter()
        .filter(|line| {
            line.contains(db_name)
                && line.split(is_separator).any(|token| token == span_name)
                && line.split(is_separator).any(|token| token == "enter")
        })
        .count()
}

fn assert_single_cleanup_without_warning(logs: &[String], case: CleanupCase) {
    let db_name = case.db_name;
    let span_name = case.operation.span_name();
    assert_eq!(
        cleanup_span_entries(logs, span_name, db_name),
        1,
        "expected exactly one {span_name} attempt for {db_name}, got logs: {logs:?}"
    );
    assert_eq!(
        cleanup_span_entries(logs, "drop_database", db_name),
        usize::from(span_name == "drop_database"),
        "the implicit drop span must not run alongside {span_name}, got logs: {logs:?}"
    );
    assert!(
        !logs.iter().any(|line| line.contains(IMPLICIT_DROP_WARNING)),
        "explicit cleanup must not emit the implicit-drop warning, got logs: {logs:?}"
    );
}

#[rstest]
#[case::drop_database(CleanupCase {
    db_name: "explicit_drop_once_db",
    operation: CleanupOperation::DropDatabase,
})]
#[case::force_drop(CleanupCase {
    db_name: "force_drop_once_db",
    operation: CleanupOperation::ForceDrop,
})]
fn explicit_cleanup_attempts_once_without_implicit_warning(
    serial_guard: ScenarioSerialGuard,
    #[case] case: CleanupCase,
) -> Result<()> {
    let _guard = serial_guard;
    let world = sandboxed_world()?;
    let world_cell = borrow_world(&world)?;
    let world_ref = world_cell.borrow();
    if skipped_world_is_allowed(&world_ref)? {
        return Ok(());
    }
    let cluster = world_ref.cluster()?;
    let temp = cluster.temporary_database(case.db_name)?;

    let (logs, result) = {
        let _client = if case.operation.needs_open_session() {
            let url = temp.url().to_owned();
            let mut client = postgres::Client::connect(&url, NoTls)
                .context("connect to the temporary database")?;
            client
                .simple_query("SELECT 1")
                .context("verify the session is open")?;
            Some(client)
        } else {
            None
        };
        capture_info_logs_with_spans(|| match case.operation {
            CleanupOperation::DropDatabase => temp.drop_database(),
            CleanupOperation::ForceDrop => temp.force_drop(),
        })
    };
    result?;

    ensure!(
        !cluster.database_exists(case.db_name)?,
        "explicit cleanup should remove the database"
    );
    assert_single_cleanup_without_warning(&logs, case);
    Ok(())
}
