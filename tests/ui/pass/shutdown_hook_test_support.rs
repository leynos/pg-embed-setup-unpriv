//! Compile-time fixture for the shutdown-hook public test surface.
//!
//! `tests/ui.rs` includes this as a module of the `ui` integration test on
//! every platform, so the exported `PostmasterPid`, `process_is_running` and
//! `read_postmaster_pid` stay reachable from a consumer crate.

use std::path::Path;

use pg_embedded_setup_unpriv::test_support::{
    PostmasterPid,
    process_is_running,
    read_postmaster_pid,
};

/// Exercises the public test-support signatures against a missing PID file.
///
/// # Errors
///
/// Returns an error when the PID file cannot be read, the process probe fails,
/// or an absent file or PID zero is reported as a live postmaster.
pub fn verify_surface() -> Result<(), Box<dyn std::error::Error>> {
    let missing_pid =
        read_postmaster_pid(Path::new("target/nonexistent-shutdown-hook-ui-fixture"))?;
    if missing_pid.is_some() {
        return Err("a missing PID file reported a postmaster PID".into());
    }

    let zero_pid: PostmasterPid = 0;
    if process_is_running(zero_pid)? {
        return Err("PID zero reported a running process".into());
    }
    Ok(())
}
