//! Supervised child runner for the template lock conformance tests.
//!
//! Scenarios that could block under a defective lock adapter re-execute this
//! test binary in a child process. The parent polls `try_wait` to an absolute
//! deadline, and a guard kills and reaps the child on every exit path.

use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// Environment variable marking a child launched by a conformance parent.
pub(super) const CHILD_MARKER: &str = "PG_EMBED_TEMPLATE_LOCK_CHILD";

/// Prefix of the line a child prints once it actually runs its scenario.
const CHILD_REPORT: &str = "TEMPLATE-LOCK-CHILD:";

/// Absolute deadline for a supervised child, including process startup.
const CHILD_TIMEOUT: Duration = Duration::from_secs(60);

/// Reports that a child entered its named scenario.
///
/// An unmatched libtest filter runs zero tests and still exits successfully, so
/// the parent requires this marker instead of trusting the exit status alone.
pub(super) fn report_child_start(test_name: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{CHILD_REPORT} {test_name}").expect("write the child marker");
    out.flush().expect("flush the child marker");
}

/// Runs one ignored child test and requires it to run and exit successfully.
pub(super) fn run_supervised_child(test_name: &str) {
    let exe = std::env::current_exe().expect("resolve the test binary");
    let mut child = Command::new(exe)
        .args([
            "--exact",
            test_name,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_MARKER, "1")
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn the supervised child");
    let stdout = child.stdout.take().expect("child has captured stdout");
    let reader = thread::spawn(move || {
        let mut output = String::new();
        std::io::BufReader::new(stdout)
            .read_to_string(&mut output)
            .map(|_| output)
    });
    let mut guard = ChildGuard {
        child,
        name: test_name.to_owned(),
    };
    let deadline = Instant::now() + CHILD_TIMEOUT;
    loop {
        match guard.child.try_wait() {
            Ok(Some(status)) => {
                let output = reader
                    .join()
                    .expect("the child output reader should join")
                    .expect("the child output should be readable");
                assert!(
                    status.success(),
                    "supervised child {test_name} failed with {status}; output: {output}"
                );
                let short_name = test_name.rsplit("::").next().unwrap_or(test_name);
                let marker = format!("{CHILD_REPORT} {short_name}");
                assert!(
                    output.contains(&marker),
                    "supervised child {test_name} did not report that it ran; output: {output}"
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

#[cfg(test)]
mod tests {
    //! Negative control for the child-run marker.

    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::run_supervised_child;

    #[test]
    fn unmatched_child_selector_is_rejected() {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            run_supervised_child("no-such-conformance-child");
        }));
        assert!(
            outcome.is_err(),
            "an unmatched child selector must fail the supervisor"
        );
    }
}
