//! Process-exit hook that stops the `PostgreSQL` postmaster on `atexit`.
//!
//! Shared test clusters use [`std::mem::forget`] on the [`ClusterGuard`](super::ClusterGuard)
//! to keep the cluster alive for the process lifetime. This prevents `Drop`
//! from running, leaving the postmaster orphaned after the test binary exits.
//!
//! This module provides [`register_shutdown_hook`], which stores cluster
//! metadata in a registration slot and registers an `extern "C"` callback via
//! [`libc::atexit`]. When the process exits, the callback reads the
//! postmaster PID from disk, asks the platform to stop it, polls for exit, and
//! escalates to forceful termination if the timeout elapses.
//!
//! The slot's reserve, wait, publish and rollback protocol lives in
//! [`coordinator`], so the Loom models exercise the same transitions as
//! production rather than a test-only copy.

use std::time::Duration;

use platform::{
    force_shutdown,
    postmaster_process_is_running as platform_postmaster_process_is_running,
    prepare_process_exit_failsafe,
    request_shutdown,
};
use postgresql_embedded::Settings;

use crate::{CleanupMode, error::BootstrapResult};

mod cleanup;
mod coordinator;
mod pidfile;
mod platform;
use coordinator::{RegisterOutcome, RegistrationEffects, SnapshotState, StdRegistrationSync};
use pidfile::read_postmaster_process_from_dir;
#[cfg(any(doc, test, feature = "cluster-unit-tests", feature = "dev-worker"))]
pub use pidfile::{
    PostmasterPid,
    PostmasterProcess,
    postmaster_process_is_running,
    process_is_running,
    read_postmaster_pid,
    read_postmaster_process,
};

/// State captured at registration time and read by the atexit callback.
struct RegisteredShutdownState {
    settings: Settings,
    shutdown_timeout: Duration,
    cleanup_mode: CleanupMode,
    _exit_failsafe: platform::ProcessExitFailsafe,
}

/// Registration slot for the singleton process-exit hook.
///
/// Uses an explicit state machine rather than `OnceLock` so registration can
/// be rolled back if preflight or `libc::atexit` registration fails, avoiding a
/// poisoned state where subsequent calls silently no-op.
static SHUTDOWN_SLOT: StdRegistrationSync<Box<RegisteredShutdownState>> =
    StdRegistrationSync::new();

/// Polling interval when waiting for the postmaster to exit after SIGTERM.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Grace period after SIGKILL before proceeding to cleanup.
const POST_SIGKILL_GRACE: Duration = Duration::from_millis(100);

/// Registers an atexit hook that will stop the `PostgreSQL` postmaster on
/// process exit.
///
/// The hook is registered at most once per process. Concurrent callers wait
/// for an in-flight registration: after a success they observe the published
/// registration, and after a failure one of them takes over. Calls after a
/// successful registration are idempotent no-ops and return `Ok(())` without
/// rebuilding the shutdown state.
///
/// Preflight (reading the postmaster PID file) and callback installation run
/// outside the slot lock. If either step fails, or the build unwinds, the
/// reservation is released and a later caller can retry. A callback that was
/// already installed successfully is never installed a second time.
///
/// Process exit while registration is in progress, while the slot lock is
/// held, or while the state is being published is not supported. The exit
/// callback yields no work only when the slot is busy or has not published a
/// registration; the coordinator can publish and unlock the slot before
/// registration returns, so a callback racing publication may observe the
/// registered state. `abort`, forced termination and `_exit` paths that skip
/// `atexit` handlers are also outside the contract.
///
/// # Errors
///
/// Returns an error if the postmaster PID file is malformed or unreadable, or
/// if `libc::atexit` reports failure (non-zero return).
pub(super) fn register_shutdown_hook(
    settings: Settings,
    shutdown_timeout: Duration,
    cleanup_mode: CleanupMode,
) -> BootstrapResult<()> {
    let effects = ProductionRegistrationEffects {
        settings,
        shutdown_timeout,
        cleanup_mode,
    };

    match coordinator::register(&SHUTDOWN_SLOT, &effects)? {
        RegisterOutcome::Registered => {
            log_registration_success();
            Ok(())
        }
        RegisterOutcome::AlreadyRegistered => {
            log_already_registered();
            Ok(())
        }
    }
}

/// Production effects for the process-exit shutdown hook.
struct ProductionRegistrationEffects {
    settings: Settings,
    shutdown_timeout: Duration,
    cleanup_mode: CleanupMode,
}

impl RegistrationEffects for ProductionRegistrationEffects {
    type Preflight = Option<platform::PostmasterProcess>;
    type Value = Box<RegisteredShutdownState>;
    type Error = crate::error::BootstrapError;

    fn preflight(&self) -> Result<Self::Preflight, Self::Error> {
        read_postmaster_process_from_dir(&self.settings.data_dir)
    }

    fn install_callback(&self) -> Result<(), Self::Error> { register_atexit() }

    fn prepare_failsafe(
        &self,
        postmaster_process: Self::Preflight,
    ) -> Result<Self::Value, Self::Error> {
        Ok(Box::new(RegisteredShutdownState {
            settings: self.settings.clone(),
            shutdown_timeout: self.shutdown_timeout,
            cleanup_mode: self.cleanup_mode,
            _exit_failsafe: prepare_process_exit_failsafe(postmaster_process),
        }))
    }
}

#[cfg(all(test, any(unix, feature = "cluster-unit-tests")))]
fn reset_shutdown_registration_for_tests() { coordinator::reset_for_tests(&SHUTDOWN_SLOT); }

/// Logs that a duplicate registration was skipped.
fn log_already_registered() {
    tracing::debug!(
        target: crate::observability::LOG_TARGET,
        "shutdown hook already registered; skipping duplicate registration"
    );
}

/// Logs a successful hook registration.
fn log_registration_success() {
    tracing::debug!(
        target: crate::observability::LOG_TARGET,
        "registered atexit shutdown hook for PostgreSQL postmaster"
    );
}

/// Calls `libc::atexit` to register the shutdown callback.
fn register_atexit() -> BootstrapResult<()> {
    // SAFETY: `shutdown_callback` is an `extern "C"` function with no parameters
    // and no return value, matching the signature required by `atexit(3)`.
    // The function accesses only the `SHUTDOWN_STATE` static which is
    // initialized above and remains valid for the lifetime of the process.
    let rc = unsafe { libc::atexit(shutdown_callback) };
    if rc != 0 {
        return Err(color_eyre::eyre::eyre!("libc::atexit registration failed (rc={rc})").into());
    }
    Ok(())
}

/// Callback invoked by the C runtime during process exit.
///
/// Reads the postmaster PID from disk, asks the platform to terminate it, and
/// escalates to forceful termination if the configured timeout expires.
extern "C" fn shutdown_callback() {
    let Some(work) = shutdown_work() else {
        return;
    };

    let process = match read_postmaster_process_from_dir(&work.settings.data_dir) {
        Ok(Some(process)) => process,
        Ok(None) => {
            // PID file missing — cluster already stopped or was never started.
            cleanup::best_effort_cleanup(&work);
            return;
        }
        Err(err) => {
            tracing::warn!(
                target: crate::observability::LOG_TARGET,
                %err,
                "failed to read postmaster process during shutdown callback"
            );
            return;
        }
    };

    if !postmaster_process_is_running_for_shutdown(process) {
        cleanup::best_effort_cleanup(&work);
        return;
    }

    stop_postmaster(process, &work);
    cleanup::best_effort_cleanup(&work);
}

/// Returns callback work without blocking inside the `atexit` handler.
fn shutdown_work() -> Option<ShutdownWork> {
    let snapshot =
        coordinator::snapshot(&SHUTDOWN_SLOT, |state, _callback_installed| ShutdownWork {
            settings: state.settings.clone(),
            shutdown_timeout: state.shutdown_timeout,
            cleanup_mode: state.cleanup_mode,
        });

    if snapshot.recovered_poison {
        tracing::warn!(
            target: crate::observability::LOG_TARGET,
            "shutdown state mutex was poisoned; continuing shutdown cleanup"
        );
    }

    match snapshot.state {
        SnapshotState::Published(work) => Some(work),
        SnapshotState::Busy | SnapshotState::NotPublished => None,
    }
}

/// Data needed by the atexit callback after releasing the global mutex.
struct ShutdownWork {
    settings: Settings,
    shutdown_timeout: Duration,
    cleanup_mode: CleanupMode,
}

/// Requests postmaster shutdown and escalates on timeout.
fn stop_postmaster(process: platform::PostmasterProcess, state: &ShutdownWork) {
    request_shutdown(process);

    if wait_for_exit(process, state.shutdown_timeout) {
        return;
    }

    // Timeout expired — escalate to forceful platform termination.
    tracing::warn!(
        target: crate::observability::LOG_TARGET,
        timeout_ms = state.shutdown_timeout.as_millis(),
        "postmaster did not exit before shutdown-hook timeout; escalating to forceful termination"
    );
    force_shutdown(process);
    std::thread::sleep(POST_SIGKILL_GRACE);
}

/// Polls until the process exits or the timeout elapses.
///
/// Returns `true` if the process exited within the timeout.
fn wait_for_exit(process: platform::PostmasterProcess, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if !postmaster_process_is_running_for_shutdown(process) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

fn postmaster_process_is_running_for_shutdown(process: platform::PostmasterProcess) -> bool {
    platform_postmaster_process_is_running(process).unwrap_or_else(|err| {
        tracing::warn!(
            target: crate::observability::LOG_TARGET,
            %err,
            "failed to probe postmaster process during shutdown"
        );
        true
    })
}

#[cfg(all(test, feature = "cluster-unit-tests"))]
#[path = "coordinator_tests.rs"]
mod coordinator_tests;
#[cfg(all(test, feature = "loom-tests"))]
mod loom_tests;
#[cfg(all(test, feature = "cluster-unit-tests"))]
mod tests;

#[cfg(all(test, unix))]
#[path = "exit_hook_tests.rs"]
mod exit_hook_tests;
