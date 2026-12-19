//! RAII guard for automatic database cleanup.
//!
//! `TemporaryDatabase` drops its associated database when the guard goes out of
//! scope, mirroring the `TestCluster` lifecycle semantics. Consuming cleanup
//! methods disarm the guard so the implicit drop does not run a second attempt.

use color_eyre::eyre::WrapErr;
use tracing::info_span;

use super::connection::{connect_admin, escape_identifier};
use crate::{error::BootstrapResult, observability::LOG_TARGET};

/// RAII guard that drops a database when it goes out of scope.
///
/// The guard stores the database name and connection URL rather than borrowing
/// a connection, avoiding lifetime issues and allowing reconnection in `Drop`.
/// The consuming cleanup methods perform the only cleanup attempt; an implicit
/// drop still cleans up a guard that leaves scope without explicit cleanup.
///
/// # Examples
///
/// ```no_run
/// use pgtestkit::TestCluster;
///
/// # fn main() -> pgtestkit::BootstrapResult<()> {
/// let cluster = TestCluster::new()?;
///
/// // Create a temporary database that is dropped when the guard is dropped
/// let temp_db = cluster.connection().temporary_database("my_temp_db")?;
///
/// // Use the database
/// let url = temp_db.url();
/// // ... run queries ...
///
/// // Database is dropped automatically when temp_db goes out of scope
/// drop(temp_db);
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct TemporaryDatabase {
    name: String,
    admin_url: String,
    database_url: String,
    is_armed: bool,
}

impl TemporaryDatabase {
    /// Creates a new `TemporaryDatabase` guard.
    ///
    /// This constructor is intended for internal use. Prefer using
    /// [`TestClusterConnection::temporary_database`] or
    /// [`TestClusterConnection::temporary_database_from_template`].
    pub(crate) const fn new(name: String, admin_url: String, database_url: String) -> Self {
        Self {
            name,
            admin_url,
            database_url,
            is_armed: true,
        }
    }

    /// Returns the database name.
    #[must_use]
    pub fn name(&self) -> &str { &self.name }

    /// Returns the connection URL for this database.
    #[must_use]
    pub fn url(&self) -> &str { &self.database_url }

    /// Drops the database, failing if connections exist.
    ///
    /// This mirrors `PostgreSQL`'s native behaviour where `DROP DATABASE` fails
    /// if there are active connections to the database. The guard is consumed
    /// and disarmed before the attempt, so cleanup is attempted once and the
    /// implicit `Drop` cleanup does not run a second time even if this call
    /// fails. On error the database may remain; the caller must arrange any
    /// further cleanup.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The database has active connections
    /// - The database does not exist
    /// - The connection to the admin database fails
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use pgtestkit::TestCluster;
    ///
    /// # fn main() -> pgtestkit::BootstrapResult<()> {
    /// let cluster = TestCluster::new()?;
    /// let temp_db = cluster.connection().temporary_database("my_temp_db")?;
    ///
    /// // Explicitly drop (consumes the guard)
    /// temp_db.drop_database()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn drop_database(mut self) -> BootstrapResult<()> {
        self.disarm();
        self.try_drop()
    }

    /// Drops the database, terminating any active connections first.
    ///
    /// This is useful when you need to ensure the database is dropped even if
    /// there are lingering connections (e.g., from connection pools that
    /// haven't been drained). The guard is consumed and disarmed before the
    /// attempt, so cleanup is attempted once and the implicit `Drop` cleanup
    /// does not run a second time. On error the database may remain; the
    /// caller must arrange any further cleanup.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The database does not exist
    /// - The connection to the admin database fails
    /// - Terminating connections fails
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use pgtestkit::TestCluster;
    ///
    /// # fn main() -> pgtestkit::BootstrapResult<()> {
    /// let cluster = TestCluster::new()?;
    /// let temp_db = cluster.connection().temporary_database("my_temp_db")?;
    ///
    /// // Force drop even if connections exist
    /// temp_db.force_drop()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn force_drop(mut self) -> BootstrapResult<()> {
        self.disarm();
        let _span = info_span!("force_drop_database", db = %self.name).entered();
        let mut client = connect_admin(&self.admin_url)?;

        // Terminate active connections using parameterized query
        client
            .execute(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = $1 AND \
                 pid <> pg_backend_pid()",
                &[&self.name],
            )
            .wrap_err(format!(
                "failed to terminate connections to database '{}'",
                self.name
            ))
            .map_err(crate::error::BootstrapError::from)?;

        // Drop the database with escaped identifier
        let escaped = escape_identifier(&self.name);
        let drop_sql = format!("DROP DATABASE \"{escaped}\"");
        client
            .batch_execute(&drop_sql)
            .wrap_err(format!("failed to drop database '{}'", self.name))
            .map_err(crate::error::BootstrapError::from)?;

        Ok(())
    }

    /// Disarms implicit cleanup after an explicit consuming cleanup starts.
    ///
    /// Disarming first keeps cleanup single-shot: a failed explicit attempt is
    /// reported to the caller rather than retried and warned about by `Drop`.
    const fn disarm(&mut self) { self.is_armed = false; }

    /// Attempts to drop the database without consuming self.
    ///
    /// Used by the `Drop` implementation for best-effort cleanup.
    fn try_drop(&self) -> BootstrapResult<()> {
        let _span = info_span!("drop_database", db = %self.name).entered();
        let mut client = connect_admin(&self.admin_url)?;

        let escaped = escape_identifier(&self.name);
        let sql = format!("DROP DATABASE \"{escaped}\"");
        client
            .batch_execute(&sql)
            .wrap_err(format!("failed to drop database '{}'", self.name))
            .map_err(crate::error::BootstrapError::from)?;

        Ok(())
    }
}

impl Drop for TemporaryDatabase {
    fn drop(&mut self) {
        if !self.is_armed {
            return;
        }
        if let Err(e) = self.try_drop() {
            tracing::warn!(
                target: LOG_TARGET,
                db = %self.name,
                error = ?e,
                "failed to drop temporary database"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    //! Tests for temporary database handling.
    use rstest::rstest;

    use super::*;
    use crate::test_support::capture_info_logs_with_spans;

    /// Counts span-entry records naming `span_name`.
    ///
    /// The log helper records span close events too, so counting a bare span
    /// name would double every attempt. Tokens split on non-word characters
    /// keep `force_drop_database` distinct from `drop_database`.
    fn cleanup_span_entries(logs: &[String], span_name: &str) -> usize {
        let is_separator = |ch: char| !(ch.is_ascii_alphanumeric() || ch == '_');
        logs.iter()
            .filter(|line| {
                line.split(is_separator).any(|token| token == span_name)
                    && line.split(is_separator).any(|token| token == "enter")
            })
            .count()
    }

    #[test]
    fn temporary_database_accessors() {
        let temp = TemporaryDatabase::new(
            "test_db".to_owned(),
            "postgresql://user:pass@localhost:5432/postgres".to_owned(),
            "postgresql://user:pass@localhost:5432/test_db".to_owned(),
        );

        assert_eq!(temp.name(), "test_db");
        assert!(temp.url().contains("test_db"));
    }

    /// An admin URL nothing listens on, with the attempt bounded.
    ///
    /// The port is zero because no server can listen there: it is the
    /// kernel's request for an ephemeral port, never a stable listening
    /// one. A high fixed port is only probably free, and a developer
    /// whose own `PostgreSQL` happened to hold it would have these tests
    /// connect to it and run `DROP DATABASE test_db` against a real
    /// server. That needs the URL's credentials to be accepted as well,
    /// so it is a narrow local risk rather than a likely one, but the
    /// port costs nothing to make impossible.
    ///
    /// Two further details, both load-bearing on Windows. The host is
    /// `127.0.0.1` rather than `localhost`, because the name resolves to
    /// `::1` as well and the client tries the addresses in turn, so a
    /// host that refuses one slowly is waited on before the other is
    /// reached. `connect_timeout` then bounds what is left.
    ///
    /// Without them the test relies on the operating system refusing a
    /// connection promptly, which Linux and macOS do in 0.01 to 0.04 s
    /// and Windows does not: it measured 8.07 s on run 34161062265 and
    /// then exceeded the profile's 180 s per-test allowance on run
    /// 34274541426, ending the whole Windows lane.
    const UNREACHABLE_ADMIN_URL: &str =
        "postgresql://user:pass@127.0.0.1:0/postgres?connect_timeout=2";

    /// The matching database URL. See [`UNREACHABLE_ADMIN_URL`].
    const UNREACHABLE_DB_URL: &str = "postgresql://user:pass@127.0.0.1:0/test_db?connect_timeout=2";

    fn drop_database_explicit(temp: TemporaryDatabase) -> BootstrapResult<()> {
        temp.drop_database()
    }

    fn force_drop_explicit(temp: TemporaryDatabase) -> BootstrapResult<()> { temp.force_drop() }

    #[rstest]
    #[case::drop_database(drop_database_explicit, "drop_database", 1)]
    #[case::force_drop(force_drop_explicit, "force_drop_database", 0)]
    fn consuming_cleanup_attempts_once_without_implicit_warning(
        #[case] cleanup: fn(TemporaryDatabase) -> BootstrapResult<()>,
        #[case] expected_span: &str,
        #[case] expected_drop_spans: usize,
    ) {
        let temp = TemporaryDatabase::new(
            "test_db".to_owned(),
            UNREACHABLE_ADMIN_URL.to_owned(),
            UNREACHABLE_DB_URL.to_owned(),
        );

        let (logs, result) = capture_info_logs_with_spans(|| cleanup(temp));
        let Err(err) = result else {
            panic!("expected error when database unreachable");
        };
        let err_str = err.to_string();
        assert!(
            err_str.contains("failed to connect"),
            "expected connection failure, got: {err_str}"
        );
        assert_eq!(
            cleanup_span_entries(&logs, expected_span),
            1,
            "expected a single {expected_span} cleanup attempt, got logs: {logs:?}"
        );
        assert_eq!(
            cleanup_span_entries(&logs, "drop_database"),
            expected_drop_spans,
            "expected no extra ordinary drop span, got logs: {logs:?}"
        );
        assert!(
            !logs
                .iter()
                .any(|line| line.contains("failed to drop temporary database")),
            "explicit cleanup must not emit the implicit-drop warning, got logs: {logs:?}"
        );
    }

    #[test]
    fn implicit_drop_attempts_cleanup_once_and_warns_without_panicking() {
        let temp = TemporaryDatabase::new(
            "test_db".to_owned(),
            UNREACHABLE_ADMIN_URL.to_owned(),
            UNREACHABLE_DB_URL.to_owned(),
        );

        // Dropping should not panic even when cleanup fails; the Drop impl
        // logs a warning but does not propagate errors.
        let (logs, ()) = capture_info_logs_with_spans(|| drop(temp));
        assert_eq!(
            cleanup_span_entries(&logs, "drop_database"),
            1,
            "expected a single implicit cleanup attempt, got logs: {logs:?}"
        );
        assert!(
            logs.iter()
                .any(|line| line.contains("failed to drop temporary database")),
            "expected implicit-drop warning log, got logs: {logs:?}"
        );
    }
}
