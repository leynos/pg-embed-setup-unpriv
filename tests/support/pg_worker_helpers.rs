//! Shared helpers for invoking the `pg_worker` binary in tests.

use std::{ffi::OsString, process::Command};

use color_eyre::eyre::Result;
use pgtestkit::test_support::{is_nextest_run, resolve_test_binary};

/// Returns the `pg_worker` binary path if this test run provides one.
///
/// Resolution prefers the running test harness: under nextest an archive run
/// uses `NEXTEST_BIN_EXE_pg_worker` from the extracted target directory, while
/// an ordinary Cargo run falls back to the compile-time
/// `CARGO_BIN_EXE_pg_worker` value. A nextest run never falls back to that
/// compile-time value, so a missing archive binary is reported rather than
/// hidden by a stale build-tree copy.
pub fn pg_worker_binary() -> Option<OsString> {
    resolve_test_binary("pg_worker", option_env!("CARGO_BIN_EXE_pg_worker"))
}

/// Runs the `pg_worker` binary with the given arguments.
///
/// Returns the command output on success, or `None` if the binary path is
/// unavailable. Returns an error if the command fails to execute (not to be
/// confused with the command returning a non-zero exit code, which is expected
/// for error tests).
///
/// Only ordinary Cargo runs may omit the binary. A missing nextest path
/// must fail even when a filter excludes the binary availability test.
pub fn run_pg_worker(args: &[&str]) -> Result<Option<std::process::Output>> {
    let Some(binary) = pg_worker_binary() else {
        color_eyre::eyre::ensure!(
            !is_nextest_run(),
            "nextest did not supply NEXTEST_BIN_EXE_pg_worker"
        );
        return Ok(None);
    };

    let output = Command::new(binary).args(args).output()?;
    Ok(Some(output))
}
