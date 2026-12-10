//! Coordinates subprocess worker invocations for privileged cluster actions.
//!
//! The helpers serialize worker payloads, prepare commands, and enforce timeouts
//! so `TestCluster` can remain focused on orchestration logic.

mod output;
mod privileges;

use std::{
    io::{ErrorKind, Write as _},
    path::Path,
    process::{Child, Command, Output, Stdio},
    time::Duration,
};

use camino::Utf8Path;
use color_eyre::eyre::{Context, Report, eyre};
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
use serde_json::to_writer;
use tempfile::{NamedTempFile, TempPath};
use tracing::{info, info_span};
use wait_timeout::ChildExt;

pub(crate) use self::output::render_failure_for_tests;
use self::output::{append_error_context, combine_errors, render_failure};
use crate::{
    cluster::WorkerOperation,
    error::{BootstrapError, BootstrapResult},
    observability::LOG_TARGET,
    worker::WorkerPayload,
};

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

struct WorkerProcess<'a> {
    request: &'a WorkerRequest<'a>,
}

impl<'a> WorkerProcess<'a> {
    const fn new(request: &'a WorkerRequest<'a>) -> Self { Self { request } }

    fn run(&self) -> BootstrapResult<()> {
        let span = info_span!(
            target: LOG_TARGET,
            "worker_process",
            operation = self.request.operation.as_str(),
            timeout_secs = self.request.timeout.as_secs()
        );
        let _entered = span.enter();
        let payload_path = self.write_payload()?;
        let mut command = self.configure_command(payload_path.as_ref())?;
        info!(
            target: LOG_TARGET,
            operation = self.request.operation.as_str(),
            payload = %payload_path.display(),
            worker = %self.request.worker,
            "launching worker command"
        );

        let output = self.run_worker(payload_path, &mut command)?;
        let result = Self::handle_exit(self.request.operation, &output);
        if result.is_ok() {
            info!(
                target: LOG_TARGET,
                operation = self.request.operation.as_str(),
                "worker operation completed successfully"
            );
        }
        result
    }

    fn run_worker(&self, payload_path: TempPath, command: &mut Command) -> BootstrapResult<Output> {
        let run_result = self.run_command_with_timeout(command);
        let cleanup_result = Self::close_payload(payload_path);
        match (run_result, cleanup_result) {
            (Ok(output), Ok(())) => Ok(output),
            (Err(err), Ok(())) | (Ok(_), Err(err)) => Err(err),
            (Err(run_err), Err(cleanup_err)) => Err(combine_errors(run_err, cleanup_err)),
        }
    }

    fn write_payload(&self) -> BootstrapResult<TempPath> {
        let payload = WorkerPayload::new(self.request.settings, self.request.env_vars.to_vec())?;
        let mut file = NamedTempFile::new().context("failed to create worker payload file")?;
        to_writer(&mut file, &payload).context("failed to serialize worker payload")?;
        file.flush().context("failed to flush worker payload")?;
        Ok(file.into_temp_path())
    }

    fn configure_command(&self, payload_path: &Path) -> BootstrapResult<Command> {
        let mut command = Command::new(self.request.worker.as_std_path());
        command.arg(self.request.operation.as_str());
        command.arg(payload_path);
        privileges::apply(payload_path, &mut command)?;
        // Give the worker its own process group so a timeout can terminate
        // `initdb` or `pg_ctl` descendants with it, rather than leaving them
        // holding the data directory.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        Ok(command)
    }

    fn run_command_with_timeout(&self, command: &mut Command) -> BootstrapResult<Output> {
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                tracing::error!(
                    target: LOG_TARGET,
                    operation = self.request.operation.as_str(),
                    error = %err,
                    "failed to spawn worker command"
                );
                let Err(report) =
                    Err::<(), Report>(Report::new(err)).context("failed to spawn worker command")
                else {
                    tracing::error!(
                        target: LOG_TARGET,
                        operation = self.request.operation.as_str(),
                        "failed to spawn worker command without error detail"
                    );
                    return Err(BootstrapError::from(eyre!(
                        "failed to spawn worker command"
                    )));
                };
                return Err(BootstrapError::from(report));
            }
        };

        let wait_result = match child.wait_timeout(self.request.timeout) {
            Ok(result) => result,
            Err(error) => return Self::handle_wait_error(child, error),
        };
        let timed_out = wait_result.is_none();

        if timed_out {
            self.handle_timeout(&mut child)?;
        }

        let output = child
            .wait_with_output()
            .context("failed to collect worker output")?;

        if timed_out {
            let timeout_secs = self.request.timeout.as_secs();
            tracing::warn!(
                operation = self.request.operation.as_str(),
                timeout_secs,
                "SKIP-TEST-CLUSTER: worker {} timed out after {timeout_secs}s",
                self.request.operation.as_str()
            );
            return Err(render_failure(
                &format!(
                    "{} timed out after {}s",
                    self.request.operation.error_context(),
                    timeout_secs
                ),
                &output,
            ));
        }

        Ok(output)
    }

    /// Terminates the worker and, on Unix, every process in its group.
    ///
    /// The worker is spawned as a process-group leader so `initdb` and
    /// `pg_ctl` descendants are terminated with it on timeout or cancellation.
    #[cfg(unix)]
    fn terminate_child(child: &mut Child) -> std::io::Result<()> {
        use nix::{
            errno::Errno,
            sys::signal::{Signal, killpg},
            unistd::Pid,
        };

        let pid = i32::try_from(child.id()).map_err(|_| {
            std::io::Error::new(
                ErrorKind::InvalidInput,
                "worker pid does not fit in a process-group id",
            )
        })?;
        match killpg(Pid::from_raw(pid), Signal::SIGKILL) {
            Ok(()) | Err(Errno::ESRCH) => Ok(()),
            Err(err) => Err(std::io::Error::from_raw_os_error(err as i32)),
        }
    }

    /// Terminates the worker on platforms without process groups.
    #[cfg(not(unix))]
    fn terminate_child(child: &mut Child) -> std::io::Result<()> { child.kill() }

    fn handle_wait_error(mut child: Child, error: std::io::Error) -> BootstrapResult<Output> {
        let kill_result = Self::terminate_child(&mut child);
        let wait_result = child.wait_with_output();
        let mut message = format!("failed to wait for worker command: {error}");
        drop(error);
        if let Err(kill_err) = kill_result {
            append_error_context(
                &mut message,
                "additionally failed to terminate worker",
                &kill_err,
                "; additionally failed to report worker termination error",
            );
        }
        if let Err(wait_err) = wait_result {
            append_error_context(
                &mut message,
                "additionally failed to reap worker output",
                &wait_err,
                "; additionally failed to describe worker reap error",
            );
        }
        Err(BootstrapError::from(eyre!(message)))
    }

    fn handle_timeout(&self, child: &mut Child) -> BootstrapResult<()> {
        match Self::terminate_child(child) {
            Ok(()) => Ok(()),
            // `InvalidInput` indicates the child has already exited; ignore it.
            Err(err) if err.kind() == ErrorKind::InvalidInput => Ok(()),
            Err(err) => Err(BootstrapError::from(eyre!(
                "failed to terminate worker after {}s: {err}",
                self.request.timeout.as_secs(),
            ))),
        }
    }

    fn handle_exit(operation: WorkerOperation, output: &Output) -> BootstrapResult<()> {
        if output.status.success() {
            return Ok(());
        }
        let err = render_failure(operation.error_context(), output);
        if output.status.code() == Some(crate::worker::TRANSIENT_EXIT_CODE) {
            let kind = err.kind();
            return Err(BootstrapError::new(
                kind,
                err.into_report()
                    .wrap_err(crate::error::WorkerTransientFailure),
            ));
        }
        Err(err)
    }

    fn close_payload(payload_path: TempPath) -> BootstrapResult<()> {
        payload_path
            .close()
            .context("failed to clean up worker payload file")?;
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests.rs"]
mod tests;
