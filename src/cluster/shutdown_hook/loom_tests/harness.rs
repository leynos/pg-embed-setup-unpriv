//! Harness shared by the shutdown registration Loom models.
//!
//! Provides the `loom::sync` adapter for the production coordinator, one-shot
//! scenario gates, scripted effects, and the small helpers the scenarios
//! assert with. All shared state lives behind one `Arc`, because every extra
//! Loom `Arc` clone or drop is another branch in the exploration path and the
//! shared budget is deliberately small.

use std::{
    any::Any,
    panic::{self, AssertUnwindSafe},
    sync::{PoisonError, TryLockError},
};

use loom::{
    sync::{
        Arc,
        Condvar,
        Mutex,
        MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

use super::super::coordinator::{
    self,
    RegisterOutcome,
    RegistrationEffects,
    RegistrationSync,
    SlotState,
    TryLock,
};

pub(super) const PREFLIGHT_FAILURE: &str = "scripted preflight failure";
pub(super) const CALLBACK_FAILURE: &str = "scripted callback failure";
pub(super) const FAILSAFE_FAILURE: &str = "scripted failsafe failure";
pub(super) const UNWIND_MESSAGE: &str = "scripted unwind after callback installation";

type CallResult = Result<RegisterOutcome, &'static str>;
type CaughtCall = Result<CallResult, Box<dyn Any + Send>>;

/// Loom adapter for the coordinator's synchronization contract.
pub(super) struct LoomRegistrationSync<T> {
    state: Mutex<SlotState<T>>,
    changed: Condvar,
    waiter_entries: AtomicUsize,
    shared: Arc<ModelShared>,
}

impl<T> LoomRegistrationSync<T> {
    fn new(shared: Arc<ModelShared>) -> Self {
        Self {
            state: Mutex::new(SlotState::new()),
            changed: Condvar::new(),
            waiter_entries: AtomicUsize::new(0),
            shared,
        }
    }

    /// Returns how many callers entered the condition-variable wait.
    pub(super) fn waiter_entries(&self) -> usize { self.waiter_entries.load(Ordering::SeqCst) }
}

impl<T> RegistrationSync<T> for LoomRegistrationSync<T> {
    type Guard<'a>
        = MutexGuard<'a, SlotState<T>>
    where
        Self: 'a;

    fn lock(&self) -> Self::Guard<'_> { self.state.lock().unwrap_or_else(PoisonError::into_inner) }

    fn try_lock(&self) -> TryLock<Self::Guard<'_>> {
        match self.state.try_lock() {
            Ok(guard) => TryLock::Acquired {
                guard,
                recovered_poison: false,
            },
            Err(TryLockError::Poisoned(poisoned)) => TryLock::Acquired {
                guard: poisoned.into_inner(),
                recovered_poison: true,
            },
            Err(TryLockError::WouldBlock) => TryLock::Busy,
        }
    }

    fn wait<'a>(&self, guard: Self::Guard<'a>) -> Self::Guard<'a>
    where
        Self: 'a,
    {
        let entries = self.waiter_entries.fetch_add(1, Ordering::SeqCst) + 1;
        if entries == 1 {
            self.shared.waiter_gate.open();
        } else {
            self.shared.second_waiter_gate.open();
        }
        self.changed
            .wait(guard)
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn notify_all(&self) { self.changed.notify_all(); }
}

/// One-shot gate that sequences a registrant against its partner thread.
///
/// A gate wait is a blocking condition-variable wait, not a spin.
pub(super) struct OneShotGate {
    open: Mutex<bool>,
    changed: Condvar,
}

impl OneShotGate {
    fn new() -> Self {
        Self {
            open: Mutex::new(false),
            changed: Condvar::new(),
        }
    }

    /// Blocks until [`open`](Self::open) has been called.
    pub(super) fn wait(&self) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        while !*open {
            open = self
                .changed
                .wait(open)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Opens the gate and wakes every waiter.
    pub(super) fn open(&self) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        *open = true;
        self.changed.notify_all();
    }
}

/// Outcome scripted for one attempt at an external step.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum StepOutcome {
    Succeed,
    Fail,
}

/// Outcome script shared by the callers of one scenario.
///
/// Attempts are numbered globally, so the first registration attempt fails and
/// a later takeover succeeds regardless of which thread becomes the registrant.
pub(super) struct StepScript {
    outcomes: Vec<StepOutcome>,
    attempts: AtomicUsize,
}

impl StepScript {
    fn new(outcomes: Vec<StepOutcome>) -> Self {
        Self {
            outcomes,
            attempts: AtomicUsize::new(0),
        }
    }

    pub(super) fn attempts(&self) -> usize { self.attempts.load(Ordering::SeqCst) }

    const fn is_scripted(&self) -> bool { !self.outcomes.is_empty() }

    fn next(&self) -> StepOutcome {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst);
        self.outcomes
            .get(attempt)
            .copied()
            .unwrap_or(StepOutcome::Succeed)
    }
}

/// Which partner gate a scripted effect waits for.
#[derive(Clone, Copy)]
enum PartnerGate {
    Waiter,
    Sampled,
}

/// State shared by every actor in one model run.
pub(super) struct ModelShared {
    preflight_script: StepScript,
    callback_script: StepScript,
    failsafe_script: StepScript,
    callback_successes: AtomicUsize,
    reserved_gate: OneShotGate,
    waiter_gate: OneShotGate,
    second_waiter_gate: OneShotGate,
    sampled_gate: OneShotGate,
    panic_after_callback: bool,
    panic_fired: AtomicBool,
}

impl ModelShared {
    pub(super) fn preflight_attempts(&self) -> usize { self.preflight_script.attempts() }

    pub(super) fn callback_attempts(&self) -> usize { self.callback_script.attempts() }

    pub(super) fn callback_successes(&self) -> usize {
        self.callback_successes.load(Ordering::SeqCst)
    }

    pub(super) const fn reserved_gate(&self) -> &OneShotGate { &self.reserved_gate }

    pub(super) const fn sampled_gate(&self) -> &OneShotGate { &self.sampled_gate }
}

/// Scripted effects with deterministic gates and shared counters.
pub(super) struct FakeEffects {
    shared: Arc<ModelShared>,
    payload: usize,
    signal_reserved: bool,
    wait_for_partner: Option<PartnerGate>,
    early_notify: Option<Arc<LoomRegistrationSync<usize>>>,
}

impl FakeEffects {
    const fn new(shared: Arc<ModelShared>, payload: usize) -> Self {
        Self {
            shared,
            payload,
            signal_reserved: false,
            wait_for_partner: None,
            early_notify: None,
        }
    }

    pub(super) const fn payload(&self) -> usize { self.payload }

    const fn signalling_reservation(mut self) -> Self {
        self.signal_reserved = true;
        self
    }

    const fn waiting_for(mut self, partner: PartnerGate) -> Self {
        self.wait_for_partner = Some(partner);
        self
    }

    fn notifying_early(mut self, sync: Arc<LoomRegistrationSync<usize>>) -> Self {
        self.early_notify = Some(sync);
        self
    }
}

impl RegistrationEffects for FakeEffects {
    type Preflight = ();
    type Value = usize;
    type Error = &'static str;

    fn preflight(&self) -> Result<(), Self::Error> {
        if self.signal_reserved {
            self.shared.reserved_gate.open();
        }
        match self.wait_for_partner {
            Some(PartnerGate::Waiter) => self.shared.waiter_gate.wait(),
            Some(PartnerGate::Sampled) => self.shared.sampled_gate.wait(),
            None => {}
        }
        if let Some(sync) = &self.early_notify {
            // Locking the slot first guarantees the waiter has released it in
            // `wait`, so this notification cannot arrive before it is parked.
            let guard = sync.lock();
            sync.notify_all();
            drop(guard);
            self.shared.second_waiter_gate.wait();
        }
        match self.shared.preflight_script.next() {
            StepOutcome::Succeed => Ok(()),
            StepOutcome::Fail => Err(PREFLIGHT_FAILURE),
        }
    }

    fn install_callback(&self) -> Result<(), Self::Error> {
        match self.shared.callback_script.next() {
            StepOutcome::Succeed => {
                self.shared
                    .callback_successes
                    .fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            StepOutcome::Fail => Err(CALLBACK_FAILURE),
        }
    }

    fn prepare_failsafe(&self, (): ()) -> Result<usize, Self::Error> {
        if self.shared.panic_after_callback && !self.shared.panic_fired.swap(true, Ordering::SeqCst)
        {
            panic::panic_any(UNWIND_MESSAGE);
        }
        if !self.shared.failsafe_script.is_scripted() {
            return Ok(self.payload);
        }
        match self.shared.failsafe_script.next() {
            StepOutcome::Succeed => Ok(self.payload),
            StepOutcome::Fail => Err(FAILSAFE_FAILURE),
        }
    }
}

/// Shared state for one Loom scenario.
pub(super) struct Model {
    pub(super) sync: Arc<LoomRegistrationSync<usize>>,
    pub(super) shared: Arc<ModelShared>,
}

impl Model {
    pub(super) fn new() -> Self { Self::build(Vec::new(), Vec::new(), Vec::new(), false) }

    /// Creates a model whose scripted attempts follow the supplied outcomes.
    pub(super) fn with_scripts(
        preflight: Vec<StepOutcome>,
        callback: Vec<StepOutcome>,
        failsafe: Vec<StepOutcome>,
    ) -> Self {
        Self::build(preflight, callback, failsafe, false)
    }

    /// Creates a model whose first successful build unwinds after installing
    /// the callback.
    pub(super) fn panicking() -> Self { Self::build(Vec::new(), Vec::new(), Vec::new(), true) }

    fn build(
        preflight: Vec<StepOutcome>,
        callback: Vec<StepOutcome>,
        failsafe: Vec<StepOutcome>,
        panic_after_callback: bool,
    ) -> Self {
        let shared = Arc::new(ModelShared {
            preflight_script: StepScript::new(preflight),
            callback_script: StepScript::new(callback),
            failsafe_script: StepScript::new(failsafe),
            callback_successes: AtomicUsize::new(0),
            reserved_gate: OneShotGate::new(),
            waiter_gate: OneShotGate::new(),
            second_waiter_gate: OneShotGate::new(),
            sampled_gate: OneShotGate::new(),
            panic_after_callback,
            panic_fired: AtomicBool::new(false),
        });
        let sync = Arc::new(LoomRegistrationSync::new(Arc::clone(&shared)));
        Self { sync, shared }
    }

    pub(super) fn effects(&self, payload: usize) -> FakeEffects {
        FakeEffects::new(Arc::clone(&self.shared), payload)
    }

    /// Effects for a caller that waits until its partner is parked on the
    /// condition variable before it continues.
    pub(super) fn gated_effects(&self, payload: usize) -> FakeEffects {
        self.effects(payload).waiting_for(PartnerGate::Waiter)
    }

    /// Effects for the registrant observed by a callback snapshot.
    pub(super) fn snapshot_builder_effects(&self, payload: usize) -> FakeEffects {
        self.effects(payload)
            .signalling_reservation()
            .waiting_for(PartnerGate::Sampled)
    }

    /// Effects for a registrant that wakes a parked waiter while the slot is
    /// still `Registering`, then waits for it to park again.
    pub(super) fn early_wake_effects(&self, payload: usize) -> FakeEffects {
        self.effects(payload)
            .signalling_reservation()
            .waiting_for(PartnerGate::Waiter)
            .notifying_early(Arc::clone(&self.sync))
    }
}

pub(super) fn spawn_caller(
    sync: Arc<LoomRegistrationSync<usize>>,
    effects: FakeEffects,
) -> thread::JoinHandle<CallResult> {
    thread::spawn(move || coordinator::register(&*sync, &effects))
}

pub(super) fn spawn_panicking_caller(
    sync: Arc<LoomRegistrationSync<usize>>,
    effects: FakeEffects,
) -> thread::JoinHandle<CaughtCall> {
    thread::spawn(move || {
        panic::catch_unwind(AssertUnwindSafe(|| coordinator::register(&*sync, &effects)))
    })
}
