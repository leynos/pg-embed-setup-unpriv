//! Integration test for `ClusterHandle::register_shutdown_on_exit()`.
//!
//! Verifies that the shutdown hook can be registered successfully on a running
//! cluster. End-to-end process lifecycle verification is in
//! `shutdown_hook_lifecycle.rs`.
#![cfg(any(unix, windows))]

#[path = "support/cluster_skip.rs"]
mod cluster_skip;
#[path = "support/serial.rs"]
mod serial;
#[path = "support/skip.rs"]
mod skip;

use cluster_skip::cluster_skip_message;
use color_eyre::eyre::{Result, ensure};
use pg_embedded_setup_unpriv::TestCluster;
use rstest::rstest;
use serial::{ScenarioSerialGuard, serial_guard};
use tracing::warn;

/// Returns `true` if the error should cause a soft skip rather than a hard
/// failure.
fn should_skip(message: &str, debug: &str) -> bool {
    cluster_skip_message(message, Some(debug)).is_some()
        || debug.contains("another server might be running")
        || debug.contains("exists but is not empty")
}

/// Reports a phase boundary on stdout, which nextest prints when a test times
/// out.
///
/// This test once timed out with no indication of where it was stuck. The
/// markers make the last phase reached visible without a debugger.
fn phase(started: std::time::Instant, name: &str) {
    println!("PHASE {name} after {:?}", started.elapsed());
}

/// Verifies that `register_shutdown_on_exit()` succeeds for a running cluster
/// created via `new_split()`, including idempotent re-registration.
#[rstest]
fn register_shutdown_on_exit_succeeds_for_running_cluster(
    serial_guard: ScenarioSerialGuard,
) -> Result<()> {
    let started = std::time::Instant::now();
    let _guard = serial_guard;
    phase(started, "serial guard acquired");
    let (handle, guard) = match create_cluster() {
        Ok(pair) => pair,
        Err(SkipOrFail::Skip(reason)) => {
            warn!("SKIP: {reason}");
            return Ok(());
        }
        Err(SkipOrFail::Fail(err)) => return Err(err),
    };
    phase(started, "cluster created");

    ensure!(
        handle.register_shutdown_on_exit().is_ok(),
        "register_shutdown_on_exit should succeed"
    );
    phase(started, "shutdown hook registered");

    // Second call should also succeed (idempotent).
    ensure!(
        handle.register_shutdown_on_exit().is_ok(),
        "idempotent call should succeed"
    );
    phase(started, "shutdown hook re-registered");

    drop(guard);
    phase(started, "guard dropped");
    Ok(())
}

/// Distinguishes soft-skip conditions from real failures.
enum SkipOrFail {
    /// Known environment limitation — test should be skipped.
    Skip(String),
    /// Unexpected error — test should fail.
    Fail(color_eyre::eyre::Report),
}

/// Creates a cluster, returning `SkipOrFail::Skip` when the environment cannot
/// support cluster creation, and `SkipOrFail::Fail` for unexpected errors.
fn create_cluster() -> std::result::Result<
    (
        pg_embedded_setup_unpriv::ClusterHandle,
        pg_embedded_setup_unpriv::ClusterGuard,
    ),
    SkipOrFail,
> {
    TestCluster::new_split_with_env(std::sync::Arc::new(
        pg_embedded_setup_unpriv::test_support::injected_env(),
    ))
    .map_err(|err| {
        let message = err.to_string();
        let debug = format!("{err:?}");
        if should_skip(&message, &debug) {
            SkipOrFail::Skip(message)
        } else {
            SkipOrFail::Fail(err.into())
        }
    })
}
