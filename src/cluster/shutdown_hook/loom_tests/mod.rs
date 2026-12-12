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

mod assertions;
mod harness;

use std::{
    any::Any,
    panic::{self, AssertUnwindSafe},
};

use assertions::{
    assert_attempts,
    assert_callback_reused,
    assert_one_completed_registration,
    assert_one_registered,
    assert_one_unwound,
    assert_published,
    assert_unwind_published,
    assert_waiter_entries,
    observe_snapshot,
    published_payload,
    slot_is_empty,
};
use harness::{
    CALLBACK_FAILURE,
    FAILSAFE_FAILURE,
    FakeEffects,
    LoomRegistrationSync,
    Model,
    PREFLIGHT_FAILURE,
    StepOutcome,
    spawn_caller,
    spawn_panicking_caller,
};
use loom::{sync::Arc, thread};
use rstest::rstest;

use super::coordinator::{self, RegisterOutcome, RegistrationSync, SnapshotState};
use crate::loom_model::run_loom_model;

/// Payload carried by the caller on the model's main thread.
const MAIN_PAYLOAD: usize = 11;
/// Payload carried by the spawned caller.
const PARTNER_PAYLOAD: usize = 22;

type CallResult = Result<RegisterOutcome, &'static str>;
type PairOutcomes = [(usize, CallResult); 2];

/// Expected scripted failure and callback attempt count for one case.
#[derive(Clone, Copy)]
struct ExpectedFailure {
    message: &'static str,
    callback_attempts: usize,
}

/// Outcome of one caller in a scenario that permits unwinding.
enum PairResult {
    Completed(CallResult),
    Unwound(Box<dyn Any + Send>),
}

/// Call construction for one concurrent pair.
struct PairCalls<M, S, F> {
    run_main: M,
    spawn_partner: S,
    finish_partner: F,
}

/// Runs a caller on the model thread and one on a spawned thread.
fn run_concurrent<T, P, M, S, F>(
    model: &Model,
    main_effects: &FakeEffects,
    partner_effects: FakeEffects,
    calls: PairCalls<M, S, F>,
) -> [(usize, T); 2]
where
    M: FnOnce(&FakeEffects) -> T,
    S: FnOnce(Arc<LoomRegistrationSync<usize>>, FakeEffects) -> thread::JoinHandle<P>,
    F: FnOnce(P) -> T,
{
    let PairCalls {
        run_main,
        spawn_partner,
        finish_partner,
    } = calls;
    let main_payload = main_effects.payload();
    let partner_payload = partner_effects.payload();
    let partner = spawn_partner(Arc::clone(&model.sync), partner_effects);
    let main_outcome = run_main(main_effects);
    let partner_outcome = match partner.join() {
        Ok(outcome) => finish_partner(outcome),
        Err(payload) => std::panic::resume_unwind(payload),
    };
    [
        (main_payload, main_outcome),
        (partner_payload, partner_outcome),
    ]
}

/// Runs one caller on the model thread and one on a spawned thread.
fn run_pair(
    model: &Model,
    main_effects: &FakeEffects,
    partner_effects: FakeEffects,
) -> PairOutcomes {
    run_concurrent(
        model,
        main_effects,
        partner_effects,
        PairCalls {
            run_main: |effects: &FakeEffects| coordinator::register(&*model.sync, effects),
            spawn_partner: spawn_caller,
            finish_partner: std::convert::identity,
        },
    )
}

/// Runs a caller on the model thread and one on a spawned thread, catching an
/// unwind from either.
fn run_panicking_pair(
    model: &Model,
    main_effects: &FakeEffects,
    partner_effects: FakeEffects,
) -> [(usize, PairResult); 2] {
    run_concurrent(
        model,
        main_effects,
        partner_effects,
        PairCalls {
            run_main: |effects: &FakeEffects| {
                classify(panic::catch_unwind(AssertUnwindSafe(|| {
                    coordinator::register(&*model.sync, effects)
                })))
            },
            spawn_partner: spawn_panicking_caller,
            finish_partner: classify,
        },
    )
}

fn classify(caught: Result<CallResult, Box<dyn Any + Send>>) -> PairResult {
    match caught {
        Ok(outcome) => PairResult::Completed(outcome),
        Err(payload) => PairResult::Unwound(payload),
    }
}

#[rstest]
#[case::concurrent_calls(false)]
#[case::success_notification(true)]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_registers_once_under_concurrent_calls(#[case] gated: bool) {
    run_loom_model(move || {
        let model = Model::new();
        let outcomes = if gated {
            run_pair(
                &model,
                &model.gated_effects(MAIN_PAYLOAD),
                model.gated_effects(PARTNER_PAYLOAD),
            )
        } else {
            run_pair(
                &model,
                &model.effects(MAIN_PAYLOAD),
                model.effects(PARTNER_PAYLOAD),
            )
        };

        assert_one_registered(&outcomes, Ok(RegisterOutcome::AlreadyRegistered));
        if gated {
            assert_waiter_entries(&model, 1);
        }
        assert_eq!(model.shared.callback_successes(), 1);
        assert_published(&model, &outcomes);
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_waiter_rechecks_after_early_notification() {
    run_loom_model(|| {
        let model = Model::new();
        let reserved = Arc::clone(&model.shared);
        let partner_sync = Arc::clone(&model.sync);
        let partner_effects = model.effects(PARTNER_PAYLOAD);
        // Hold the waiter until the registrar owns the reservation, so the
        // scripted early wake always targets the waiter rather than the
        // registrant.
        let waiter = thread::spawn(move || {
            reserved.reserved_gate().wait();
            coordinator::register(&*partner_sync, &partner_effects)
        });

        let registrar_outcome =
            coordinator::register(&*model.sync, &model.early_wake_effects(MAIN_PAYLOAD));
        let waiter_outcome = match waiter.join() {
            Ok(outcome) => outcome,
            Err(payload) => std::panic::resume_unwind(payload),
        };

        let outcomes = [
            (MAIN_PAYLOAD, registrar_outcome),
            (PARTNER_PAYLOAD, waiter_outcome),
        ];
        assert_one_registered(&outcomes, Ok(RegisterOutcome::AlreadyRegistered));
        assert_waiter_entries(&model, 2);
        assert_eq!(model.shared.callback_successes(), 1);
        assert_published(&model, &outcomes);
    });
}

#[rstest]
#[case::preflight_failure(
    vec![StepOutcome::Fail],
    Vec::new(),
    Vec::new(),
    ExpectedFailure {
        message: PREFLIGHT_FAILURE,
        callback_attempts: 1,
    }
)]
#[case::callback_failure(
    Vec::new(),
    vec![StepOutcome::Fail],
    Vec::new(),
    ExpectedFailure {
        message: CALLBACK_FAILURE,
        callback_attempts: 2,
    }
)]
#[case::failsafe_failure(
    Vec::new(),
    Vec::new(),
    vec![StepOutcome::Fail],
    ExpectedFailure {
        message: FAILSAFE_FAILURE,
        callback_attempts: 1,
    }
)]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_waiter_takes_over_after_failure(
    #[case] preflight_script: Vec<StepOutcome>,
    #[case] callback_script: Vec<StepOutcome>,
    #[case] failsafe_script: Vec<StepOutcome>,
    #[case] expected: ExpectedFailure,
) {
    run_loom_model(move || {
        let model = Model::with_scripts(
            preflight_script.clone(),
            callback_script.clone(),
            failsafe_script.clone(),
        );
        let outcomes = run_pair(
            &model,
            &model.gated_effects(MAIN_PAYLOAD),
            model.gated_effects(PARTNER_PAYLOAD),
        );

        assert_one_registered(&outcomes, Err(expected.message));
        assert_attempts(&model, expected.callback_attempts);
        assert_published(&model, &outcomes);
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_retry_succeeds_after_rollback() {
    run_loom_model(|| {
        let model = Model::with_scripts(vec![StepOutcome::Fail], Vec::new(), Vec::new());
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
        assert_attempts(&model, 1);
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

        assert_one_unwound(&outcomes);
        assert_one_completed_registration(&outcomes);
        assert_callback_reused(&model);
        assert_unwind_published(&model, &outcomes);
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

#[test]
#[ignore = "requires Loom model checking"]
fn shutdown_hook_snapshot_is_busy_while_the_slot_lock_is_held() {
    run_loom_model(|| {
        let model = Model::new();
        let guard = model.sync.lock();
        let snapshot = coordinator::snapshot(&*model.sync, |value, installed| (*value, installed));

        assert!(matches!(&snapshot.state, SnapshotState::Busy));
        drop(guard);
    });
}
