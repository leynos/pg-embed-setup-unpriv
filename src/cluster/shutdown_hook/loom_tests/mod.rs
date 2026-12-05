//! Loom checks driving the production shutdown registration coordinator.
//!
//! These models call the same [`coordinator::register`] used by
//! `register_shutdown_hook`; only the synchronization backend and the external
//! effects differ. Scenario gates make the interesting interleavings
//! deterministic: a gated registrant cannot proceed until its partner is parked
//! on the condition variable. No scenario spins, so a missing production
//! wake-up surfaces as a Loom deadlock report rather than a silent success.
//!
//! Takeover scenarios are role-agnostic: either caller may win the
//! reservation, and the scripted attempt counters make the first attempt fail
//! and the later takeover succeed. This keeps each model at two threads.

mod harness;

use std::{
    any::Any,
    panic::{self, AssertUnwindSafe},
};

use harness::{
    CALLBACK_FAILURE,
    FakeEffects,
    Model,
    PREFLIGHT_FAILURE,
    StepOutcome,
    UNWIND_MESSAGE,
    observe_snapshot,
    panic_message,
    published_payload,
    slot_is_empty,
    spawn_caller,
    spawn_panicking_caller,
};
use loom::{sync::Arc, thread};

use super::coordinator::{self, RegisterOutcome, SnapshotState};
use crate::loom_model::run_loom_model;

/// Payload carried by the caller on the model's main thread.
const MAIN_PAYLOAD: usize = 11;
/// Payload carried by the spawned caller.
const PARTNER_PAYLOAD: usize = 22;

type CallResult = Result<RegisterOutcome, &'static str>;
type PairOutcomes = [(usize, CallResult); 2];

/// Outcome of one caller in a scenario that permits unwinding.
enum PairResult {
    Completed(CallResult),
    Unwound(Box<dyn Any + Send>),
}

/// Runs one caller on the model thread and one on a spawned thread.
fn run_pair(
    model: &Model,
    main_effects: &FakeEffects,
    partner_effects: FakeEffects,
) -> PairOutcomes {
    let main_payload = main_effects.payload();
    let partner_payload = partner_effects.payload();
    let partner = spawn_caller(Arc::clone(&model.sync), partner_effects);
    let main_outcome = coordinator::register(&*model.sync, main_effects);
    let partner_outcome = match partner.join() {
        Ok(outcome) => outcome,
        Err(payload) => std::panic::resume_unwind(payload),
    };
    [
        (main_payload, main_outcome),
        (partner_payload, partner_outcome),
    ]
}

/// Runs a caller on the model thread and one on a spawned thread, catching an
/// unwind from either.
fn run_panicking_pair(
    model: &Model,
    main_effects: &FakeEffects,
    partner_effects: FakeEffects,
) -> [(usize, PairResult); 2] {
    let main_payload = main_effects.payload();
    let partner_payload = partner_effects.payload();
    let partner = spawn_panicking_caller(Arc::clone(&model.sync), partner_effects);
    let main_caught = panic::catch_unwind(AssertUnwindSafe(|| {
        coordinator::register(&*model.sync, main_effects)
    }));
    let partner_caught = match partner.join() {
        Ok(outcome) => outcome,
        Err(payload) => std::panic::resume_unwind(payload),
    };
    [
        (main_payload, classify(main_caught)),
        (partner_payload, classify(partner_caught)),
    ]
}

fn classify(caught: Result<CallResult, Box<dyn Any + Send>>) -> PairResult {
    match caught {
        Ok(outcome) => PairResult::Completed(outcome),
        Err(payload) => PairResult::Unwound(payload),
    }
}

fn registered_payload(outcomes: &PairOutcomes) -> Option<usize> {
    outcomes.iter().find_map(|(payload, outcome)| {
        (*outcome == Ok(RegisterOutcome::Registered)).then_some(*payload)
    })
}

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_registers_once_under_concurrent_calls() {
    run_loom_model(|| {
        let model = Model::new();
        let outcomes = run_pair(
            &model,
            &model.effects(MAIN_PAYLOAD),
            model.effects(PARTNER_PAYLOAD),
        );

        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, outcome)| *outcome == Ok(RegisterOutcome::Registered))
                .count(),
            1,
            "exactly one caller should register"
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, outcome)| *outcome == Ok(RegisterOutcome::AlreadyRegistered))
                .count(),
            1,
            "the losing caller should observe the published slot"
        );
        assert_eq!(model.shared.callback_successes(), 1);
        assert_eq!(
            published_payload(&model.sync),
            registered_payload(&outcomes)
        );
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_waiter_observes_success_notification() {
    run_loom_model(|| {
        let model = Model::new();
        let outcomes = run_pair(
            &model,
            &model.gated_effects(MAIN_PAYLOAD),
            model.gated_effects(PARTNER_PAYLOAD),
        );

        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, outcome)| *outcome == Ok(RegisterOutcome::Registered))
                .count(),
            1,
            "the registrant should publish its value"
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, outcome)| *outcome == Ok(RegisterOutcome::AlreadyRegistered))
                .count(),
            1,
            "the waiter should observe the published slot"
        );
        assert!(
            model.sync.waiter_entries() >= 1,
            "the waiter must park on the production condition variable"
        );
        assert_eq!(model.shared.callback_successes(), 1);
        assert_eq!(
            published_payload(&model.sync),
            registered_payload(&outcomes)
        );
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_waiter_takes_over_after_preflight_failure() {
    run_loom_model(|| {
        let model = Model::with_scripts(vec![StepOutcome::Fail], Vec::new());
        let outcomes = run_pair(
            &model,
            &model.gated_effects(MAIN_PAYLOAD),
            model.gated_effects(PARTNER_PAYLOAD),
        );

        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, outcome)| *outcome == Err(PREFLIGHT_FAILURE))
                .count(),
            1,
            "the first attempt should report the preflight failure"
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, outcome)| *outcome == Ok(RegisterOutcome::Registered))
                .count(),
            1,
            "the waiting caller should take over"
        );
        assert_eq!(model.shared.preflight_attempts(), 2);
        assert_eq!(model.shared.callback_attempts(), 1);
        assert_eq!(model.shared.callback_successes(), 1);
        assert_eq!(
            published_payload(&model.sync),
            registered_payload(&outcomes)
        );
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_waiter_takes_over_after_callback_failure() {
    run_loom_model(|| {
        let model = Model::with_scripts(Vec::new(), vec![StepOutcome::Fail]);
        let outcomes = run_pair(
            &model,
            &model.gated_effects(MAIN_PAYLOAD),
            model.gated_effects(PARTNER_PAYLOAD),
        );

        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, outcome)| *outcome == Err(CALLBACK_FAILURE))
                .count(),
            1,
            "the first attempt should report the callback failure"
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, outcome)| *outcome == Ok(RegisterOutcome::Registered))
                .count(),
            1,
            "the waiting caller should take over"
        );
        assert_eq!(model.shared.preflight_attempts(), 2);
        assert_eq!(model.shared.callback_attempts(), 2);
        assert_eq!(model.shared.callback_successes(), 1);
        assert_eq!(
            published_payload(&model.sync),
            registered_payload(&outcomes)
        );
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_retry_succeeds_after_rollback() {
    run_loom_model(|| {
        let model = Model::with_scripts(vec![StepOutcome::Fail], Vec::new());
        let failing = model.effects(MAIN_PAYLOAD);

        let failing_outcome = spawn_caller(Arc::clone(&model.sync), failing)
            .join()
            .expect("failing caller should join");

        assert_eq!(failing_outcome, Err(PREFLIGHT_FAILURE));
        assert!(
            slot_is_empty(&model.sync),
            "rollback should leave the slot empty"
        );

        let retrying = model.effects(MAIN_PAYLOAD);
        let retry_outcome = coordinator::register(&*model.sync, &retrying);

        assert_eq!(retry_outcome, Ok(RegisterOutcome::Registered));
        assert_eq!(model.shared.preflight_attempts(), 2);
        assert_eq!(model.shared.callback_attempts(), 1);
        assert_eq!(model.shared.callback_successes(), 1);
        assert_eq!(published_payload(&model.sync), Some(MAIN_PAYLOAD));
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_unwind_releases_reservation() {
    run_loom_model(|| {
        let model = Model::panicking();
        let outcomes = run_panicking_pair(
            &model,
            &model.gated_effects(MAIN_PAYLOAD),
            model.gated_effects(PARTNER_PAYLOAD),
        );

        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, result)| matches!(result, PairResult::Unwound(_)))
                .count(),
            1,
            "exactly one registration attempt should unwind"
        );
        let panic_payload = outcomes.iter().find_map(|(_, result)| match result {
            PairResult::Unwound(payload) => Some(panic_message(&**payload)),
            PairResult::Completed(_) => None,
        });
        assert_eq!(panic_payload, Some(UNWIND_MESSAGE));
        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, result)| matches!(
                    result,
                    PairResult::Completed(Ok(RegisterOutcome::Registered))
                ))
                .count(),
            1,
            "the other caller should take over"
        );
        assert_eq!(
            model.shared.callback_attempts(),
            1,
            "the takeover must reuse the installed callback"
        );
        assert_eq!(model.shared.callback_successes(), 1);
        let registered = outcomes.iter().find_map(|(payload, result)| match result {
            PairResult::Completed(Ok(RegisterOutcome::Registered)) => Some(*payload),
            PairResult::Completed(_) | PairResult::Unwound(_) => None,
        });
        assert_eq!(published_payload(&model.sync), registered);
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_callback_snapshot_never_sees_partial_registration() {
    run_loom_model(|| {
        let model = Model::new();
        let builder = spawn_caller(
            Arc::clone(&model.sync),
            model.snapshot_builder_effects(MAIN_PAYLOAD),
        );
        model.shared.reserved_gate().wait();

        let callback = {
            let sync = Arc::clone(&model.sync);
            let sampled = Arc::clone(&model.shared);
            thread::spawn(move || {
                // The builder waits at `sampled_gate`, so this sample cannot
                // see a publication; it proves construction is not published
                // early.
                let gated = observe_snapshot(&sync);
                sampled.sampled_gate().open();
                // Opening the gate lets the builder commit, so this sample
                // races with publication.
                let raced = observe_snapshot(&sync);
                (gated, raced)
            })
        };

        assert_eq!(
            builder.join().expect("builder should join"),
            Ok(RegisterOutcome::Registered)
        );
        let (gated, raced) = callback.join().expect("callback thread should complete");
        assert!(
            gated.is_none(),
            "the gated callback must not observe publication before construction finishes"
        );
        if let Some(value) = raced {
            assert_eq!(
                value, MAIN_PAYLOAD,
                "a published observation must hold the complete payload"
            );
        }

        let final_state =
            coordinator::snapshot(&*model.sync, |value, installed| (*value, installed)).state;
        match final_state {
            SnapshotState::Published((value, installed)) => {
                assert_eq!(value, MAIN_PAYLOAD);
                assert!(installed);
            }
            SnapshotState::Busy | SnapshotState::NotPublished => {
                panic!("registration should be published after the registrant joins");
            }
        }
    });
}
