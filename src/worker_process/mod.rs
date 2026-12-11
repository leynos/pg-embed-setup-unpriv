//! Coordinates subprocess worker invocations for privileged cluster actions.
//!
//! The helpers serialize worker payloads, prepare commands, and enforce timeouts
//! so `TestCluster` can remain focused on orchestration logic.

mod output;
mod privileges;
mod process;

use std::time::Duration;

use camino::Utf8Path;
use postgresql_embedded::Settings;
#[cfg(all(
    unix,
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "dragonfly",
    ),
    any(test, doc, feature = "privileged-tests"),
))]
pub(crate) use privileges::{PrivilegeDropGuard, disable_privilege_drop_for_tests};

pub(crate) use self::output::render_failure_for_tests;
use self::process::WorkerProcess;
use crate::{cluster::WorkerOperation, error::BootstrapResult};

/// Captures inputs for launching a worker subprocess.
///
/// Bundles the worker binary path, cluster settings, environment variables,
/// requested operation, and execution timeout into a single value consumed by
/// the worker process runner.
///
/// This struct is part of the public test support API exposed via
/// [`crate::worker_process_test_api`]. Its fields are intentionally public and
/// stable for integration test consumers, so additions or renames are
/// considered breaking changes for that surface.
///
/// # Examples
///
/// ```ignore
/// use std::time::Duration;
///
/// use camino::Utf8Path;
/// use pg_embedded_setup_unpriv::worker_process_test_api::{
///     WorkerOperation, WorkerRequest, WorkerRequestArgs,
/// };
/// use postgresql_embedded::Settings;
///
/// let worker = Utf8Path::new("/usr/local/bin/pg_worker");
/// let settings = Settings::default();
/// let env_vars: Vec<(String, Option<String>)> = Vec::new();
/// let args = WorkerRequestArgs {
///     worker,
///     settings: &settings,
///     env_vars: &env_vars,
///     operation: WorkerOperation::Setup,
///     timeout: Duration::from_secs(30),
/// };
/// let request = WorkerRequest::new(args);
/// # let _ = request;
/// ```
#[derive(Debug, Clone, Copy)]
pub struct WorkerRequestArgs<'a> {
    /// Filesystem path to the worker binary that will execute the requested
    /// privileged operation.
    pub worker: &'a Utf8Path,
    /// Cluster configuration that is serialized into the worker payload so the
    /// child process can bootstrap itself consistently with the parent.
    pub settings: &'a Settings,
    /// Environment variable overrides propagated to the worker to reproduce the
    /// launcher context (values may be unset via `None`).
    pub env_vars: &'a [(String, Option<String>)],
    /// Specific worker action that determines the command-line flag passed to
    /// the worker binary.
    pub operation: WorkerOperation,
    /// Maximum duration the worker is allowed to run before it is terminated
    /// and treated as a timeout failure.
    pub timeout: Duration,
}

/// Concrete worker request built from [`WorkerRequestArgs`].
pub(crate) struct WorkerRequest<'a> {
    /// Filesystem path to the worker binary that will execute the requested
    /// privileged operation.
    worker: &'a Utf8Path,
    /// Cluster configuration that is serialized into the worker payload so the
    /// child process can bootstrap itself consistently with the parent.
    settings: &'a Settings,
    /// Environment variable overrides propagated to the worker to reproduce the
    /// launcher context (values may be unset via `None`).
    env_vars: &'a [(String, Option<String>)],
    /// Specific worker action that determines the command-line flag passed to
    /// the worker binary.
    operation: WorkerOperation,
    /// Maximum duration the worker is allowed to run before it is terminated
    /// and treated as a timeout failure.
    timeout: Duration,
}

impl<'a> WorkerRequest<'a> {
    /// Constructs a new worker request that can be executed via [`run`].
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use std::time::Duration;
    ///
    /// use camino::Utf8Path;
    /// use pg_embedded_setup_unpriv::worker_process_test_api::{
    ///     WorkerOperation, WorkerRequest, WorkerRequestArgs,
    /// };
    /// use postgresql_embedded::Settings;
    ///
    /// let worker = Utf8Path::new("/usr/local/bin/pg_worker");
    /// let settings = Settings::default();
    /// let env_vars: Vec<(String, Option<String>)> = Vec::new();
    /// let args = WorkerRequestArgs {
    ///     worker,
    ///     settings: &settings,
    ///     env_vars: &env_vars,
    ///     operation: WorkerOperation::Setup,
    ///     timeout: Duration::from_secs(30),
    /// };
    /// let request = WorkerRequest::new(args);
    /// # let _ = request;
    /// ```
    #[must_use]
    pub(crate) const fn new(args: WorkerRequestArgs<'a>) -> Self {
        Self {
            worker: args.worker,
            settings: args.settings,
            env_vars: args.env_vars,
            operation: args.operation,
            timeout: args.timeout,
        }
    }
}

/// Executes the worker binary for a privileged cluster operation with
/// timeout-aware error handling.
///
/// The helper serializes the request payload, drops privileges where
/// applicable, and runs the worker command whilst enforcing the configured
/// timeout. Failures bubble up as [`BootstrapError`] with truncated stdout and
/// stderr to keep diagnostics readable.
///
/// # Errors
///
/// Returns an error when:
/// - the worker payload cannot be created, serialized, or flushed to disk;
/// - the worker command cannot be spawned or its output cannot be collected;
/// - the worker exceeds the configured timeout and must be terminated; or
/// - the worker exits unsuccessfully, in which case the captured output is surfaced for context.
///
/// # Examples
///
/// ```ignore
/// use std::time::Duration;
///
/// use camino::Utf8Path;
/// use pg_embedded_setup_unpriv::error::BootstrapResult;
/// use pg_embedded_setup_unpriv::worker_process_test_api::{
///     run, WorkerOperation, WorkerRequest, WorkerRequestArgs,
/// };
///
/// fn invoke_worker() -> BootstrapResult<()> {
///     let worker = Utf8Path::new("/usr/local/bin/pg_worker");
///     let settings = load_cluster_settings();
///     let env = vec![("DATABASE_URL".to_owned(), Some("postgres://...".to_owned()))];
///     let args = WorkerRequestArgs {
///         worker,
///         settings: &settings,
///         env_vars: &env,
///         operation: WorkerOperation::Setup,
///         timeout: Duration::from_secs(30),
///     };
///     let request = WorkerRequest::new(args);
///
///     run(&request)
/// }
///
/// fn load_cluster_settings() -> postgresql_embedded::Settings {
///     todo!("application-specific settings initialisation")
/// }
/// ```
pub(crate) fn run(request: &WorkerRequest<'_>) -> BootstrapResult<()> {
    WorkerProcess::new(request).run()
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests.rs"]
mod tests;
