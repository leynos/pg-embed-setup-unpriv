//! Runs one worker request: serializes the payload, prepares the command, and
//! enforces the timeout before classifying the worker's exit.

use std::{
    io::{ErrorKind, Read as _, Seek as _, SeekFrom, Write as _},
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

/// How long `taskkill` may run before the worker is killed directly.
#[cfg(windows)]
const TASKKILL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The files a worker's stdout and stderr are captured to.
///
/// Output goes to files rather than pipes so reaping the worker never waits
/// for a grandchild that inherited the handles. See `configure_command`.
struct CapturedOutput {
    stdout: NamedTempFile,
    stderr: NamedTempFile,
}

impl CapturedOutput {
    /// Creates the empty capture files.
    fn new() -> color_eyre::Result<Self> {
        Ok(Self {
            stdout: NamedTempFile::new().context("failed to create worker stdout file")?,
            stderr: NamedTempFile::new().context("failed to create worker stderr file")?,
        })
    }

    /// Reopens the files as the child's standard output and error handles.
    ///
    /// The worker writes through these handles whilst the parent reads the
    /// originals, so a snapshot of the originals shows what the worker wrote.
    fn child_stdio(&self) -> color_eyre::Result<(Stdio, Stdio)> {
        Ok((
            Stdio::from(self.stdout.reopen().context("reopen worker stdout file")?),
            Stdio::from(self.stderr.reopen().context("reopen worker stderr file")?),
        ))
    }

    /// Reads what the worker wrote, as an [`Output`] with `status`.
    ///
    /// A descendant may still hold a file open after the worker exits, so this
    /// reads a snapshot of what has been written so far rather than waiting for
    /// the writer to finish.
    fn into_output(self, status: std::process::ExitStatus) -> color_eyre::Result<Output> {
        Ok(Output {
            status,
            stdout: read_captured(self.stdout).context("failed to read worker stdout")?,
            stderr: read_captured(self.stderr).context("failed to read worker stderr")?,
        })
    }
}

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
        let captured = CapturedOutput::new()?;
        let (stdout, stderr) = captured.child_stdio()?;
        let mut command = self.configure_command(payload_path.as_ref(), stdout, stderr)?;
        info!(
            target: LOG_TARGET,
            operation = self.request.operation.as_str(),
            payload = %payload_path.display(),
            worker = %self.request.worker,
            "launching worker command"
        );

        let output = self.run_worker(payload_path, &mut command, captured)?;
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

    fn run_worker(
        &self,
        payload_path: TempPath,
        command: &mut Command,
        captured: CapturedOutput,
    ) -> BootstrapResult<Output> {
        let run_result = self.run_command_with_timeout(command, captured);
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

    fn configure_command(
        &self,
        payload_path: &Path,
        stdout: Stdio,
        stderr: Stdio,
    ) -> BootstrapResult<Command> {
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
        // Capture the worker's output in files, not pipes. On Windows,
        // `pg_ctl start` launches the postmaster through a resident
        // `cmd.exe /C` wrapper using `CreateRestrictedProcess`, which passes
        // `bInheritHandles = TRUE` with `STARTF_USESTDHANDLES` taken from
        // `pg_ctl`'s own handles (`pg_ctl.c`). That wrapper lives for the
        // server's lifetime, so it keeps the worker's handles open. Reading a
        // pipe would block until the server stops; a file has no EOF wait.
        // Files also keep a worker that writes more than a pipe buffer from
        // blocking before it exits.
        command.stdout(stdout);
        command.stderr(stderr);
        Ok(command)
    }

    fn run_command_with_timeout(
        &self,
        command: &mut Command,
        captured: CapturedOutput,
    ) -> BootstrapResult<Output> {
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

        // Reap the exit status. The worker writes to files rather than pipes,
        // so this cannot be delayed by a descendant that inherited a handle.
        if timed_out {
            self.handle_timeout(&mut child)?;
        }
        let status = child.wait().context("failed to collect worker output")?;
        let output = captured.into_output(status)?;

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
            // A parent-enforced timeout is the subprocess twin of the
            // in-process `LifecycleTimeout`. Carry the same typed cause, not a
            // generic `WorkerTransientFailure`, so it stays retryable even after
            // a binary-cache hit, exactly as an in-process timeout does.
            return Err(timeout_failure(
                self.request.operation.error_context(),
                self.request.timeout.as_secs_f64(),
                &timeout,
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

    /// Terminates the worker and its descendants on Windows.
    ///
    /// Windows has no `killpg`, so `child.kill()` would leave the worker's
    /// `initdb`/`pg_ctl` grandchildren running and holding the data
    /// directory. Killing the whole tree with `taskkill /T` bounds the wait
    /// and mirrors the Unix process-group kill.
    ///
    /// `taskkill` itself is bounded: a hung helper must not hang the caller
    /// that is already recovering from a timed-out worker. When it fails or
    /// overruns, the worker alone is killed so the caller can still reap it.
    #[cfg(windows)]
    fn terminate_child(child: &mut Child) -> std::io::Result<()> {
        let pid = child.id().to_string();
        let mut taskkill = match std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(taskkill) => taskkill,
            Err(err) => {
                tracing::warn!(
                    pid,
                    reason = "taskkill could not be spawned",
                    error = %err,
                    "falling back to killing the worker without its descendants"
                );
                return child.kill();
            }
        };
        // `taskkill` returns non-zero when no matching process remains, which
        // the worker's own kill covers.
        let wait_outcome = taskkill.wait_timeout(TASKKILL_TIMEOUT).ok().flatten();
        if !wait_outcome.is_some_and(|status| status.success()) {
            let reason = if wait_outcome.is_some() {
                "taskkill reported a non-zero exit"
            } else {
                "taskkill exceeded its deadline"
            };
            tracing::warn!(
                pid,
                reason,
                "taskkill did not confirm the tree kill; reaping and killing the worker directly"
            );
            let _killed = taskkill.kill();
            let _reaped = taskkill.wait();
        }
        match child.try_wait() {
            Ok(Some(_)) => Ok(()),
            Ok(None) => child.kill(),
            Err(err) => Err(err),
        }
    }

    /// Terminates the worker on platforms without process groups.
    #[cfg(not(any(unix, windows)))]
    fn terminate_child(child: &mut Child) -> std::io::Result<()> { child.kill() }

    fn handle_wait_error(mut child: Child, error: std::io::Error) -> BootstrapResult<Output> {
        let kill_result = Self::terminate_child(&mut child);
        // Output was captured to files, so reaping the exit status is all
        // that remains; there is no pipe to drain.
        let wait_result = child.wait();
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
                "additionally failed to reap worker",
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

/// Reads a worker capture file from the start, independent of the write offset.
fn read_captured(mut file: NamedTempFile) -> std::io::Result<Vec<u8>> {
    file.as_file_mut().seek(SeekFrom::Start(0))?;
    let mut buffer = Vec::new();
    file.as_file_mut().read_to_end(&mut buffer)?;
    Ok(buffer)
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

/// Marks a parent-enforced worker timeout with the typed [`LifecycleTimeout`]
/// cause the shared-cluster retry recognises.
///
/// Unlike [`transient_failure`], this uses the same timeout marker the
/// in-process lifecycle uses, so a timeout stays retryable even after a
/// binary-cache hit, where a generic `WorkerTransientFailure` would not be.
fn timeout_failure(context: &'static str, seconds: f64, err: &BootstrapError) -> BootstrapError {
    let kind = err.kind();
    let detail = format!("{err:?}");
    BootstrapError::new(
        kind,
        Report::new(crate::error::LifecycleTimeout { context, seconds }).wrap_err(detail),
    )
}
