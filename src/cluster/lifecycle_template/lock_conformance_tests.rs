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
    sync::{
        Arc,
        Mutex,
        TryLockError,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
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
    lock_conformance_supervisor::{CHILD_MARKER, report_child_start, run_supervised_child},
};
use crate::error::{BootstrapError, BootstrapResult};

/// The ignored handshake case the parent re-executes.
const CHILD_HANDSHAKE: &str =
    "cluster::lifecycle_template::lock_conformance_tests::child_distinct_name_handshake";

/// The ignored nested-acquisition case the parent re-executes.
const CHILD_NESTED: &str =
    "cluster::lifecycle_template::lock_conformance_tests::child_nested_different_name_acquisition";

/// Watchdog for one channel handshake inside a child.
const CHILD_WATCHDOG: Duration = Duration::from_secs(30);

/// Counter that keeps registry names unique within one test process.
static NEXT_NAME: AtomicUsize = AtomicUsize::new(0);

/// A unique template name used by one conformance test.
#[derive(Debug)]
struct TemplateName(String);

impl TemplateName {
    /// Builds a name that cannot collide with another test or process.
    fn unique(label: &str) -> Self {
        let sequence = NEXT_NAME.fetch_add(1, Ordering::Relaxed);
        Self(format!(
            "lock-conformance-{label}-{}-{sequence}",
            std::process::id()
        ))
    }

    fn as_str(&self) -> &str { &self.0 }

    fn probe(&self) -> LockProbe<'_> { LockProbe { name: self } }
}

/// Whether a released lock may retain poisoning from an earlier unwind.
#[derive(Clone, Copy)]
enum ReleaseExpectation {
    /// The lock must be clean.
    Clean,
    /// Poisoning from a caught unwind is acceptable.
    PoisonedAllowed,
}

/// Probes the registry entry and held state for one template name.
struct LockProbe<'a> {
    name: &'a TemplateName,
}

impl LockProbe<'_> {
    /// Returns the live entry, proving no registry guard is held during setup.
    ///
    /// Tests that insert entries share the `template_lock_registry` serial key,
    /// so a sibling test cannot hold the same shard while this probe runs. The
    /// bounded retry remains a defensive fallback, while a guard the adapter
    /// holds across the whole setup callback keeps reporting `Locked`.
    fn entry(&self) -> Arc<Mutex<()>> {
        let name = self.name.as_str();
        for _ in 0..64 {
            match registry().try_get(name) {
                TryResult::Present(entry) => return entry.value().clone(),
                TryResult::Absent => panic!("the provider must insert a lock entry for {name}"),
                TryResult::Locked => thread::yield_now(),
            }
        }
        panic!("the registry entry guard for {name} is held during user setup")
    }

    /// Returns the entry while asserting the adapter holds its per-name lock.
    fn assert_held(&self) -> Arc<Mutex<()>> {
        let entry = self.entry();
        assert!(
            matches!(entry.try_lock(), Err(TryLockError::WouldBlock)),
            "the same-name lock for {} must be held during the operation",
            self.name.as_str()
        );
        entry
    }

    /// Asserts the per-name lock was released after the orchestration returned.
    fn assert_released(&self, expectation: ReleaseExpectation) {
        let name = self.name.as_str();
        match self.entry().try_lock() {
            Ok(_) => {}
            Err(TryLockError::Poisoned(_)) => {
                if matches!(expectation, ReleaseExpectation::Clean) {
                    panic!("the per-name lock for {name} was poisoned on a non-panic path");
                }
            }
            Err(TryLockError::WouldBlock) => {
                panic!("the per-name lock for {name} is still held");
            }
        }
    }
}

fn registry() -> &'static DashMap<String, Arc<Mutex<()>>> {
    TEMPLATE_LOCKS.get_or_init(DashMap::new)
}

fn fake_error(message: &str) -> BootstrapError { eyre!("{message}").into() }

#[test]
#[serial(template_lock_registry)]
fn provider_reuses_one_lock_per_template_name() {
    let name = TemplateName::unique("identity");
    let first = STD_TEMPLATE_LOCKS.with_template_lock(name.as_str(), || name.probe().assert_held());
    let fresh = StdTemplateLocks;
    let second = fresh.with_template_lock(name.as_str(), || name.probe().assert_held());
    assert!(
        Arc::ptr_eq(&first, &second),
        "both provider values must resolve the same per-name lock"
    );
}

#[test]
#[serial(template_lock_registry)]
fn setup_panic_releases_lock_and_later_callers_recover() {
    let name = TemplateName::unique("panic");
    let created = Cell::new(false);
    let setup_calls = Cell::new(0);
    let result = catch_unwind(AssertUnwindSafe(|| {
        ensure_template_exists_with_lock(
            &STD_TEMPLATE_LOCKS,
            name.as_str(),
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
    name.probe()
        .assert_released(ReleaseExpectation::PoisonedAllowed);

    let second = ensure_template_exists_with_lock(
        &STD_TEMPLATE_LOCKS,
        name.as_str(),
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

fn run_error_path(name: &TemplateName, path: ErrorPath) -> BootstrapResult<()> {
    let created = Cell::new(false);
    ensure_template_exists_with_lock(
        &STD_TEMPLATE_LOCKS,
        name.as_str(),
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
    let name = TemplateName::unique("release");
    let error = run_error_path(&name, path).expect_err("the scripted path should fail");
    assert!(
        error.to_string().contains(expected),
        "expected {expected:?} in {error}"
    );
    name.probe().assert_released(ReleaseExpectation::Clean);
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
    report_child_start("child_distinct_name_handshake");
    let name_a = TemplateName::unique("child-a");
    let name_b = TemplateName::unique("child-b");
    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let a = thread::spawn(move || {
        STD_TEMPLATE_LOCKS.with_template_lock(name_a.as_str(), || {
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
        STD_TEMPLATE_LOCKS.with_template_lock(name_b.as_str(), || {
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
    report_child_start("child_nested_different_name_acquisition");
    let name_a = TemplateName::unique("nested-a");
    let name_b = TemplateName::unique("nested-b");
    STD_TEMPLATE_LOCKS.with_template_lock(name_a.as_str(), || {
        STD_TEMPLATE_LOCKS.with_template_lock(name_b.as_str(), || {});
    });
}
