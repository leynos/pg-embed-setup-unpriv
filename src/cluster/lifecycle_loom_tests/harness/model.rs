//! Model types for the traced template fake backend.
//!
//! These types describe what the fake backend and its workers can observe:
//! per-name lifecycle states, scripted outcomes, and the ordered trace of
//! externally visible transitions and returns.

use std::{
    any::Any,
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use color_eyre::eyre::eyre;

use crate::error::{BootstrapError, BootstrapErrorKind};

/// Lifecycle state of one fake template database.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::cluster::lifecycle_loom_tests) enum TemplateState {
    /// No template exists under this name.
    Absent,
    /// The template database exists but setup has not completed.
    Created,
    /// The caller-provided setup callback is running.
    SetupInProgress,
    /// Setup completed successfully and later callers may reuse the template.
    Ready,
    /// A failed setup is being rolled back.
    RollbackInProgress,
    /// Rollback failed, so the partial template remains and is accepted later.
    Abandoned,
}

impl TemplateState {
    pub(in crate::cluster::lifecycle_loom_tests) const fn is_present(self) -> bool {
        !matches!(self, Self::Absent)
    }
}

/// What a worker observed when the orchestration call returned or unwound.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(in crate::cluster::lifecycle_loom_tests) enum WorkerOutcome {
    /// The call returned `Ok`.
    Success,
    /// The call returned an error; the rank distinguishes error kinds.
    Failure(u8, String),
    /// The call resumed a setup panic that the worker caught.
    Panic(String),
}

/// One worker's report, sorted with its peers rather than matched by identity.
#[derive(Debug)]
pub(in crate::cluster::lifecycle_loom_tests) struct WorkerReport {
    /// The observable outcome of the orchestration call.
    pub(in crate::cluster::lifecycle_loom_tests) outcome: WorkerOutcome,
    /// The structured error kind when the call returned an error.
    pub(in crate::cluster::lifecycle_loom_tests) kind: Option<BootstrapErrorKind>,
}

/// One ordered step in the model's observable trace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::cluster::lifecycle_loom_tests) enum TraceEvent {
    /// The shared orchestration checked whether the template exists.
    ExistenceChecked {
        /// Template name under test.
        template: &'static str,
        /// The answer the fake backend returned.
        exists: bool,
    },
    /// The fake existence check failed.
    ExistenceFailed {
        /// Template name under test.
        template: &'static str,
    },
    /// The fake backend created the template.
    Created {
        /// Template name under test.
        template: &'static str,
    },
    /// The fake backend refused or failed the creation.
    CreateFailed {
        /// Template name under test.
        template: &'static str,
    },
    /// The setup callback started.
    SetupStarted {
        /// Template name under test.
        template: &'static str,
    },
    /// The setup callback completed successfully.
    SetupCompleted {
        /// Template name under test.
        template: &'static str,
    },
    /// The setup callback returned an error.
    SetupFailed {
        /// Template name under test.
        template: &'static str,
    },
    /// A rollback attempt started.
    RollbackStarted {
        /// Template name under test.
        template: &'static str,
    },
    /// The rollback removed the partial template.
    RollbackCompleted {
        /// Template name under test.
        template: &'static str,
    },
    /// The rollback failed, leaving a partial template behind.
    RollbackFailed {
        /// Template name under test.
        template: &'static str,
    },
    /// A worker returned from or unwound out of the orchestration call.
    Returned {
        /// Template name under test.
        template: &'static str,
        /// What the worker observed.
        outcome: WorkerOutcome,
        /// The template state at the moment of return.
        state: TemplateState,
    },
}

/// Scripted answer for one global existence-check attempt.
#[derive(Clone, Copy, Debug)]
pub(in crate::cluster::lifecycle_loom_tests) enum ExistenceStep {
    /// Answer with the supplied presence flag.
    Answer(bool),
    /// Fail the existence check.
    Error,
}

/// Scripted answer for one global creation attempt.
#[derive(Clone, Copy, Debug)]
pub(in crate::cluster::lifecycle_loom_tests) enum CreateStep {
    /// Create the template.
    Ok,
    /// Fail the creation.
    Error,
}

/// Scripted answer for one global setup attempt.
#[derive(Clone, Copy, Debug)]
pub(in crate::cluster::lifecycle_loom_tests) enum SetupStep {
    /// Complete setup successfully.
    Ok,
    /// Fail setup with the supplied kind and message.
    Error {
        /// Structured error kind returned to the orchestration.
        kind: BootstrapErrorKind,
        /// Human-readable failure text.
        message: &'static str,
    },
}

/// Scripted answer for one global rollback attempt.
#[derive(Clone, Copy, Debug)]
pub(in crate::cluster::lifecycle_loom_tests) enum RollbackStep {
    /// Remove the partial template.
    Ok,
    /// Fail the rollback.
    Error {
        /// Human-readable failure text.
        message: &'static str,
    },
}

/// Existential witness for distinct-name progress.
///
/// The setup callback for `watcher` records whether `observed` is still
/// `SetupInProgress` when `watcher` completes. The flag lives outside the
/// model, so it records that some explored schedule exhibited independence.
pub(in crate::cluster::lifecycle_loom_tests) struct IndependenceWitness {
    pub(in crate::cluster::lifecycle_loom_tests) watcher: &'static str,
    pub(in crate::cluster::lifecycle_loom_tests) observed: &'static str,
    pub(in crate::cluster::lifecycle_loom_tests) flag: Arc<AtomicBool>,
}

impl IndependenceWitness {
    /// Records independence evidence in `flag`.
    pub(in crate::cluster::lifecycle_loom_tests) fn record(
        &self,
        completed: &str,
        observed: TemplateState,
    ) {
        if completed == self.watcher && observed == TemplateState::SetupInProgress {
            self.flag.store(true, Ordering::SeqCst);
        }
    }
}

/// Outcome scripts and optional witnesses for one model execution.
pub(in crate::cluster::lifecycle_loom_tests) struct HarnessScript {
    pub(in crate::cluster::lifecycle_loom_tests) existence: VecDeque<ExistenceStep>,
    pub(in crate::cluster::lifecycle_loom_tests) create: VecDeque<CreateStep>,
    pub(in crate::cluster::lifecycle_loom_tests) setup: VecDeque<SetupStep>,
    pub(in crate::cluster::lifecycle_loom_tests) rollback: VecDeque<RollbackStep>,
    pub(in crate::cluster::lifecycle_loom_tests) witness: Option<IndependenceWitness>,
}

impl HarnessScript {
    /// Starts a script whose unscripted attempts succeed or follow state.
    #[must_use]
    pub(in crate::cluster::lifecycle_loom_tests) const fn new() -> Self {
        Self {
            existence: VecDeque::new(),
            create: VecDeque::new(),
            setup: VecDeque::new(),
            rollback: VecDeque::new(),
            witness: None,
        }
    }

    /// Appends scripted existence outcomes, consumed by global attempt index.
    #[must_use]
    pub(in crate::cluster::lifecycle_loom_tests) fn existence(
        mut self,
        steps: impl IntoIterator<Item = ExistenceStep>,
    ) -> Self {
        self.existence.extend(steps);
        self
    }

    /// Appends scripted creation outcomes, consumed by global attempt index.
    #[must_use]
    pub(in crate::cluster::lifecycle_loom_tests) fn create(
        mut self,
        steps: impl IntoIterator<Item = CreateStep>,
    ) -> Self {
        self.create.extend(steps);
        self
    }

    /// Appends scripted setup outcomes, consumed by global attempt index.
    #[must_use]
    pub(in crate::cluster::lifecycle_loom_tests) fn setup(
        mut self,
        steps: impl IntoIterator<Item = SetupStep>,
    ) -> Self {
        self.setup.extend(steps);
        self
    }

    /// Appends scripted rollback outcomes, consumed by global attempt index.
    #[must_use]
    pub(in crate::cluster::lifecycle_loom_tests) fn rollback(
        mut self,
        steps: impl IntoIterator<Item = RollbackStep>,
    ) -> Self {
        self.rollback.extend(steps);
        self
    }

    /// Records when `watcher` completes setup while `observed` is in setup.
    #[must_use]
    pub(in crate::cluster::lifecycle_loom_tests) fn witness(
        mut self,
        witness: IndependenceWitness,
    ) -> Self {
        self.witness = Some(witness);
        self
    }
}

/// Builds the error the fake backend returns for a scripted failure.
pub(in crate::cluster::lifecycle_loom_tests) fn fake_error(message: &str) -> BootstrapError {
    BootstrapError::new(BootstrapErrorKind::Other, eyre!("{message}"))
}

/// Renders a panic payload for comparison, matching production's reporting.
pub(in crate::cluster::lifecycle_loom_tests) fn panic_message(
    payload: &(dyn Any + Send),
) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        return (*message).to_owned();
    }
    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }
    "non-string panic payload".to_owned()
}

/// Returns the number of events matching `predicate`.
pub(in crate::cluster::lifecycle_loom_tests) fn count_events(
    trace: &[TraceEvent],
    predicate: impl Fn(&TraceEvent) -> bool,
) -> usize {
    trace.iter().filter(|event| predicate(event)).count()
}

/// Returns the indices of events matching `predicate`, in trace order.
pub(in crate::cluster::lifecycle_loom_tests) fn event_positions(
    trace: &[TraceEvent],
    predicate: impl Fn(&TraceEvent) -> bool,
) -> Vec<usize> {
    trace
        .iter()
        .enumerate()
        .filter_map(|(index, event)| predicate(event).then_some(index))
        .collect()
}

/// Converts an error kind to the rank used by [`WorkerOutcome`].
pub(in crate::cluster::lifecycle_loom_tests) const fn kind_rank(kind: BootstrapErrorKind) -> u8 {
    kind as u8
}

#[cfg(test)]
mod tests {
    //! Native sanity checks for the harness helpers.

    use super::{TraceEvent, count_events, event_positions, kind_rank};
    use crate::error::BootstrapErrorKind;

    #[test]
    fn counts_and_positions_agree() {
        let events = [
            TraceEvent::Created {
                template: "template",
            },
            TraceEvent::SetupStarted {
                template: "template",
            },
        ];
        assert_eq!(count_events(&events, |_| true), 2);
        assert_eq!(event_positions(&events, |_| true), vec![0, 1]);
    }

    #[test]
    fn kind_rank_is_stable() {
        assert_eq!(
            kind_rank(BootstrapErrorKind::Other),
            kind_rank(BootstrapErrorKind::Other)
        );
    }
}
