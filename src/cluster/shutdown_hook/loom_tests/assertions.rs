//! Assertion helpers for the shutdown registration Loom models.
//!
//! Keeping the model criteria in one place stops the scenarios from repeating
//! large assertion blocks and keeps each scenario focused on its schedule.

use std::any::Any;

use super::{
    super::coordinator::{
        self,
        RegisterOutcome,
        RegistrationState,
        RegistrationSync,
        SnapshotState,
    },
    CallResult,
    PairOutcomes,
    PairResult,
    harness::{LoomRegistrationSync, Model, UNWIND_MESSAGE},
};

/// Formats a panic payload produced by the scripted effects.
fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&'static str>()
        .copied()
        .unwrap_or("<non-string panic payload>")
}

/// Returns whether the slot is empty.
pub(super) fn slot_is_empty(sync: &LoomRegistrationSync<usize>) -> bool {
    let guard = sync.lock();
    matches!(&guard.registration, RegistrationState::Empty)
}

/// Returns the published payload, or `None` when the snapshot is not
/// published.
pub(super) fn published_payload(sync: &LoomRegistrationSync<usize>) -> Option<usize> {
    match coordinator::snapshot(sync, |value, _installed| *value).state {
        SnapshotState::Published(value) => Some(value),
        SnapshotState::Busy | SnapshotState::NotPublished => None,
    }
}

/// Observes the slot from the callback's point of view, rejecting a partially
/// published value.
pub(super) fn observe_snapshot(sync: &LoomRegistrationSync<usize>) -> Option<usize> {
    let SnapshotState::Published((value, installed)) =
        coordinator::snapshot(sync, |value, installed| (*value, installed)).state
    else {
        return None;
    };
    assert!(
        installed,
        "a published observation must also see the installed callback"
    );
    Some(value)
}

/// Returns the payload of the caller that registered successfully.
fn registered_payload(outcomes: &PairOutcomes) -> Option<usize> {
    outcomes.iter().find_map(|(payload, outcome)| {
        (*outcome == Ok(RegisterOutcome::Registered)).then_some(*payload)
    })
}

fn count_outcomes(outcomes: &PairOutcomes, expected: CallResult) -> usize {
    outcomes
        .iter()
        .filter(|(_, outcome)| *outcome == expected)
        .count()
}

/// Asserts that exactly one caller registered and the other saw `other`.
pub(super) fn assert_one_registered(outcomes: &PairOutcomes, other: CallResult) {
    assert_eq!(
        count_outcomes(outcomes, Ok(RegisterOutcome::Registered)),
        1,
        "exactly one caller should register"
    );
    assert_eq!(
        count_outcomes(outcomes, other),
        1,
        "the other caller should observe the documented outcome"
    );
}

/// Asserts the global preflight and callback attempt counts.
pub(super) fn assert_attempts(model: &Model, callback_attempts: usize) {
    assert_eq!(model.shared.preflight_attempts(), 2);
    assert_eq!(model.shared.callback_attempts(), callback_attempts);
    assert_eq!(model.shared.callback_successes(), 1);
}

/// Asserts that the winning caller's payload is the one published.
pub(super) fn assert_published(model: &Model, outcomes: &PairOutcomes) {
    assert_eq!(
        published_payload(&model.sync),
        registered_payload(outcomes),
        "the winning caller's payload should be published"
    );
}

/// Asserts that callers entered the production condition-variable wait at
/// least `minimum` times.
pub(super) fn assert_waiter_entries(model: &Model, minimum: usize) {
    assert!(
        model.sync.waiter_entries() >= minimum,
        "the waiter must park on the production condition variable"
    );
}

fn count_unwound(outcomes: &[(usize, PairResult)]) -> usize {
    outcomes
        .iter()
        .filter(|(_, result)| matches!(result, PairResult::Unwound(_)))
        .count()
}

fn unwind_message(outcomes: &[(usize, PairResult)]) -> Option<&str> {
    outcomes.iter().find_map(|(_, result)| match result {
        PairResult::Unwound(payload) => Some(panic_message(&**payload)),
        PairResult::Completed(_) => None,
    })
}

fn completed_registered(outcomes: &[(usize, PairResult)]) -> Option<usize> {
    outcomes.iter().find_map(|(payload, result)| match result {
        PairResult::Completed(Ok(RegisterOutcome::Registered)) => Some(*payload),
        PairResult::Completed(_) | PairResult::Unwound(_) => None,
    })
}

/// Asserts that exactly one attempt unwound with the scripted message.
pub(super) fn assert_one_unwound(outcomes: &[(usize, PairResult)]) {
    assert_eq!(
        count_unwound(outcomes),
        1,
        "exactly one registration attempt should unwind"
    );
    assert_eq!(unwind_message(outcomes), Some(UNWIND_MESSAGE));
}

/// Asserts that the non-unwinding caller completed the registration.
pub(super) fn assert_one_completed_registration(outcomes: &[(usize, PairResult)]) {
    let registered = outcomes
        .iter()
        .filter(|(_, result)| {
            matches!(
                result,
                PairResult::Completed(Ok(RegisterOutcome::Registered))
            )
        })
        .count();
    assert_eq!(registered, 1, "the other caller should take over");
}

/// Asserts that the takeover reused the installed callback.
pub(super) fn assert_callback_reused(model: &Model) {
    assert_eq!(
        model.shared.callback_attempts(),
        1,
        "the takeover must reuse the installed callback"
    );
    assert_eq!(model.shared.callback_successes(), 1);
}

/// Asserts that the takeover published the registered caller's payload.
pub(super) fn assert_unwind_published(model: &Model, outcomes: &[(usize, PairResult)]) {
    assert_eq!(
        published_payload(&model.sync),
        completed_registered(outcomes)
    );
}
