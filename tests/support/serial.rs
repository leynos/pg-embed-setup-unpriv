//! Serialization guard shared by behavioural test suites.
//!
//! The guard serializes scenarios that share cluster directories and the
//! PostgreSQL binary cache. Environment configuration is injected into each
//! call, so the guard no longer orders an environment mutex.

#[cfg(unix)]
use std::fs::OpenOptions;
#[cfg(unix)]
use std::os::unix::io::AsRawFd;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::time::{Duration, Instant};
use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
};

use rstest::fixture;

#[cfg(not(unix))]
#[path = "serial/non_unix.rs"]
mod non_unix;

static SCENARIO_MUTEX: std::sync::LazyLock<Mutex<()>> = std::sync::LazyLock::new(|| Mutex::new(()));

#[cfg(unix)]
type ProcessLock = std::fs::File;

#[cfg(not(unix))]
pub use non_unix::ProcessLock;

#[derive(Debug)]
#[must_use = "Hold this guard for the duration of the serialized scenario"]
pub struct ScenarioSerialGuard {
    _guard: MutexGuard<'static, ()>,
    _lock_file: ProcessLock,
}

#[derive(Debug)]
#[must_use = "Hold this guard for the duration of the serialized scenario"]
pub struct ScenarioLocalGuard {
    _guard: MutexGuard<'static, ()>,
}

/// Provides a serialization guard for behavioural test scenarios.
///
/// Acquires a global mutex to ensure that scenarios relying on shared state
/// (such as process environment variables or singleton resources) execute
/// serially, preventing cross-test interference. A cross-process lock is also
/// acquired so independent test binaries coordinate access to the shared
/// `PostgreSQL` cache and installation directories.
///
/// # Behaviour
///
/// - Acquires the global `SCENARIO_MUTEX` and wraps the guard.
/// - If the mutex is poisoned (a previous test panicked whilst holding the lock), the poison is
///   cleared and execution continues.
/// - The guard is automatically released when dropped at the end of the test.
///
/// # Examples
///
/// ```rust,ignore
/// use rstest::rstest;
/// use tests::support::serial::{serial_guard, ScenarioSerialGuard};
///
/// #[rstest]
/// fn my_scenario(serial_guard: ScenarioSerialGuard) {
///     let _guard = serial_guard;
///     // Test code that mutates shared state
/// }
/// ```
#[fixture]
pub fn serial_guard() -> ScenarioSerialGuard {
    let lock_file = acquire_process_lock();
    let guard = acquire_scenario_guard();
    ScenarioSerialGuard {
        _guard: guard,
        _lock_file: lock_file,
    }
}

/// Provides a local-only serialization guard for behavioural scenarios.
///
/// Use this guard when a test only needs in-process serialization (for example,
/// it uses sandboxed directories) and does not require a cross-process file
/// lock.
///
/// # Behaviour
///
/// - Acquires the global `SCENARIO_MUTEX` and wraps the guard.
/// - If the mutex is poisoned (a previous test panicked whilst holding the lock), the poison is
///   cleared and execution continues.
/// - The guard is automatically released when dropped at the end of the test.
///
/// # Examples
///
/// ```rust,ignore
/// use rstest::rstest;
/// use tests::support::serial::{local_serial_guard, ScenarioLocalGuard};
///
/// #[rstest]
/// fn my_scenario(local_serial_guard: ScenarioLocalGuard) {
///     let _guard = local_serial_guard;
///     // Test code that uses sandboxed directories
/// }
/// ```
#[fixture]
pub fn local_serial_guard() -> ScenarioLocalGuard {
    let guard = acquire_scenario_guard();
    ScenarioLocalGuard { _guard: guard }
}

fn acquire_scenario_guard() -> MutexGuard<'static, ()> {
    SCENARIO_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A scenario-lock wait shorter than this is scheduler jitter rather than
/// queueing, and reporting it would bury the waits that matter.
#[cfg(unix)]
const SLOW_LOCK_WAIT_THRESHOLD: Duration = Duration::from_secs(1);

/// Return the diagnostic for a completed scenario-lock wait worth reporting.
///
/// nextest stops the `slow-timeout` clock while a test waits for a slot in the
/// `serial` test group, but it keeps counting while the test blocks in
/// `flock`. Reporting a completed wait separately is what lets a timeout show
/// lock queueing rather than only cluster work.
///
/// The call site starts the clock immediately before `flock` and reaches this
/// function only after `flock` returns. A test that nextest terminates while
/// it is still blocked therefore emits nothing, so an absent diagnostic does
/// not mean the test never waited.
///
/// # Examples
///
/// ```rust,ignore
/// assert!(slow_lock_wait_message(Path::new("scenario.lock"), Duration::from_millis(20)).is_none());
/// assert!(slow_lock_wait_message(Path::new("scenario.lock"), Duration::from_secs(2)).is_some());
/// ```
#[cfg(unix)]
fn slow_lock_wait_message(lock_path: &Path, waited: Duration) -> Option<String> {
    (waited >= SLOW_LOCK_WAIT_THRESHOLD).then(|| {
        format!(
            "scenario lock wait at {} completed after {waited:?}; runtime lock waiting counts \
             against nextest slow-timeout, unlike waiting for the serial test-group slot",
            lock_path.display()
        )
    })
}

/// Write a completed-wait diagnostic to nextest's captured standard error.
#[cfg(unix)]
#[expect(
    clippy::print_stderr,
    reason = "the completed wait must reach nextest's captured test output; these binaries \
              install no tracing subscriber, so an event would lose the diagnostic"
)]
fn report_slow_lock_wait(message: &str) { eprintln!("{message}") }

/// Open, but do not lock, the scenario lock file.
#[cfg(unix)]
fn open_scenario_lock(lock_path: &Path) -> ProcessLock {
    let open_result = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path);
    match open_result {
        Ok(file) => file,
        Err(err) => panic!(
            "failed to open scenario lock file at {}: {err}",
            lock_path.display()
        ),
    }
}

/// Take the lock, measuring the blocked wait with the supplied clock.
///
/// `now` is read immediately before `flock` and again once it returns, so
/// a caller can pass a deterministic clock and check the measured wait
/// without blocking for a second. [`acquire_process_lock`] is the only
/// production caller and passes [`Instant::now`]; keeping the measurement
/// here leaves that edge responsible for the path and the report.
#[cfg(unix)]
fn acquire_locked_file(
    lock_path: &Path,
    mut now: impl FnMut() -> Instant,
) -> (ProcessLock, Duration) {
    let lock_file = open_scenario_lock(lock_path);
    let started = now();
    // SAFETY: The file descriptor obtained from `lock_file.as_raw_fd()` is valid
    // because `lock_file` was opened via `OpenOptions::open` and remains owned by
    // this scope until after the `flock` call completes. No other code moves or
    // closes the descriptor while this block runs. The `libc::flock` syscall
    // operates on the OS-level file descriptor and does not access Rust memory,
    // so there are no data-race concerns from Rust's perspective.
    let result = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX) };
    let waited = now().saturating_duration_since(started);
    assert!(
        result == 0,
        "failed to acquire scenario lock at {}: {}",
        lock_path.display(),
        std::io::Error::last_os_error()
    );
    (lock_file, waited)
}

/// Take the cross-process scenario lock, reporting a completed slow wait.
///
/// The lock file lives in `CARGO_TARGET_DIR`, so a caller that sets that
/// variable to an isolated directory gets a lock nothing else contends
/// for. `tests/scenario_lock_wait.rs` holds the lock while a child
/// process blocks in `flock`, exercising the diagnostic through the real
/// acquisition path rather than only its formatter.
#[cfg(unix)]
pub fn acquire_process_lock() -> ProcessLock {
    let target_dir =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    acquire_process_lock_at(&target_dir)
}

/// Takes the cross-process scenario lock under an explicit target directory.
///
/// Prefer this over [`acquire_process_lock`] in tests: it selects the lock
/// without changing the process environment.
#[cfg(unix)]
pub fn acquire_process_lock_at(target_dir: &Path) -> ProcessLock {
    if let Err(err) = std::fs::create_dir_all(target_dir) {
        panic!(
            "failed to create target dir for scenario lock at {}: {err}",
            target_dir.display()
        );
    }
    let lock_path = target_dir.join("pg-embed-setup-unpriv.serial.lock");
    let (lock_file, waited) = acquire_locked_file(&lock_path, Instant::now);
    if let Some(message) = slow_lock_wait_message(&lock_path, waited) {
        report_slow_lock_wait(&message);
    }
    lock_file
}

#[cfg(not(unix))]
pub fn acquire_process_lock() -> ProcessLock { non_unix::acquire_process_lock() }

/// Non-Unix variant of [`acquire_process_lock_at`].
///
/// Only the Unix-only `scenario_lock_wait` test selects an explicit target
/// directory, so a Windows test binary never calls this; it exists to keep the
/// public shape identical across platforms.
#[cfg(not(unix))]
#[expect(
    dead_code,
    reason = "the sole caller, scenario_lock_wait, is Unix-only"
)]
pub fn acquire_process_lock_at(target_dir: &Path) -> ProcessLock {
    non_unix::acquire_process_lock_at(target_dir)
}

#[cfg(test)]
mod tests {
    //! Unit tests for scenario serialization guards.

    #[cfg(unix)]
    use rstest::rstest;

    use super::*;

    #[test]
    fn serial_guard_is_not_reentrant() {
        let guard = serial_guard();
        assert!(SCENARIO_MUTEX.try_lock().is_err());
        drop(guard);
        let reacquired = SCENARIO_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(reacquired);
    }

    #[cfg(unix)]
    #[rstest]
    #[case::just_below(
        SLOW_LOCK_WAIT_THRESHOLD
            .checked_sub(Duration::from_millis(1))
            .expect("a one-second threshold is larger than one millisecond"),
        false
    )]
    #[case::at_the_threshold(SLOW_LOCK_WAIT_THRESHOLD, true)]
    #[case::well_above(Duration::from_secs(42), true)]
    fn a_lock_wait_is_reported_from_the_threshold(
        #[case] waited: Duration,
        #[case] is_reported: bool,
    ) {
        let message = slow_lock_wait_message(Path::new("scenario.lock"), waited);
        assert_eq!(
            message.is_some(),
            is_reported,
            "unexpected report decision for {waited:?}: {message:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_long_lock_wait_names_the_path_and_duration() {
        let lock_path = Path::new("target/pg-embed-setup-unpriv.serial.lock");
        let waited = Duration::from_secs(42) + Duration::from_millis(250);
        let message =
            slow_lock_wait_message(lock_path, waited).expect("a 42 s wait must be reported");

        assert!(
            message.contains(&lock_path.display().to_string()),
            "the message must name the lock file: {message}"
        );
        assert!(
            message.contains(&format!("{waited:?}")),
            "the message must state the duration: {message}"
        );
    }

    /// A supplied clock, not the wall clock, decides the measured wait.
    ///
    /// The deterministic readings make the measurement observable without
    /// blocking for a second, so the reported duration is pinned to what
    /// `flock` was told to measure rather than to how long the test ran.
    #[cfg(unix)]
    #[test]
    fn a_lock_acquisition_measures_its_wait_with_the_clock_it_is_given() {
        let dir = std::env::temp_dir().join(format!("pg-lock-clock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create the clock test directory");
        let lock_path = dir.join("scenario.lock");

        let started = Instant::now();
        let mut readings = [started, started + Duration::from_secs(3)].into_iter();
        let (lock, waited) = acquire_locked_file(&lock_path, || {
            readings
                .next()
                .expect("the acquisition reads the clock exactly twice")
        });

        drop(lock);
        std::fs::remove_dir_all(&dir).expect("remove the clock test directory");
        assert_eq!(waited, Duration::from_secs(3));
    }

    #[cfg(unix)]
    #[rstest]
    #[expect(
        clippy::let_underscore_must_use,
        reason = "best-effort cleanup where errors are intentionally ignored"
    )]
    fn acquire_process_lock_places_lock_file_in_cargo_target_dir(
        serial_guard: ScenarioSerialGuard,
    ) {
        use std::{env, fs};

        let _guard = serial_guard;

        let tmp_dir = env::temp_dir().join("pg_scenario_lock_test");
        // Best-effort cleanup of any previous test run; errors are expected if
        // the directory does not exist.
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir)
            .expect("failed to create temporary CARGO_TARGET_DIR for acquire_process_lock test");

        let _lock = acquire_process_lock_at(&tmp_dir);

        let entries: Vec<_> = fs::read_dir(&tmp_dir)
            .expect("failed to read temporary CARGO_TARGET_DIR for acquire_process_lock test")
            .collect();
        assert!(
            !entries.is_empty(),
            "expected acquire_process_lock to create a lock file in {tmp_dir:?}, but directory \
             was empty"
        );

        // Best-effort cleanup; errors are non-fatal in test teardown.
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
