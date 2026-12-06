//! Traced, scripted fake backend for the shared template orchestration.
//!
//! Each template name moves through an explicit lifecycle so the models can
//! assert what a caller observed when it returned, rather than only final
//! counters. Backend outcomes are scripted by global attempt index; an
//! unscripted attempt uses a state-derived default. That keeps scenarios
//! deterministic without assuming which worker runs first.

mod locks;
mod model;

use std::{
    any::Any,
    cell::Cell,
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
};

use color_eyre::eyre::eyre;
use loom::{
    sync::{Arc, Mutex, MutexGuard},
    thread,
};

pub(super) use self::model::{
    CreateStep,
    ExistenceStep,
    HarnessScript,
    IndependenceWitness,
    RollbackStep,
    SetupStep,
    TemplateState,
    TraceEvent,
    WorkerOutcome,
    WorkerReport,
    count_events,
    event_positions,
    kind_rank,
};
use self::{
    locks::LoomTemplateLocks,
    model::{fake_error, panic_message},
};
use super::super::lifecycle_template::{TemplateCreationOps, ensure_template_exists_with_lock};
use crate::error::{BootstrapError, BootstrapResult};

/// Per-name state, ordered trace, and remaining script for one model.
struct ModelState {
    states: BTreeMap<&'static str, TemplateState>,
    trace: Vec<TraceEvent>,
    script: HarnessScript,
}

impl ModelState {
    fn state_of(&self, template: &str) -> TemplateState {
        self.states
            .get(template)
            .copied()
            .unwrap_or(TemplateState::Absent)
    }

    fn set_state(&mut self, template: &'static str, state: TemplateState) {
        self.states.insert(template, state);
    }

    fn push(&mut self, event: TraceEvent) { self.trace.push(event); }
}

/// The fake backend shared by every worker in one model execution.
#[derive(Clone)]
pub(super) struct TemplateHarness {
    locks: Arc<LoomTemplateLocks>,
    state: Arc<Mutex<ModelState>>,
}

impl TemplateHarness {
    /// Builds a harness with the supplied outcome script.
    pub(super) fn new(script: HarnessScript) -> Self {
        Self {
            locks: Arc::new(LoomTemplateLocks::new()),
            state: Arc::new(Mutex::new(ModelState {
                states: BTreeMap::new(),
                trace: Vec::new(),
                script,
            })),
        }
    }

    /// Runs the shared orchestration for `template` and records the return.
    ///
    /// `observed` holds the state this call left behind at its last callback.
    /// Each callback samples it while the per-name lock is still held, so a
    /// later caller cannot rewrite this call's return evidence.
    pub(super) fn ensure_template(&self, template: &'static str) -> WorkerReport {
        let observed = Cell::new(None);
        let result = catch_unwind(AssertUnwindSafe(|| {
            ensure_template_exists_with_lock(
                self.locks.as_ref(),
                template,
                TemplateCreationOps {
                    database_exists: || {
                        let result = self.check_exists(template);
                        observed.set(Some(self.state_of(template)));
                        result
                    },
                    create_database: || {
                        let result = self.create_database(template);
                        observed.set(Some(self.state_of(template)));
                        result
                    },
                    drop_database: || {
                        let result = self.drop_database(template);
                        observed.set(Some(self.state_of(template)));
                        result
                    },
                    setup_fn: || {
                        let result = self.setup_template(template);
                        observed.set(Some(self.state_of(template)));
                        result
                    },
                },
            )
        }));
        self.record_return(template, observed.get(), result)
    }

    /// Returns a snapshot of the ordered trace.
    pub(super) fn trace(&self) -> Vec<TraceEvent> { self.lock_state().trace.clone() }

    /// Returns the current lifecycle state for `template`.
    pub(super) fn state_of(&self, template: &str) -> TemplateState {
        self.lock_state().state_of(template)
    }

    /// Asserts the success, failure, and abandonment return contracts.
    pub(super) fn assert_return_contract(&self) {
        let state = self.lock_state();
        for (index, event) in state.trace.iter().enumerate() {
            let TraceEvent::Returned {
                template,
                outcome,
                state: observed,
            } = event
            else {
                continue;
            };
            let (earlier, _rest) = state.trace.split_at(index);
            match outcome {
                WorkerOutcome::Success => {
                    assert_success_is_ready_or_reused(earlier, template, *observed);
                }
                WorkerOutcome::Failure(..) | WorkerOutcome::Panic(_) => {
                    assert_failure_is_terminal(earlier, template, *observed);
                }
            }
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, ModelState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn check_exists(&self, template: &'static str) -> BootstrapResult<bool> {
        let outcome = {
            let mut state = self.lock_state();
            let step = state.script.existence.pop_front();
            let result = match step {
                Some(ExistenceStep::Answer(exists)) => Ok(exists),
                Some(ExistenceStep::Error) => Err(()),
                None => Ok(state.state_of(template).is_present()),
            };
            let event = match &result {
                Ok(exists) => TraceEvent::ExistenceChecked {
                    template,
                    exists: *exists,
                },
                Err(()) => TraceEvent::ExistenceFailed { template },
            };
            state.push(event);
            result
        };
        thread::yield_now();
        match outcome {
            Ok(exists) => Ok(exists),
            Err(()) => Err(fake_error("scripted existence check failure")),
        }
    }

    fn create_database(&self, template: &'static str) -> BootstrapResult<()> {
        let chosen = {
            let mut state = self.lock_state();
            if state.state_of(template) != TemplateState::Absent {
                return Err(fake_error("template must be absent before creation"));
            }
            let choice = state.script.create.pop_front().unwrap_or(CreateStep::Ok);
            match choice {
                CreateStep::Ok => {
                    state.set_state(template, TemplateState::Created);
                    state.push(TraceEvent::Created { template });
                }
                CreateStep::Error => state.push(TraceEvent::CreateFailed { template }),
            }
            choice
        };
        thread::yield_now();
        match chosen {
            CreateStep::Ok => Ok(()),
            CreateStep::Error => Err(fake_error("scripted create failure")),
        }
    }

    fn setup_template(&self, template: &'static str) -> BootstrapResult<()> {
        let step = self.start_setup(template);
        thread::yield_now();
        match step {
            SetupStep::Ok => {
                self.complete_setup(template);
                Ok(())
            }
            SetupStep::Error { kind, message } => {
                self.lock_state().push(TraceEvent::SetupFailed { template });
                thread::yield_now();
                Err(BootstrapError::new(kind, eyre!("{message}")))
            }
        }
    }

    fn start_setup(&self, template: &'static str) -> SetupStep {
        let mut state = self.lock_state();
        assert_eq!(
            state.state_of(template),
            TemplateState::Created,
            "setup for {template} must follow creation"
        );
        state.set_state(template, TemplateState::SetupInProgress);
        state.push(TraceEvent::SetupStarted { template });
        state.script.setup.pop_front().unwrap_or(SetupStep::Ok)
    }

    fn complete_setup(&self, template: &'static str) {
        {
            let mut state = self.lock_state();
            state.set_state(template, TemplateState::Ready);
            state.push(TraceEvent::SetupCompleted { template });
            if let Some(witness) = &state.script.witness {
                let observed = state.state_of(witness.observed);
                witness.record(template, observed);
            }
        }
        thread::yield_now();
    }

    fn drop_database(&self, template: &'static str) -> BootstrapResult<()> {
        let chosen = {
            let mut state = self.lock_state();
            let current = state.state_of(template);
            if !matches!(
                current,
                TemplateState::Created | TemplateState::SetupInProgress
            ) {
                return Err(fake_error("rollback started before creation"));
            }
            state.set_state(template, TemplateState::RollbackInProgress);
            state.push(TraceEvent::RollbackStarted { template });
            state
                .script
                .rollback
                .pop_front()
                .unwrap_or(RollbackStep::Ok)
        };
        thread::yield_now();
        match chosen {
            RollbackStep::Ok => {
                self.finish_rollback(template);
                Ok(())
            }
            RollbackStep::Error { message } => self.fail_rollback(template, message),
        }
    }

    fn finish_rollback(&self, template: &'static str) {
        {
            let mut state = self.lock_state();
            state.set_state(template, TemplateState::Absent);
            state.push(TraceEvent::RollbackCompleted { template });
        }
        thread::yield_now();
    }

    fn fail_rollback(&self, template: &'static str, message: &'static str) -> BootstrapResult<()> {
        {
            let mut state = self.lock_state();
            state.set_state(template, TemplateState::Abandoned);
            state.push(TraceEvent::RollbackFailed { template });
        }
        thread::yield_now();
        Err(fake_error(message))
    }

    fn record_return(
        &self,
        template: &'static str,
        observed: Option<TemplateState>,
        result: Result<BootstrapResult<()>, Box<dyn Any + Send>>,
    ) -> WorkerReport {
        let (outcome, kind) = match result {
            Ok(Ok(())) => (WorkerOutcome::Success, None),
            Ok(Err(error)) => {
                let kind = error.kind();
                (
                    WorkerOutcome::Failure(kind_rank(kind), error.to_string()),
                    Some(kind),
                )
            }
            Err(payload) => (WorkerOutcome::Panic(panic_message(payload.as_ref())), None),
        };
        {
            let mut state = self.lock_state();
            let state_at_return = observed.unwrap_or_else(|| state.state_of(template));
            state.push(TraceEvent::Returned {
                template,
                outcome: outcome.clone(),
                state: state_at_return,
            });
        }
        thread::yield_now();
        WorkerReport { outcome, kind }
    }
}

fn assert_success_is_ready_or_reused(
    earlier: &[TraceEvent],
    template: &'static str,
    observed: TemplateState,
) {
    let completed = has_earlier(
        earlier,
        |event| matches!(event, TraceEvent::SetupCompleted { template: name } if *name == template),
    );
    let rollback_failed = has_earlier(
        earlier,
        |event| matches!(event, TraceEvent::RollbackFailed { template: name } if *name == template),
    );
    match observed {
        TemplateState::Ready => assert!(
            completed,
            "success for {template} returned Ready without an earlier setup completion"
        ),
        TemplateState::Abandoned => assert!(
            rollback_failed,
            "success for {template} reused an abandoned template without a rollback failure"
        ),
        other => panic!(
            "success for {template} observed {other:?} rather than a ready or abandoned template"
        ),
    }
}

fn assert_failure_is_terminal(
    earlier: &[TraceEvent],
    template: &'static str,
    observed: TemplateState,
) {
    assert!(
        matches!(observed, TemplateState::Absent | TemplateState::Abandoned),
        "failure for {template} observed {observed:?}"
    );
    if observed == TemplateState::Abandoned {
        assert!(
            has_earlier(
                earlier,
                |event| matches!(event, TraceEvent::RollbackFailed { template: name } if *name == template),
            ),
            "abandoned template for {template} has no earlier rollback failure"
        );
    }
}

fn has_earlier(trace: &[TraceEvent], predicate: impl Fn(&TraceEvent) -> bool) -> bool {
    trace.iter().any(predicate)
}

/// Creates an existential independence witness for a scenario.
pub(super) const fn independence_witness(
    watcher: &'static str,
    observed: &'static str,
    flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> IndependenceWitness {
    IndependenceWitness {
        watcher,
        observed,
        flag,
    }
}
