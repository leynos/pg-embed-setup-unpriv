//! Success-path Loom scenarios: readiness and distinct-name independence.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::{
    super::harness::{
        HarnessScript,
        TemplateHarness,
        TemplateState,
        TraceEvent,
        WorkerOutcome,
        count_events,
        independence_witness,
    },
    run_workers,
    sorted_pair,
};
use crate::loom_model::run_loom_model;

const TEMPLATE: &str = "template";
const TEMPLATE_A: &str = "template_a";
const TEMPLATE_B: &str = "template_b";

/// A same-name race creates once and never publishes an unready template.
#[test]
#[ignore = "requires Loom model checking"]
fn same_template_setup_runs_once_under_race() {
    run_loom_model(|| {
        // Existence follows the fake state, so a lock defect that lets both
        // callers see an absent template is caught by the creation invariant.
        let harness = TemplateHarness::new(HarnessScript::new());
        let reports = run_workers(&harness, TEMPLATE, TEMPLATE);
        let (first, second) = sorted_pair(&reports);

        assert_eq!(first.outcome, WorkerOutcome::Success);
        assert_eq!(second.outcome, WorkerOutcome::Success);
        assert_eq!(
            count_events(&harness.trace(), |event| matches!(
                event,
                TraceEvent::Created { template } if *template == TEMPLATE
            )),
            1,
            "the same-name race must create the template exactly once"
        );
        assert_eq!(
            count_events(&harness.trace(), |event| matches!(
                event,
                TraceEvent::SetupStarted { template } if *template == TEMPLATE
            )),
            1,
            "the same-name race must run setup exactly once"
        );
        assert_eq!(harness.state_of(TEMPLATE), TemplateState::Ready);
        harness.assert_return_contract();
    });
}

/// Distinct names can progress while another name is still in setup.
#[test]
#[ignore = "requires Loom model checking"]
fn different_template_names_progress_independently() {
    let witnessed = Arc::new(AtomicBool::new(false));
    {
        let flag = Arc::clone(&witnessed);
        run_loom_model(move || {
            let witness = independence_witness(TEMPLATE_B, TEMPLATE_A, Arc::clone(&flag));
            let script = HarnessScript::new().witness(witness);
            let harness = TemplateHarness::new(script);
            let reports = run_workers(&harness, TEMPLATE_A, TEMPLATE_B);
            let (first, second) = sorted_pair(&reports);

            assert_eq!(first.outcome, WorkerOutcome::Success);
            assert_eq!(second.outcome, WorkerOutcome::Success);
            assert_eq!(harness.state_of(TEMPLATE_A), TemplateState::Ready);
            assert_eq!(harness.state_of(TEMPLATE_B), TemplateState::Ready);
            let trace = harness.trace();
            assert_eq!(
                count_events(&trace, |event| matches!(event, TraceEvent::Created { .. })),
                2,
                "both distinct templates must be created"
            );
            assert_eq!(
                count_events(&trace, |event| matches!(
                    event,
                    TraceEvent::SetupCompleted { .. }
                )),
                2,
                "both distinct templates must complete setup"
            );
            harness.assert_return_contract();
        });
    }
    assert!(
        witnessed.load(Ordering::SeqCst),
        "Loom must explore a schedule where one template completes setup while the other is in \
         setup"
    );
}
