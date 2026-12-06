//! Native conformance tests for the production template lock adapter.
//!
//! The Loom models replace `StdTemplateLocks` with a Loom-tracked map. These
//! tests exercise the real adapter through the same observable contract:
//! stable per-name lock identity, same-name exclusion, release before user
//! setup, release after errors and unwinds, and independence across names.
//!
//! Scenarios that could block under a defective adapter run in a supervised
//! child process, so the test runner can kill and report them rather than
//! hanging the suite.

use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    process::{Child, Command},
    sync::{
        Arc,
        Mutex,
        TryLockError,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use color_eyre::eyre::eyre;
use dashmap::{DashMap, try_result::TryResult};
use rstest::rstest;
use serial_test::serial;

use super::{
    STD_TEMPLATE_LOCKS,
    StdTemplateLocks,
    TEMPLATE_LOCKS,
    TemplateCreationOps,
    TemplateLockOps,
    ensure_template_exists_with_lock,
};
use crate::error::{BootstrapError, BootstrapResult};

/// Environment variable marking a child launched by a conformance parent.
const CHILD_MARKER: &str = "PG_EMBED_TEMPLATE_LOCK_CHILD";

/// The ignored handshake case the parent re-executes.
const CHILD_HANDSHAKE: &str =
    "cluster::lifecycle_template::lock_conformance_tests::child_distinct_name_handshake";

/// The ignored nested-acquisition case the parent re-executes.
const CHILD_NESTED: &str =
    "cluster::lifecycle_template::lock_conformance_tests::child_nested_different_name_acquisition";

/// Absolute deadline for a supervised child, including process startup.
const CHILD_TIMEOUT: Duration = Duration::from_secs(60);

/// Watchdog for one channel handshake inside a child.
const CHILD_WATCHDOG: Duration = Duration::from_secs(30);

/// Counter that keeps registry names unique within one test process.
static NEXT_NAME: AtomicUsize = AtomicUsize::new(0);

fn unique_name(label: &str) -> String {
    let sequence = NEXT_NAME.fetch_add(1, Ordering::Relaxed);
    format!("lock-conformance-{label}-{}-{sequence}", std::process::id())
}

fn registry() -> &'static DashMap<String, Arc<Mutex<()>>> {
    TEMPLATE_LOCKS.get_or_init(DashMap::new)
}

fn fake_error(message: &str) -> BootstrapError { eyre!("{message}").into() }

/// Returns the held entry, proving no registry guard is held during setup.
///
/// Tests that insert entries share the `template_lock_registry` serial key, so
/// a sibling test cannot hold the same shard while this probe runs. The bounded
/// retry remains a defensive fallback, while a guard the adapter holds across
/// the whole setup callback keeps reporting `Locked` and fails the probe.
fn probe_held_entry(name: &str) -> Arc<Mutex<()>> {
    let entry = present_entry(name);
    assert!(
        matches!(entry.try_lock(), Err(TryLockError::WouldBlock)),
        "the same-name lock for {name} must be held during the operation"
    );
    entry
}

fn present_entry(name: &str) -> Arc<Mutex<()>> {
    for _ in 0..64 {
        match registry().try_get(name) {
            TryResult::Present(entry) => return entry.value().clone(),
            TryResult::Absent => panic!("the provider must insert a lock entry for {name}"),
            TryResult::Locked => thread::yield_now(),
        }
    }
    panic!("the registry entry guard for {name} is held during user setup")
}

fn assert_lock_free(name: &str) {
    let entry = match registry().get(name) {
        Some(entry) => entry.value().clone(),
        None => panic!("the provider must have created a lock entry for {name}"),
    };
    match entry.try_lock() {
        Ok(_) => {}
        Err(TryLockError::Poisoned(_)) => {
            panic!("the per-name lock for {name} was poisoned on a non-panic path")
        }
        Err(TryLockError::WouldBlock) => panic!("the per-name lock for {name} is still held"),
    }
}

fn assert_lock_not_blocked(name: &str) {
    let entry = match registry().get(name) {
        Some(entry) => entry.value().clone(),
        None => panic!("the provider must have created a lock entry for {name}"),
    };
    match entry.try_lock() {
        Ok(_) | Err(TryLockError::Poisoned(_)) => {}
        Err(TryLockError::WouldBlock) => panic!("the per-name lock for {name} is still held"),
    }
}

#[test]
#[serial(template_lock_registry)]
fn provider_reuses_one_lock_per_template_name() {
    let name = unique_name("identity");
    let first = STD_TEMPLATE_LOCKS.with_template_lock(&name, || probe_held_entry(&name));
    let fresh = StdTemplateLocks;
    let second = fresh.with_template_lock(&name, || probe_held_entry(&name));
    assert!(
        Arc::ptr_eq(&first, &second),
        "both provider values must resolve the same per-name lock"
    );
}

#[test]
#[serial(template_lock_registry)]
fn setup_panic_releases_lock_and_later_callers_recover() {
    let name = unique_name("panic");
    let created = Cell::new(false);
    let setup_calls = Cell::new(0);
    let result = catch_unwind(AssertUnwindSafe(|| {
        ensure_template_exists_with_lock(
            &STD_TEMPLATE_LOCKS,
            &name,
            TemplateCreationOps {
                database_exists: || Ok(created.get()),
                create_database: || {
                    created.set(true);
                    Ok(())
                },
                drop_database: || {
                    created.set(false);
                    Ok(())
                },
                setup_fn: || {
                    setup_calls.set(setup_calls.get() + 1);
                    panic!("intentional template setup panic");
                },
            },
        )
    }));

    let payload = result.expect_err("a setup panic must resume after a successful rollback");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"intentional template setup panic")
    );
    assert!(
        !created.get(),
        "rollback should remove the partial template"
    );
    assert_lock_not_blocked(&name);

    let second = ensure_template_exists_with_lock(
        &STD_TEMPLATE_LOCKS,
        &name,
        TemplateCreationOps {
            database_exists: || Ok(created.get()),
            create_database: || {
                created.set(true);
                Ok(())
            },
            drop_database: || {
                created.set(false);
                Ok(())
            },
            setup_fn: || {
                setup_calls.set(setup_calls.get() + 1);
                Ok(())
            },
        },
    );
    assert!(
        second.is_ok(),
        "poison-tolerant locking should let a later caller recover, got {second:?}"
    );
    assert!(created.get(), "the retry should recreate the template");
    assert_eq!(setup_calls.get(), 2);
}

/// Scripted single-caller failure path for the release probes.
#[derive(Clone, Copy, Debug, Default)]
struct ErrorPath {
    existence: bool,
    setup: bool,
    rollback: bool,
}

fn run_error_path(name: &str, path: ErrorPath) -> BootstrapResult<()> {
    let created = Cell::new(false);
    ensure_template_exists_with_lock(
        &STD_TEMPLATE_LOCKS,
        name,
        TemplateCreationOps {
            database_exists: || {
                if path.existence {
                    return Err(fake_error("existence failed"));
                }
                Ok(created.get())
            },
            create_database: || {
                created.set(true);
                Ok(())
            },
            drop_database: || {
                if path.rollback {
                    return Err(fake_error("rollback failed"));
                }
                created.set(false);
                Ok(())
            },
            setup_fn: || {
                if path.setup {
                    return Err(fake_error("setup failed"));
                }
                Ok(())
            },
        },
    )
}

#[rstest]
#[serial(template_lock_registry)]
#[case::setup_error(
    ErrorPath { setup: true, ..ErrorPath::default() },
    "setup failed"
)]
#[case::rollback_failure(
    ErrorPath { setup: true, rollback: true, ..ErrorPath::default() },
    "rollback failed"
)]
#[case::existence_error(
    ErrorPath { existence: true, ..ErrorPath::default() },
    "existence failed"
)]
fn error_paths_release_the_per_name_lock(#[case] path: ErrorPath, #[case] expected: &str) {
    let name = unique_name("release");
    let error = run_error_path(&name, path).expect_err("the scripted path should fail");
    assert!(
        error.to_string().contains(expected),
        "expected {expected:?} in {error}"
    );
    assert_lock_free(&name);
}

#[test]
fn distinct_names_are_independent_in_a_supervised_child() { run_supervised_child(CHILD_HANDSHAKE); }

#[test]
fn nested_different_name_acquisition_completes_in_a_supervised_child() {
    run_supervised_child(CHILD_NESTED);
}

#[test]
#[ignore = "spawned by the supervised conformance parent"]
fn child_distinct_name_handshake() {
    if std::env::var_os(CHILD_MARKER).is_none() {
        return;
    }
    let name_a = unique_name("child-a");
    let name_b = unique_name("child-b");
    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let a = thread::spawn(move || {
        STD_TEMPLATE_LOCKS.with_template_lock(&name_a, || {
            held_tx.send(()).expect("signal that A holds its lock");
            release_rx
                .recv_timeout(CHILD_WATCHDOG)
                .expect("wait for the release signal");
        });
    });
    held_rx
        .recv_timeout(CHILD_WATCHDOG)
        .expect("A must acquire its per-name lock");

    let (entered_tx, entered_rx) = mpsc::channel();
    let b = thread::spawn(move || {
        STD_TEMPLATE_LOCKS.with_template_lock(&name_b, || {
            entered_tx.send(()).expect("signal that B entered");
        });
    });
    entered_rx
        .recv_timeout(CHILD_WATCHDOG)
        .expect("B must enter while A holds a different name");

    release_tx.send(()).expect("release A");
    a.join().expect("A should join");
    b.join().expect("B should join");
}

#[test]
#[ignore = "spawned by the supervised conformance parent"]
fn child_nested_different_name_acquisition() {
    if std::env::var_os(CHILD_MARKER).is_none() {
        return;
    }
    let name_a = unique_name("nested-a");
    let name_b = unique_name("nested-b");
    STD_TEMPLATE_LOCKS.with_template_lock(&name_a, || {
        STD_TEMPLATE_LOCKS.with_template_lock(&name_b, || {});
    });
}

fn run_supervised_child(test_name: &str) {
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
