//! Native tests for the shutdown registration coordinator.
//!
//! These tests drive the same coordinator as production with a private
//! `std::sync` slot and scripted effects, so they cover rollback, retry and
//! unwind without touching the process-wide shutdown slot.

use std::{
    any::Any,
    panic::{self, AssertUnwindSafe},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use super::coordinator::{
    self,
    RegisterOutcome,
    RegistrationEffects,
    RegistrationState,
    RegistrationSync,
    SnapshotState,
    StdRegistrationSync,
};

/// Outcome scripted for one attempt at an external step.
#[derive(Clone, Copy)]
enum StepOutcome {
    Succeed,
    Fail(&'static str),
}

/// Points where a scripted effect can unwind.
#[derive(Clone, Copy, Eq, PartialEq)]
enum PanicPoint {
    BeforeCallback,
    AfterCallback,
}

/// Effects with scripted outcomes and attempt counters.
struct FakeEffects {
    payload: u32,
    preflight_outcomes: Vec<StepOutcome>,
    callback_outcomes: Vec<StepOutcome>,
    failsafe_outcomes: Vec<StepOutcome>,
    panic_at: Option<PanicPoint>,
    panic_fired: AtomicBool,
    preflight_attempts: AtomicUsize,
    callback_attempts: AtomicUsize,
    failsafe_attempts: AtomicUsize,
    callback_successes: AtomicUsize,
}

impl FakeEffects {
    /// Creates effects whose steps all succeed.
    const fn new(payload: u32) -> Self {
        Self {
            payload,
            preflight_outcomes: Vec::new(),
            callback_outcomes: Vec::new(),
            failsafe_outcomes: Vec::new(),
            panic_at: None,
            panic_fired: AtomicBool::new(false),
            preflight_attempts: AtomicUsize::new(0),
            callback_attempts: AtomicUsize::new(0),
            failsafe_attempts: AtomicUsize::new(0),
            callback_successes: AtomicUsize::new(0),
        }
    }

    fn with_preflight(mut self, outcomes: Vec<StepOutcome>) -> Self {
        self.preflight_outcomes = outcomes;
        self
    }

    fn with_callback(mut self, outcomes: Vec<StepOutcome>) -> Self {
        self.callback_outcomes = outcomes;
        self
    }

    fn with_failsafe(mut self, outcomes: Vec<StepOutcome>) -> Self {
        self.failsafe_outcomes = outcomes;
        self
    }

    const fn panicking_at(mut self, point: PanicPoint) -> Self {
        self.panic_at = Some(point);
        self
    }

    fn preflight_attempts(&self) -> usize { self.preflight_attempts.load(Ordering::SeqCst) }

    fn callback_attempts(&self) -> usize { self.callback_attempts.load(Ordering::SeqCst) }

    fn callback_successes(&self) -> usize { self.callback_successes.load(Ordering::SeqCst) }

    fn should_panic(&self, point: PanicPoint) -> bool {
        self.panic_at == Some(point) && !self.panic_fired.swap(true, Ordering::SeqCst)
    }
}

impl RegistrationEffects for FakeEffects {
    type Preflight = ();
    type Value = u32;
    type Error = &'static str;

    fn preflight(&self) -> Result<(), Self::Error> {
        let attempt = self.preflight_attempts.fetch_add(1, Ordering::SeqCst);
        let outcome = outcome_at(&self.preflight_outcomes, attempt);
        if outcome.is_ok() && self.should_panic(PanicPoint::BeforeCallback) {
            scripted_unwind("scripted unwind before callback installation");
        }
        outcome
    }

    fn install_callback(&self) -> Result<(), Self::Error> {
        let attempt = self.callback_attempts.fetch_add(1, Ordering::SeqCst);
        let outcome = outcome_at(&self.callback_outcomes, attempt);
        if outcome.is_ok() {
            self.callback_successes.fetch_add(1, Ordering::SeqCst);
        }
        outcome
    }

    fn prepare_failsafe(&self, (): ()) -> Result<u32, Self::Error> {
        if self.should_panic(PanicPoint::AfterCallback) {
            scripted_unwind("scripted unwind after callback installation");
        }
        let attempt = self.failsafe_attempts.fetch_add(1, Ordering::SeqCst);
        outcome_at(&self.failsafe_outcomes, attempt)?;
        Ok(self.payload)
    }
}

/// Raises a scripted unwind from a step that otherwise returns a `Result`.
///
/// Keeping the panic out of the `Result`-returning method avoids
/// `clippy::panic_in_result_fn`; the unwind is the behaviour under test.
fn scripted_unwind(message: &'static str) -> ! { panic::panic_any(message) }

fn outcome_at(outcomes: &[StepOutcome], attempt: usize) -> Result<(), &'static str> {
    match outcomes
        .get(attempt)
        .copied()
        .unwrap_or(StepOutcome::Succeed)
    {
        StepOutcome::Succeed => Ok(()),
        StepOutcome::Fail(message) => Err(message),
    }
}

fn is_empty<T>(slot: &StdRegistrationSync<T>) -> bool {
    let guard = slot.lock();
    matches!(&guard.registration, RegistrationState::Empty)
}

fn callback_installed<T>(slot: &StdRegistrationSync<T>) -> bool { slot.lock().callback_installed }

fn published_value<T: Copy>(slot: &StdRegistrationSync<T>) -> Option<T> {
    let guard = slot.lock();
    match &guard.registration {
        RegistrationState::Registered(value) => Some(*value),
        RegistrationState::Empty | RegistrationState::Registering => None,
    }
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&'static str>()
        .copied()
        .unwrap_or("<non-string panic payload>")
}

/// Asserts that a failed attempt left an empty slot and installed nothing.
fn assert_rollback_without_installation<T>(slot: &StdRegistrationSync<T>) {
    assert!(is_empty(slot), "rollback should release the slot");
    assert!(
        !callback_installed(slot),
        "a failed installation must not be recorded"
    );
}

/// Asserts that a failed attempt released the slot but kept the installed
/// callback.
fn assert_rollback_kept_installation<T>(slot: &StdRegistrationSync<T>) {
    assert!(is_empty(slot), "rollback should release the slot");
    assert!(
        callback_installed(slot),
        "a successful installation must survive rollback"
    );
}

/// Asserts that an unwound attempt released the slot but kept the installed
/// callback.
fn assert_unwind_released_slot<T>(slot: &StdRegistrationSync<T>) {
    assert!(is_empty(slot), "unwind must release the slot");
    assert!(
        callback_installed(slot),
        "a successful installation must survive rollback"
    );
}

fn assert_install_counts(effects: &FakeEffects, attempts: usize, successes: usize) {
    assert_eq!(effects.callback_attempts(), attempts);
    assert_eq!(effects.callback_successes(), successes);
}

fn assert_payload(slot: &StdRegistrationSync<u32>, expected: u32) {
    assert_eq!(published_value(slot), Some(expected));
}

fn assert_effects_skipped(effects: &FakeEffects) {
    assert_eq!(effects.preflight_attempts(), 0);
    assert_eq!(effects.callback_attempts(), 0);
}

#[test]
fn register_rolls_back_after_callback_failure() {
    let slot = StdRegistrationSync::<u32>::new();
    let effects = FakeEffects::new(7).with_callback(vec![StepOutcome::Fail("atexit failed")]);

    let result = coordinator::register(&slot, &effects);

    assert_eq!(result, Err("atexit failed"));
    assert_rollback_without_installation(&slot);
    assert_install_counts(&effects, 1, 0);
}

#[test]
fn register_retry_succeeds_after_callback_failure() {
    let slot = StdRegistrationSync::<u32>::new();
    let effects = FakeEffects::new(7).with_callback(vec![
        StepOutcome::Fail("atexit failed"),
        StepOutcome::Succeed,
    ]);

    assert_eq!(coordinator::register(&slot, &effects), Err("atexit failed"));
    assert!(is_empty(&slot), "first attempt should roll back");

    let outcome = coordinator::register(&slot, &effects).expect("retry should succeed");

    assert_eq!(outcome, RegisterOutcome::Registered);
    assert_install_counts(&effects, 2, 1);
    assert_payload(&slot, 7);
}

#[test]
fn register_unwind_after_installation_rolls_back_without_reinstalling() {
    let slot = StdRegistrationSync::<u32>::new();
    let effects = FakeEffects::new(7).panicking_at(PanicPoint::AfterCallback);

    let payload = panic::catch_unwind(AssertUnwindSafe(|| coordinator::register(&slot, &effects)))
        .expect_err("registration should unwind");

    assert_eq!(
        panic_message(&*payload),
        "scripted unwind after callback installation"
    );
    assert_unwind_released_slot(&slot);

    let outcome = coordinator::register(&slot, &effects).expect("retry should succeed");

    assert_eq!(outcome, RegisterOutcome::Registered);
    assert_install_counts(&effects, 1, 1);
    assert_payload(&slot, 7);
}

#[test]
fn register_rolls_back_after_failsafe_failure() {
    let slot = StdRegistrationSync::<u32>::new();
    let effects = FakeEffects::new(7).with_failsafe(vec![
        StepOutcome::Fail("failsafe failed"),
        StepOutcome::Succeed,
    ]);

    assert_eq!(
        coordinator::register(&slot, &effects),
        Err("failsafe failed")
    );
    assert_rollback_kept_installation(&slot);
    assert_install_counts(&effects, 1, 1);

    let outcome = coordinator::register(&slot, &effects).expect("retry should succeed");

    assert_eq!(outcome, RegisterOutcome::Registered);
    assert_install_counts(&effects, 1, 1);
    assert_payload(&slot, 7);
}

#[test]
fn register_unwind_before_installation_installs_once_on_retry() {
    let slot = StdRegistrationSync::<u32>::new();
    let effects = FakeEffects::new(7).panicking_at(PanicPoint::BeforeCallback);

    let payload = panic::catch_unwind(AssertUnwindSafe(|| coordinator::register(&slot, &effects)))
        .expect_err("registration should unwind");

    assert_eq!(
        panic_message(&*payload),
        "scripted unwind before callback installation"
    );
    assert!(is_empty(&slot), "unwind must release the slot");
    assert!(!callback_installed(&slot));

    let outcome = coordinator::register(&slot, &effects).expect("retry should succeed");

    assert_eq!(outcome, RegisterOutcome::Registered);
    assert_install_counts(&effects, 1, 1);
    assert_payload(&slot, 7);
}

#[test]
fn register_skips_effects_when_already_registered() {
    let slot = StdRegistrationSync::<u32>::new();
    let first = FakeEffects::new(1);
    coordinator::register(&slot, &first).expect("first registration should succeed");
    let second = FakeEffects::new(2);

    let outcome = coordinator::register(&slot, &second).expect("second call should be a no-op");

    assert_eq!(outcome, RegisterOutcome::AlreadyRegistered);
    assert_effects_skipped(&second);
    assert_payload(&slot, 1);
}

#[test]
fn register_rolls_back_after_preflight_failure() {
    let slot = StdRegistrationSync::<u32>::new();
    let effects =
        FakeEffects::new(7).with_preflight(vec![StepOutcome::Fail("malformed postmaster process")]);

    let result = coordinator::register(&slot, &effects);

    assert_eq!(result, Err("malformed postmaster process"));
    assert!(is_empty(&slot));
    assert_eq!(effects.callback_attempts(), 0);
}

#[test]
fn snapshot_returns_busy_while_the_slot_lock_is_held() {
    let slot = StdRegistrationSync::<u32>::new();
    let guard = slot.lock();

    let snapshot = coordinator::snapshot(&slot, |value, installed| (*value, installed));

    assert!(matches!(&snapshot.state, SnapshotState::Busy));
    drop(guard);
}

#[test]
fn adapter_recovers_from_a_poisoned_slot() {
    let slot = StdRegistrationSync::<u32>::new();
    let poisoned = panic::catch_unwind(AssertUnwindSafe(|| {
        let _guard = slot.lock();
        scripted_unwind("poison the slot");
    }));
    assert!(poisoned.is_err(), "the panic should poison the slot");

    let effects = FakeEffects::new(7);
    let outcome = coordinator::register(&slot, &effects).expect("poisoned lock should recover");
    assert_eq!(outcome, RegisterOutcome::Registered);

    let snapshot = coordinator::snapshot(&slot, |value, installed| (*value, installed));
    assert!(
        snapshot.recovered_poison,
        "try_lock should report poison recovery"
    );
    assert!(matches!(
        &snapshot.state,
        SnapshotState::Published((7, true))
    ));

    // `wait` also recovers. Hold the mutex before spawning the notifier so it
    // cannot notify before the waiter is parked; the wait returns the poison
    // error once notified, and the adapter hands back the guard.
    let guard = slot.lock();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _guard = slot.lock();
            slot.notify_all();
        });
        drop(slot.wait(guard));
    });
}
