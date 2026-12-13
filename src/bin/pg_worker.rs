//! Privileged `PostgreSQL` bootstrap worker: deserializes [`WorkerPayload`] from `config.json` and
//! invokes lifecycle calls, allowing the caller to demote credentials before spawning the child.

use std::{
    env,
    ffi::{OsStr, OsString},
    io::{ErrorKind, Read},
    path::PathBuf,
};

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use pg_embedded_setup_unpriv::{
    ambient_dir_and_path,
    worker::{PlainSecret, WorkerPayload},
};
use postgresql_embedded::{PostgreSQL, Settings, Status};
use thiserror::Error;
use tokio::runtime::Builder;
use tracing::info;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[path = "pg_worker/cleanup.rs"]
mod cleanup;
#[path = "../cleanup_helpers.rs"]
mod cleanup_helpers;
#[path = "pg_worker/removal.rs"]
mod removal;
use cleanup::execute_cleanup;
/// Marker file that indicates a valid `PostgreSQL` data directory.
///
/// This path is created by `initdb` during successful initialization and is used
/// to distinguish complete setups from partial or interrupted ones. The stub at
/// `tests/support/fixtures/pg_ctl_stub.sh` must create this file to match.
const PG_FILENODE_MAP_MARKER: &str = "global/pg_filenode.map";
#[derive(Debug, Error)]
enum WorkerError {
    #[error("invalid arguments: {0}")]
    InvalidArgs(String),
    #[error("failed to read worker config: {0}")]
    ConfigRead(#[source] BoxError),
    #[error("failed to parse worker config: {0}")]
    ConfigParse(#[source] serde_json::Error),
    #[error("settings conversion failed: {0}")]
    SettingsConversion(String),
    #[error("runtime init failed: {0}")]
    RuntimeInit(#[source] std::io::Error),
    #[error("postgres operation failed: {0}")]
    PostgresOperation(String),
    #[error("cleanup failed: {0}")]
    CleanupFailed(String),
    #[error("data dir recovery: {0}")]
    DataDirRecovery(String),
    #[error("{0}")]
    Transient(String),
}

impl WorkerError {
    /// Whether the failure is one a caller may retry.
    const fn is_transient(&self) -> bool { matches!(self, Self::Transient(_)) }

    /// The process exit code that carries this failure across the boundary.
    ///
    /// A transient failure exits `TRANSIENT_EXIT_CODE` so the parent can retry
    /// it; every other failure exits `1`.
    fn exit_code(&self) -> u8 {
        if self.is_transient() {
            u8::try_from(pg_embedded_setup_unpriv::worker::TRANSIENT_EXIT_CODE)
                .unwrap_or(EXIT_CODE_FAILURE)
        } else {
            EXIT_CODE_FAILURE
        }
    }
}

/// The exit code for a non-transient worker failure.
const EXIT_CODE_FAILURE: u8 = 1;

#[derive(Debug)]
enum Operation {
    Setup,
    Start,
    Stop,
    Cleanup,
    CleanupFull,
}

impl Operation {
    fn parse(arg: &OsStr) -> Result<Self, WorkerError> {
        match arg.to_string_lossy().as_ref() {
            "setup" => Ok(Self::Setup),
            "start" => Ok(Self::Start),
            "stop" => Ok(Self::Stop),
            "cleanup" => Ok(Self::Cleanup),
            "cleanup-full" => Ok(Self::CleanupFull),
            other => Err(WorkerError::InvalidArgs(format!(
                concat!(
                    "unknown operation '{}'; expected setup, start, stop, cleanup, ",
                    "or cleanup-full"
                ),
                other
            ))),
        }
    }
}

fn main() -> std::process::ExitCode {
    use std::io::Write as _;

    match run_worker(env::args_os()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            // Standard error may be unavailable; the exit status still
            // carries the failure.
            let _report = writeln!(std::io::stderr().lock(), "Error: {err:?}");
            std::process::ExitCode::from(err.exit_code())
        }
    }
}

fn run_worker(args: impl Iterator<Item = OsString>) -> Result<(), WorkerError> {
    let (op, cfg_path) = parse_args(args)?;
    let payload = load_payload(&cfg_path)?;
    let settings = payload
        .settings
        .into_settings()
        .map_err(|e| WorkerError::SettingsConversion(e.to_string()))?;
    let data_dir = extract_data_dir(&settings)?;
    apply_worker_environment(&payload.environment);
    match op {
        Operation::Cleanup => execute_cleanup(&data_dir, None, None),
        Operation::CleanupFull => {
            let install_dir = extract_install_dir(&settings)?;
            let install_root = extract_install_root(&settings, &install_dir)?;
            execute_cleanup(&data_dir, Some(&install_dir), install_root.as_deref())
        }
        Operation::Setup => run_setup_op(settings, &data_dir),
        Operation::Start => run_start_op(settings, &data_dir),
        Operation::Stop => run_stop_op(settings),
    }
}

fn parse_args(
    mut args: impl Iterator<Item = OsString>,
) -> Result<(Operation, Utf8PathBuf), WorkerError> {
    let _ = args.next();
    let op = args
        .next()
        .ok_or_else(|| WorkerError::InvalidArgs("missing operation".into()))
        .and_then(|a| Operation::parse(&a))?;
    let path = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| WorkerError::InvalidArgs("missing config path".into()))?;
    let cfg = Utf8PathBuf::from_path_buf(path)
        .map_err(|p| WorkerError::InvalidArgs(format!("config path not UTF-8: {}", p.display())))?;
    if let Some(e) = args.next() {
        return Err(WorkerError::InvalidArgs(format!(
            "unexpected extra argument: {}",
            e.to_string_lossy()
        )));
    }
    Ok((op, cfg))
}

fn load_payload(path: &Utf8Path) -> Result<WorkerPayload, WorkerError> {
    let cfg_err = |e: BoxError| WorkerError::ConfigRead(e);
    let (dir, rel) = ambient_dir_and_path(path).map_err(|e| cfg_err(e.into()))?;
    let mut f = dir.open(rel.as_std_path()).map_err(|e| cfg_err(e.into()))?;
    let mut b = Vec::new();
    f.read_to_end(&mut b).map_err(|e| cfg_err(e.into()))?;
    serde_json::from_slice(&b).map_err(WorkerError::ConfigParse)
}

fn build_runtime() -> Result<tokio::runtime::Runtime, WorkerError> {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(WorkerError::RuntimeInit)
}

fn extract_data_dir(settings: &postgresql_embedded::Settings) -> Result<Utf8PathBuf, WorkerError> {
    Utf8PathBuf::from_path_buf(settings.data_dir.clone())
        .map_err(|_| WorkerError::SettingsConversion("data_dir must be valid UTF-8".into()))
}

fn extract_install_dir(settings: &Settings) -> Result<Utf8PathBuf, WorkerError> {
    Utf8PathBuf::from_path_buf(settings.installation_dir.clone())
        .map_err(|_| WorkerError::SettingsConversion("installation_dir must be valid UTF-8".into()))
}

fn extract_install_root(
    settings: &Settings,
    install_dir: &Utf8Path,
) -> Result<Option<Utf8PathBuf>, WorkerError> {
    let pgpass = Utf8PathBuf::from_path_buf(settings.password_file.clone())
        .map_err(|_| WorkerError::SettingsConversion("password_file must be valid UTF-8".into()))?;
    let Some(parent) = pgpass.parent() else {
        return Ok(None);
    };
    if parent.as_str().is_empty() || parent == Utf8Path::new("/") {
        return Ok(None);
    }
    if parent == install_dir {
        return Ok(None);
    }
    if parent
        .components()
        .any(|component| matches!(component, Utf8Component::ParentDir))
    {
        return Ok(None);
    }
    if !parent.starts_with(install_dir) {
        return Ok(None);
    }
    Ok(Some(parent.to_owned()))
}

fn run_setup_op(settings: Settings, data_dir: &Utf8Path) -> Result<(), WorkerError> {
    let runtime = build_runtime()?;
    let mut pg = PostgreSQL::new(settings);
    runtime.block_on(async { execute_setup(&mut pg, data_dir).await })?;
    // Each lifecycle step is its own worker process. A successful setup must
    // not let the drop remove a `temporary` cluster: Start runs in the next
    // worker against the same data directory, and the caller's cleanup policy,
    // not a drop, decides when the cluster is removed. A failed setup returns
    // early above, so its drop still clears whatever it left behind.
    std::mem::forget(pg);
    Ok(())
}

fn run_start_op(settings: Settings, data_dir: &Utf8Path) -> Result<(), WorkerError> {
    let runtime = build_runtime()?;
    let mut pg = PostgreSQL::new(settings);
    runtime.block_on(async { execute_start(&mut pg, data_dir).await })?;
    // `PostgreSQL` is only a settings holder, so forgetting it leaks nothing
    // that keeps this process alive; the running server is a detached
    // postmaster, and dropping the value would try to stop it.
    std::mem::forget(pg);
    Ok(())
}

fn run_stop_op(settings: Settings) -> Result<(), WorkerError> {
    let runtime = build_runtime()?;
    let mut pg = PostgreSQL::new(settings);
    runtime.block_on(async { execute_stop(&mut pg).await })?;
    // Whether the cluster outlives the stop is the cleanup mode's decision,
    // enforced by the Cleanup operation; a `temporary` drop here would ignore
    // `CleanupMode::None` and delete the cluster unconditionally.
    std::mem::forget(pg);
    Ok(())
}

/// Whether the data directory already holds a usable cluster.
///
/// The filenode map is written late in `initdb`, so requiring it keeps a
/// partial initialisation from being mistaken for a finished one: such a
/// directory falls through to recovery instead of being reused.
fn is_setup_complete(pg: &PostgreSQL, data_dir: &Utf8Path) -> bool {
    data_dir.is_dir()
        && data_dir.join("PG_VERSION").exists()
        && data_dir.join(PG_FILENODE_MAP_MARKER).exists()
        && pg.status() != Status::NotInstalled
}

async fn run_setup(pg: &mut PostgreSQL) -> Result<(), WorkerError> {
    let settings = pg.settings().clone();
    tokio::task::spawn_blocking(move || {
        pg_embedded_setup_unpriv::worker::initialize_without_sync(&settings)
    })
    .await
    .map_err(|e| WorkerError::PostgresOperation(format!("initdb task failed: {e}")))?
    .map_err(|e| WorkerError::Transient(format!("setup failed: {e}")))?;
    pg.setup().await.map_err(|error| setup_error(&error))
}

/// Classifies a setup failure for the parent's retry policy.
///
/// An I/O failure or an archive download/repository failure may succeed on a
/// later attempt; a bad version requirement or an invalid data directory will
/// not. The classification crosses the subprocess boundary as an exit code.
fn setup_error(error: &postgresql_embedded::Error) -> WorkerError {
    if is_transient_embedded(error) {
        WorkerError::Transient(format!("setup failed: {error}"))
    } else {
        WorkerError::PostgresOperation(format!("setup failed: {error}"))
    }
}

const fn is_transient_embedded(error: &postgresql_embedded::Error) -> bool {
    match error {
        postgresql_embedded::Error::IoError(_) => true,
        postgresql_embedded::Error::ArchiveError(inner) => matches!(
            inner,
            postgresql_archive::Error::IoError(_) | postgresql_archive::Error::RepositoryFailure(_)
        ),
        _ => false,
    }
}

mod log {
    //! Logging helpers for recovery flow; extracted to avoid cognitive complexity inflation.
    use super::{Utf8Path, info};
    pub fn check(p: &Utf8Path, exists: bool) {
        info!("Check: path={p}, exists={exists}");
    }
    pub fn valid(p: &Utf8Path, v: bool) {
        info!("Validation: path={p}, valid={v}");
    }
}

fn perform_data_dir_reset(path: &Utf8Path) -> Result<(), WorkerError> {
    info!("Reset: path={path}");
    reset_data_dir(path).map_err(|e| WorkerError::DataDirRecovery(format!("reset: {e}")))
}

fn is_dir_empty(path: &Utf8Path) -> Result<bool, BoxError> {
    let (dir, rel) = ambient_dir_and_path(path)?;
    Ok(dir.read_dir(rel.as_std_path())?.next().is_none())
}

fn recover_invalid_data_dir(data_dir: &Utf8Path) -> Result<(), WorkerError> {
    let exists = data_dir.exists();
    log::check(data_dir, exists);
    if !exists {
        return Ok(());
    }
    let is_valid = has_valid_data_dir(data_dir)
        .map_err(|e| WorkerError::DataDirRecovery(format!("validation: {e}")))?;
    log::valid(data_dir, is_valid);
    let is_empty = is_dir_empty(data_dir)
        .map_err(|e| WorkerError::DataDirRecovery(format!("empty check: {e}")))?;
    if !is_valid && !is_empty {
        perform_data_dir_reset(data_dir)?;
    }
    Ok(())
}

async fn run_postgres_setup(pg: &mut PostgreSQL, data_dir: &Utf8Path) -> Result<(), WorkerError> {
    if is_setup_complete(pg, data_dir) {
        info!("Setup complete");
        return Ok(());
    }
    recover_invalid_data_dir(data_dir)?;
    info!("Running setup");
    run_setup(pg).await
}

async fn ensure_postgres_started(pg: &mut PostgreSQL, d: &Utf8Path) -> Result<(), WorkerError> {
    run_postgres_setup(pg, d).await?;
    start_if_not_started(pg).await
}

async fn start_if_not_started(pg: &mut PostgreSQL) -> Result<(), WorkerError> {
    if pg.status() == Status::Started {
        info!("PostgreSQL already started");
        return Ok(());
    }
    pg.start()
        .await
        .map_err(|e| WorkerError::PostgresOperation(format!("start failed: {e}")))
}

async fn execute_setup(pg: &mut PostgreSQL, data_dir: &Utf8Path) -> Result<(), WorkerError> {
    run_postgres_setup(pg, data_dir).await
}

async fn execute_start(pg: &mut PostgreSQL, data_dir: &Utf8Path) -> Result<(), WorkerError> {
    ensure_postgres_started(pg, data_dir).await
}

async fn execute_stop(pg: &mut PostgreSQL) -> Result<(), WorkerError> {
    match pg.stop().await {
        Ok(()) => Ok(()),
        Err(e) if stop_missing_pid_is_ok(&e) => Ok(()),
        Err(e) => Err(WorkerError::PostgresOperation(format!("stop failed: {e}"))),
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the single-threaded worker process applies its environment before starting \
              PostgreSQL; production code, not a test"
)]
fn apply_worker_environment(environment: &[(String, Option<PlainSecret>)]) {
    for (key, value) in environment {
        // SAFETY: worker is single-threaded; environment updates cannot race.
        match value {
            Some(v) => unsafe { env::set_var(key, v.expose()) },
            None => unsafe { env::remove_var(key) },
        }
    }
}

fn stop_missing_pid_is_ok(err: &postgresql_embedded::Error) -> bool {
    use postgresql_embedded::Error::{DatabaseStopError, IoError};
    matches!(err, DatabaseStopError(m) | IoError(m) if m.contains("postmaster.pid") && m.contains("does not exist"))
}

fn has_valid_data_dir(data_dir: &Utf8Path) -> Result<bool, BoxError> {
    let (dir, rel) = ambient_dir_and_path(data_dir)?;
    Ok(dir.exists(rel.join(PG_FILENODE_MAP_MARKER).as_std_path()))
}

fn reset_data_dir(data_dir: &Utf8Path) -> Result<(), BoxError> {
    let (dir, rel) = ambient_dir_and_path(data_dir)?;
    if rel.as_str().is_empty() {
        return Err("cannot reset root directory".into());
    }
    match dir.remove_dir_all(rel.as_std_path()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(all(test, unix, feature = "dev-worker"))]
#[path = "pg_worker/config_tests.rs"]
mod config_tests;
#[cfg(all(test, unix, feature = "dev-worker"))]
#[path = "pg_worker/tests.rs"]
mod tests;
