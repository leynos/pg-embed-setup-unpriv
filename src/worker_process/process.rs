//! Runs one worker request: serializes the payload, prepares the command, and
//! enforces the timeout before classifying the worker's exit.

use std::{
    io::{ErrorKind, Write as _},
    path::Path,
    process::{Child, Command, Output, Stdio},
};

use color_eyre::eyre::{Context, Report, eyre};
use serde_json::to_writer;
use tempfile::{NamedTempFile, TempPath};
use tracing::{info, info_span};
use wait_timeout::ChildExt;

use super::{
    WorkerRequest,
    output::{append_error_context, combine_errors, render_failure},
    privileges,
};
use crate::{
    cluster::WorkerOperation,
    error::{BootstrapError, BootstrapResult},
    observability::LOG_TARGET,
    worker::WorkerPayload,
};

pub(super) struct WorkerProcess<'a> {
    request: &'a WorkerRequest<'a>,
}

impl<'a> WorkerProcess<'a> {
    pub(super) const fn new(request: &'a WorkerRequest<'a>) -> Self { Self { request } }

    pub(super) fn run(&self) -> BootstrapResult<()> {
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
            let timeout = render_failure(
                &format!(
                    "{} timed out after {}s",
                    self.request.operation.error_context(),
                    timeout_secs
                ),
                &output,
            );
            // A parent-enforced timeout is as transient as the in-process
            // `LifecycleTimeout`, so mark it for the shared-cluster retry.
            return Err(transient_failure(&timeout));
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

    /// Terminates the worker and its descendants on Windows.
    ///
    /// Windows has no `killpg`, so `child.kill()` would leave the worker's
    /// `initdb`/`pg_ctl` grandchildren running. Those children inherit the
    /// worker's captured stdout/stderr pipes, so the parent's
    /// `wait_with_output` would block reading to EOF until they exit. Killing
    /// the whole tree with `taskkill /T` closes the pipes and bounds the
    /// wait, mirroring the Unix process-group kill.
    #[cfg(windows)]
    fn terminate_child(child: &mut Child) -> std::io::Result<()> {
        let pid = child.id().to_string();
        // Best-effort: if taskkill is unavailable, fall back to killing the
        // worker alone; the caller still reaps it.
        match std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            Ok(_) => Ok(()),
            Err(_) => child.kill(),
        }
    }

    /// Terminates the worker on platforms without process groups.
    #[cfg(not(any(unix, windows)))]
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
            return Err(transient_failure(&err));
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

/// Marks a worker failure as transient so the shared-cluster retry retries it.
///
/// The marker must remain a typed cause in the report chain, because
/// `is_transient` tests for [`crate::error::WorkerTransientFailure`] by type;
/// eyre stringifies any value passed to `wrap_err` as a message. The marker is
/// therefore the report's root, with the worker's rendered failure as the
/// surrounding context.
fn transient_failure(err: &BootstrapError) -> BootstrapError {
    let kind = err.kind();
    let context = format!("{err:?}");
    BootstrapError::new(
        kind,
        Report::new(crate::error::WorkerTransientFailure).wrap_err(context),
    )
}
