//! Contended failure-path Loom scenarios.

use super::{
    super::harness::{
        CreateStep,
        ExistenceStep,
        HarnessScript,
        RollbackStep,
        SetupStep,
        TemplateHarness,
        TemplateState,
        TraceEvent,
        WorkerOutcome,
        WorkerReport,
        count_events,
        event_positions,
    },
    run_workers,
    sorted_pair,
};
use crate::{error::BootstrapErrorKind, loom_model::run_loom_model};

const TEMPLATE: &str = "template";

fn failure_message(report: &WorkerReport) -> &str {
    let WorkerOutcome::Failure(_, message) = &report.outcome else {
        panic!("expected a failure report, got {:?}", report.outcome);
    };
    message
}

fn created_positions(trace: &[TraceEvent]) -> Vec<usize> {
    event_positions(
        trace,
        |event| matches!(event, TraceEvent::Created { template } if *template == TEMPLATE),
    )
}

fn single_position(trace: &[TraceEvent], predicate: impl Fn(&TraceEvent) -> bool) -> usize {
    let positions = event_positions(trace, predicate);
    match positions.as_slice() {
        [position] => *position,
        _ => panic!(
            "expected exactly one matching event, got {}",
            positions.len()
        ),
    }
}

#[test]
#[ignore = "requires Loom model checking"]
fn setup_error_rollback_then_retry_recreates_template() {
    run_loom_model(|| {
        let script = HarnessScript::new().setup([
            SetupStep::Error {
                kind: BootstrapErrorKind::ClusterPasswordEmpty,
                message: "scripted setup failure",
            },
            SetupStep::Ok,
        ]);
        let harness = TemplateHarness::new(script);
        let reports = run_workers(&harness, TEMPLATE, TEMPLATE);
        let (success, failure) = sorted_pair(&reports);

        assert_eq!(success.outcome, WorkerOutcome::Success);
        assert!(matches!(failure.outcome, WorkerOutcome::Failure(..)));
        assert_eq!(failure.kind, Some(BootstrapErrorKind::ClusterPasswordEmpty));
        assert!(failure_message(failure).contains("scripted setup failure"));

        let trace = harness.trace();
        assert_eq!(
            count_events(&trace, |event| matches!(
                event,
                TraceEvent::SetupStarted { template } if *template == TEMPLATE
            )),
            2,
            "the retry must start setup a second time"
        );
        assert_eq!(
            count_events(&trace, |event| matches!(
                event,
                TraceEvent::SetupCompleted { template } if *template == TEMPLATE
            )),
            1,
            "only the retry completes setup"
        );
        assert_eq!(
            count_events(&trace, |event| matches!(
                event,
                TraceEvent::RollbackCompleted { template } if *template == TEMPLATE
            )),
            1,
            "the failed setup attempt must roll back once"
        );
        let rollback = single_position(
            &trace,
            |event| matches!(event, TraceEvent::RollbackCompleted { template } if *template == TEMPLATE),
        );
        let creations = created_positions(&trace);
        assert_eq!(creations.len(), 2, "the retry must create a new template");
        let second_creation = creations
            .get(1)
            .expect("the length check guarantees a second creation");
        assert!(
            rollback < *second_creation,
            "rollback must complete before the retry recreates the template"
        );
        assert_eq!(harness.state_of(TEMPLATE), TemplateState::Ready);
        harness.assert_return_contract();
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn rollback_failure_leaves_reusable_partial_template() {
    run_loom_model(|| {
        let script = HarnessScript::new()
            .setup([SetupStep::Error {
                kind: BootstrapErrorKind::ClusterPasswordEmpty,
                message: "scripted setup failure",
            }])
            .rollback([RollbackStep::Error {
                message: "scripted rollback failure",
            }]);
        let harness = TemplateHarness::new(script);
        let reports = run_workers(&harness, TEMPLATE, TEMPLATE);
        let (success, failure) = sorted_pair(&reports);

        assert_eq!(success.outcome, WorkerOutcome::Success);
        assert_eq!(failure.kind, Some(BootstrapErrorKind::Other));
        let message = failure_message(failure);
        assert!(message.contains("scripted setup failure"));
        assert!(message.contains("scripted rollback failure"));

        let trace = harness.trace();
        assert_eq!(
            count_events(&trace, |event| matches!(
                event,
                TraceEvent::SetupStarted { template } if *template == TEMPLATE
            )),
            1,
            "an abandoned template must not rerun setup"
        );
        assert_eq!(
            count_events(&trace, |event| matches!(
                event,
                TraceEvent::RollbackFailed { template } if *template == TEMPLATE
            )),
            1
        );
        let reused = trace.iter().find_map(|event| match event {
            TraceEvent::Returned {
                template,
                outcome: WorkerOutcome::Success,
                state,
            } if *template == TEMPLATE => Some(*state),
            _ => None,
        });
        assert_eq!(
            reused,
            Some(TemplateState::Abandoned),
            "the waiter should accept the abandoned partial template"
        );
        assert_eq!(harness.state_of(TEMPLATE), TemplateState::Abandoned);
        harness.assert_return_contract();
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn existence_error_releases_lock_for_other_caller() {
    run_loom_model(|| {
        // The first attempt fails; the second caller sees an absent template.
        let script =
            HarnessScript::new().existence([ExistenceStep::Error, ExistenceStep::Answer(false)]);
        let harness = TemplateHarness::new(script);
        let reports = run_workers(&harness, TEMPLATE, TEMPLATE);
        let (success, failure) = sorted_pair(&reports);

        assert_eq!(success.outcome, WorkerOutcome::Success);
        assert!(matches!(failure.outcome, WorkerOutcome::Failure(..)));
        assert!(
            failure_message(failure).contains("scripted existence check failure"),
            "the existence error should be preserved"
        );

        let trace = harness.trace();
        assert_eq!(
            count_events(&trace, |event| matches!(
                event,
                TraceEvent::ExistenceFailed { template } if *template == TEMPLATE
            )),
            1
        );
        assert_eq!(
            count_events(&trace, |event| matches!(
                event,
                TraceEvent::SetupCompleted { template } if *template == TEMPLATE
            )),
            1,
            "the other caller must complete setup"
        );
        assert_eq!(harness.state_of(TEMPLATE), TemplateState::Ready);
        harness.assert_return_contract();
    });
}

#[test]
#[ignore = "requires Loom model checking"]
fn create_error_releases_lock_for_other_caller() {
    run_loom_model(|| {
        let script = HarnessScript::new().create([CreateStep::Error]);
        let harness = TemplateHarness::new(script);
        let reports = run_workers(&harness, TEMPLATE, TEMPLATE);
        let (success, failure) = sorted_pair(&reports);

        assert_eq!(success.outcome, WorkerOutcome::Success);
        assert!(matches!(failure.outcome, WorkerOutcome::Failure(..)));
        assert!(failure_message(failure).contains("scripted create failure"));

        let trace = harness.trace();
        let failed_state = trace.iter().find_map(|event| match event {
            TraceEvent::Returned {
                template,
                outcome: WorkerOutcome::Failure(..),
                state,
            } if *template == TEMPLATE => Some(*state),
            _ => None,
        });
        assert_eq!(
            failed_state,
            Some(TemplateState::Absent),
            "a failed creation must leave the name absent"
        );
        assert_eq!(
            count_events(&trace, |event| matches!(
                event,
                TraceEvent::RollbackStarted { template } if *template == TEMPLATE
            )),
            0,
            "a failed creation must not start a rollback"
        );
        assert_eq!(harness.state_of(TEMPLATE), TemplateState::Ready);
        harness.assert_return_contract();
    });
}
