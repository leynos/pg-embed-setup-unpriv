//! Shared coordinator for process-wide singleton registration.
//!
//! A singleton such as the process-exit hook needs three things that are easy
//! to get subtly wrong: only one caller may run the fallible external work,
//! concurrent callers must wait for that work instead of racing it, and the
//! slot must be released when the work fails or unwinds. This module owns that
//! protocol independently of any particular effect.
//!
//! [`register`] reserves a slot, runs the caller's [`RegistrationEffects`]
//! outside the slot lock, and publishes the result. A [`Reservation`] releases
//! the slot when registration returns an error or unwinds, so a failed attempt
//! cannot strand later callers in `Registering`. [`snapshot`] offers a
//! non-blocking read for contexts, such as an `atexit` callback, that must
//! never wait for the slot lock.
//!
//! Synchronization is supplied through [`RegistrationSync`], so production can
//! use `std::sync` while the Loom models use `loom::sync` without duplicating
//! the transition logic.

use std::{
    marker::PhantomData,
    ops::DerefMut,
    sync::{Condvar, Mutex, MutexGuard, PoisonError, TryLockError},
};

/// Lifecycle of a singleton registration slot.
pub(crate) enum RegistrationState<T> {
    /// No registration has started, or the previous attempt rolled back.
    Empty,
    /// One caller owns the reservation and is running external work.
    Registering,
    /// Registration completed and published its value.
    Registered(T),
}

impl<T> RegistrationState<T> {
    const fn is_empty(&self) -> bool { matches!(self, Self::Empty) }

    const fn is_registered(&self) -> bool { matches!(self, Self::Registered(_)) }
}

/// Slot contents guarded by the synchronization primitive.
pub(crate) struct SlotState<T> {
    /// Current registration lifecycle phase.
    pub(crate) registration: RegistrationState<T>,
    /// Whether the external callback has ever been installed successfully.
    ///
    /// Rollback preserves this flag so a retry never installs a second
    /// process-wide callback for the same slot.
    pub(crate) callback_installed: bool,
}

impl<T> SlotState<T> {
    /// Creates an empty slot with no callback installed.
    pub(crate) const fn new() -> Self {
        Self {
            registration: RegistrationState::Empty,
            callback_installed: false,
        }
    }
}

/// Result of a non-blocking attempt to acquire a slot lock.
pub(crate) enum TryLock<G> {
    /// The lock was acquired.
    Acquired {
        /// Guard over the slot contents.
        guard: G,
        /// Whether the previous holder panicked while holding the lock.
        recovered_poison: bool,
    },
    /// Another thread holds the lock.
    Busy,
}

/// Synchronization operations required by the coordinator.
pub(crate) trait RegistrationSync<T> {
    /// Guard returned while the slot lock is held.
    type Guard<'a>: DerefMut<Target = SlotState<T>>
    where
        Self: 'a;

    /// Locks the slot, recovering from poisoning.
    fn lock(&self) -> Self::Guard<'_>;

    /// Tries to lock the slot without blocking.
    fn try_lock(&self) -> TryLock<Self::Guard<'_>>;

    /// Waits for a state change, reacquiring the lock before returning.
    fn wait<'a>(&self, guard: Self::Guard<'a>) -> Self::Guard<'a>
    where
        Self: 'a;

    /// Wakes every caller waiting for a state change.
    fn notify_all(&self);
}

/// `std::sync` adapter used by production.
pub(crate) struct StdRegistrationSync<T> {
    state: Mutex<SlotState<T>>,
    changed: Condvar,
}

impl<T> StdRegistrationSync<T> {
    /// Creates an empty slot.
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(SlotState::new()),
            changed: Condvar::new(),
        }
    }
}

impl<T> Default for StdRegistrationSync<T> {
    fn default() -> Self { Self::new() }
}

impl<T> RegistrationSync<T> for StdRegistrationSync<T> {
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
        self.changed
            .wait(guard)
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn notify_all(&self) { self.changed.notify_all(); }
}

/// External work performed by one registration attempt.
///
/// The coordinator runs these steps outside the slot lock and calls
/// [`install_callback`](RegistrationEffects::install_callback) only when the
/// slot has not already recorded a successful installation.
pub(crate) trait RegistrationEffects {
    /// Value produced by preflight work and consumed by failsafe preparation.
    type Preflight;
    /// Value published in the slot when registration succeeds.
    type Value;
    /// Error returned when any step fails.
    type Error;

    /// Runs fallible preflight work, such as reading identity from disk.
    fn preflight(&self) -> Result<Self::Preflight, Self::Error>;

    /// Installs the external callback, such as `libc::atexit`.
    fn install_callback(&self) -> Result<(), Self::Error>;

    /// Prepares the failsafe and builds the value to publish.
    fn prepare_failsafe(&self, preflight: Self::Preflight) -> Result<Self::Value, Self::Error>;
}

/// Outcome of one call to [`register`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RegisterOutcome {
    /// This caller performed the registration.
    Registered,
    /// Another caller had already registered, so this call did nothing.
    AlreadyRegistered,
}

/// Ownership of the slot while external registration work runs.
///
/// Dropping a reservation without committing releases the slot and wakes
/// waiting callers, whether the caller returned an error or unwound.
pub(crate) struct Reservation<'a, S, T>
where
    S: RegistrationSync<T>,
{
    sync: &'a S,
    callback_installed: bool,
    committed: bool,
    _value: PhantomData<T>,
}

impl<'a, S, T> Reservation<'a, S, T>
where
    S: RegistrationSync<T>,
{
    /// Claims the slot, waiting while another caller is registering.
    fn reserve(sync: &'a S) -> Option<Self> {
        let mut guard = sync.lock();
        loop {
            if guard.registration.is_empty() {
                guard.registration = RegistrationState::Registering;
                let callback_installed = guard.callback_installed;
                drop(guard);
                return Some(Self {
                    sync,
                    callback_installed,
                    committed: false,
                    _value: PhantomData,
                });
            }
            if guard.registration.is_registered() {
                return None;
            }
            guard = sync.wait(guard);
        }
    }

    const fn is_callback_installed(&self) -> bool { self.callback_installed }

    const fn record_callback_installation(&mut self) { self.callback_installed = true; }

    /// Publishes `value` and wakes waiting callers.
    fn commit(mut self, value: T) {
        let mut guard = self.sync.lock();
        guard.registration = RegistrationState::Registered(value);
        guard.callback_installed = true;
        self.sync.notify_all();
        drop(guard);
        self.committed = true;
    }
}

impl<S, T> Drop for Reservation<'_, S, T>
where
    S: RegistrationSync<T>,
{
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let mut guard = self.sync.lock();
        guard.registration = RegistrationState::Empty;
        guard.callback_installed |= self.callback_installed;
        self.sync.notify_all();
    }
}

/// Reserves the slot and runs `effects` outside the slot lock.
///
/// Returns [`RegisterOutcome::AlreadyRegistered`] without running any effect
/// when the slot already holds a published value.
pub(crate) fn register<S, E>(sync: &S, effects: &E) -> Result<RegisterOutcome, E::Error>
where
    S: RegistrationSync<E::Value>,
    E: RegistrationEffects,
{
    let Some(mut reservation) = Reservation::reserve(sync) else {
        return Ok(RegisterOutcome::AlreadyRegistered);
    };

    let value = build_registered_value(&mut reservation, effects)?;
    reservation.commit(value);
    Ok(RegisterOutcome::Registered)
}

/// Runs the external steps in order, skipping callback installation when it
/// has already succeeded for this slot.
fn build_registered_value<S, E>(
    reservation: &mut Reservation<'_, S, E::Value>,
    effects: &E,
) -> Result<E::Value, E::Error>
where
    S: RegistrationSync<E::Value>,
    E: RegistrationEffects,
{
    let preflight = effects.preflight()?;
    if !reservation.is_callback_installed() {
        effects.install_callback()?;
        reservation.record_callback_installation();
    }
    effects.prepare_failsafe(preflight)
}

/// Result of a non-blocking read of a slot.
pub(crate) struct Snapshot<R> {
    /// The observed slot state.
    pub(crate) state: SnapshotState<R>,
    /// Whether the read recovered a poisoned lock.
    pub(crate) recovered_poison: bool,
}

/// State observed by [`snapshot`].
pub(crate) enum SnapshotState<R> {
    /// Another thread held the lock, so nothing was observed.
    Busy,
    /// The lock was held, but registration had not published a value.
    NotPublished,
    /// Registration had published a value, projected by the caller.
    Published(R),
}

/// Reads the slot without blocking, projecting a published value.
///
/// The projection receives the published value and the
/// `callback_installed` flag observed under the same lock, so a caller can
/// reject an observation that is not fully published.
pub(crate) fn snapshot<S, T, R, F>(sync: &S, project: F) -> Snapshot<R>
where
    S: RegistrationSync<T>,
    F: FnOnce(&T, bool) -> R,
{
    match sync.try_lock() {
        TryLock::Busy => Snapshot {
            state: SnapshotState::Busy,
            recovered_poison: false,
        },
        TryLock::Acquired {
            guard,
            recovered_poison,
        } => {
            let state = match &guard.registration {
                RegistrationState::Registered(value) => {
                    SnapshotState::Published(project(value, guard.callback_installed))
                }
                RegistrationState::Empty | RegistrationState::Registering => {
                    SnapshotState::NotPublished
                }
            };
            Snapshot {
                state,
                recovered_poison,
            }
        }
    }
}

/// Clears a slot's registration while preserving callback installation.
#[cfg(all(test, any(unix, feature = "cluster-unit-tests")))]
pub(crate) fn reset_for_tests<S, T>(sync: &S)
where
    S: RegistrationSync<T>,
{
    let mut guard = sync.lock();
    guard.registration = RegistrationState::Empty;
    sync.notify_all();
}
