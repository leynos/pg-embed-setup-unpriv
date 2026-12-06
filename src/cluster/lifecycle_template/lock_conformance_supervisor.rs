//! Supervised child runner for the template lock conformance tests.
//!
//! Scenarios that could block under a defective lock adapter re-execute this
//! test binary in a child process. The parent polls `try_wait` to an absolute
//! deadline, and a guard kills and reaps the child on every exit path.

use std::{
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

/// Environment variable marking a child launched by a conformance parent.
pub(super) const CHILD_MARKER: &str = "PG_EMBED_TEMPLATE_LOCK_CHILD";

/// Absolute deadline for a supervised child, including process startup.
const CHILD_TIMEOUT: Duration = Duration::from_secs(60);

/// Runs one ignored child test and requires it to exit successfully.
pub(super) fn run_supervised_child(test_name: &str) {
    let exe = std::env::current_exe().expect("resolve the test binary");
    let child = Command::new(exe)
        .args([
            "--exact",
            test_name,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_MARKER, "1")
        .spawn()
        .expect("spawn the supervised child");
    let mut guard = ChildGuard {
        child,
        name: test_name.to_owned(),
    };
    let deadline = Instant::now() + CHILD_TIMEOUT;
    loop {
        match guard.child.try_wait() {
            Ok(Some(status)) => {
                assert!(
                    status.success(),
                    "supervised child {test_name} failed with {status}"
                );
                return;
            }
            Ok(None) => {}
            Err(error) => panic!("failed to poll supervised child {test_name}: {error}"),
        }
        assert!(
            Instant::now() < deadline,
            "supervised child {test_name} exceeded {CHILD_TIMEOUT:?}"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

/// Owns a supervised child and guarantees kill and reap on every exit path.
struct ChildGuard {
    child: Child,
    name: String,
}

impl Drop for ChildGuard {
    #[expect(
        clippy::print_stderr,
        reason = "cleanup diagnostics must reach the test output; the test binary installs no \
                  tracing subscriber"
    )]
    fn drop(&mut self) {
        match self.child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                if let Err(error) = self.child.kill() {
                    eprintln!("failed to kill supervised child {}: {error}", self.name);
                }
            }
            Err(error) => {
                eprintln!("failed to query supervised child {}: {error}", self.name);
            }
        }
        if let Err(error) = self.child.wait() {
            eprintln!("failed to reap supervised child {}: {error}", self.name);
        }
    }
}
