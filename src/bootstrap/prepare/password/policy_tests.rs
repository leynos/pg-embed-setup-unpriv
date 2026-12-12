//! Policy decisions against an in-memory store.
//!
//! These tests prove the decision table and the failure propagation without
//! staging a directory. The real filesystem adapter and its error messages
//! stay covered by `password_tests.rs`.

use std::cell::{Cell, RefCell};

use color_eyre::eyre::eyre;

use super::{PasswordDecision, PasswordStore, decide_password, query_stored_password};
use crate::{
    bootstrap::prepare::password::PasswordQueryFailure,
    error::{BootstrapError, BootstrapErrorKind},
    observability::PasswordReuseOutcomeMetric,
};

/// A store that records which questions the policy asked.
#[derive(Default)]
struct RecordingStore {
    has_cluster: bool,
    password: Option<&'static str>,
    calls: RefCell<Vec<&'static str>>,
}

impl RecordingStore {
    /// A store for a cluster that holds `password`.
    const fn with_password(password: &'static str) -> Self {
        Self {
            has_cluster: true,
            password: Some(password),
            calls: RefCell::new(Vec::new()),
        }
    }

    /// Returns the questions asked, in order.
    fn calls(&self) -> Vec<&'static str> { self.calls.borrow().clone() }
}

impl PasswordStore for RecordingStore {
    fn has_cluster(&self) -> Result<bool, PasswordQueryFailure> {
        self.calls.borrow_mut().push("has_cluster");
        Ok(self.has_cluster)
    }

    fn stored_password(&self) -> Result<String, PasswordQueryFailure> {
        self.calls.borrow_mut().push("stored_password");
        Ok(self.password.unwrap_or_default().to_owned())
    }
}

/// A store whose probe or read fails with a bounded label.
struct FailingStore {
    probe_fails: bool,
    read_calls: Cell<usize>,
}

impl FailingStore {
    /// A store that fails at the probe or at reading the password.
    const fn new(probe_fails: bool) -> Self {
        Self {
            probe_fails,
            read_calls: Cell::new(0),
        }
    }
}

impl PasswordStore for FailingStore {
    fn has_cluster(&self) -> Result<bool, PasswordQueryFailure> {
        if self.probe_fails {
            return Err(staged_failure(
                "probe_failed",
                PasswordReuseOutcomeMetric::ProbeFailed,
            ));
        }
        Ok(true)
    }

    fn stored_password(&self) -> Result<String, PasswordQueryFailure> {
        self.read_calls.set(self.read_calls.get() + 1);
        Err(staged_failure(
            "missing_file",
            PasswordReuseOutcomeMetric::MissingFile,
        ))
    }
}

/// A cluster whose password read fails with the given category.
struct RefusingStore {
    outcome: &'static str,
    metric: PasswordReuseOutcomeMetric,
}

impl PasswordStore for RefusingStore {
    fn has_cluster(&self) -> Result<bool, PasswordQueryFailure> { Ok(true) }

    fn stored_password(&self) -> Result<String, PasswordQueryFailure> {
        Err(staged_failure(self.outcome, self.metric))
    }
}

/// Builds the failure the fake returns.
fn staged_failure(
    outcome: &'static str,
    metric: PasswordReuseOutcomeMetric,
) -> PasswordQueryFailure {
    PasswordQueryFailure {
        outcome,
        metric,
        error: BootstrapError::new(
            BootstrapErrorKind::ClusterPasswordUnreadable,
            eyre!("staged policy failure"),
        ),
    }
}

/// An explicit password wins before the store is consulted at all.
#[test]
fn explicit_password_short_circuits_the_store() {
    let store = RecordingStore::with_password("stored-secret");
    let decision = decide_password(&store, true).expect("an explicit password is a decision");
    assert_eq!(decision, PasswordDecision::ExplicitPassword);
    assert!(
        store.calls().is_empty(),
        "the store must not be consulted: {:?}",
        store.calls()
    );
}

/// No cluster is a decision, not a read of a password that cannot exist.
#[test]
fn no_cluster_does_not_read_the_password() {
    let store = RecordingStore::default();
    let decision = decide_password(&store, false).expect("no cluster is a decision");
    assert_eq!(decision, PasswordDecision::NoCluster);
    assert_eq!(store.calls(), vec!["has_cluster"]);
}

/// A cluster's stored password is the one the decision returns.
#[test]
fn a_cluster_password_is_adopted() {
    let store = RecordingStore::with_password("stored-secret");
    let decision = decide_password(&store, false).expect("a stored password is a decision");
    assert_eq!(
        decision,
        PasswordDecision::Reuse("stored-secret".to_owned())
    );
    assert_eq!(store.calls(), vec!["has_cluster", "stored_password"]);
}

/// The query reports no cluster without asking for a password.
#[test]
fn the_query_returns_none_without_reading() {
    let store = RecordingStore::default();
    let stored = query_stored_password(&store).expect("no cluster is not an error");
    assert_eq!(stored, None);
    assert_eq!(store.calls(), vec!["has_cluster"]);
}

/// The query returns the stored password for an existing cluster.
#[test]
fn the_query_returns_the_stored_password() {
    let store = RecordingStore::with_password("stored-secret");
    let stored = query_stored_password(&store).expect("the cluster has a password");
    assert_eq!(stored, Some("stored-secret".to_owned()));
}

/// The decision's `Debug` rendering never echoes the adopted password.
///
/// A derived `Debug` would print the `Reuse` payload, so this test fails if
/// the manual redaction is replaced by a derive.
#[test]
fn the_decision_debug_redacts_the_adopted_password() {
    let decision = PasswordDecision::Reuse("stored-secret".to_owned());
    let rendered = format!("{decision:?}");
    assert!(
        rendered.contains("Reuse(<redacted>)"),
        "the decision must name the redacted rendering: {rendered}"
    );
    assert!(
        !rendered.contains("stored-secret"),
        "the decision must not render the password: {rendered}"
    );
}

/// A probe failure keeps its bounded label and never reads the password.
#[test]
fn a_probe_failure_is_propagated_unchanged() {
    let store = FailingStore::new(true);
    let failure =
        decide_password(&store, false).expect_err("a failed probe must stop the decision");
    assert_eq!(failure.outcome, "probe_failed");
    assert_eq!(failure.metric, PasswordReuseOutcomeMetric::ProbeFailed);
    assert_eq!(store.read_calls.get(), 0, "a failed probe must not read");
}

/// A read failure keeps its bounded label for the command to publish.
#[test]
fn a_missing_password_is_propagated_unchanged() {
    let store = FailingStore::new(false);
    let failure = query_stored_password(&store).expect_err("a missing password must fail");
    assert_eq!(failure.outcome, "missing_file");
    assert_eq!(failure.metric, PasswordReuseOutcomeMetric::MissingFile);
    assert_eq!(store.read_calls.get(), 1, "the read failed once");
}

/// Every password refusal category keeps its bounded label.
#[test]
fn each_password_refusal_is_propagated_unchanged() {
    let cases = [
        ("missing_file", PasswordReuseOutcomeMetric::MissingFile),
        (
            "unreadable_file",
            PasswordReuseOutcomeMetric::UnreadableFile,
        ),
        ("empty_file", PasswordReuseOutcomeMetric::EmptyFile),
    ];
    for (outcome, metric) in cases {
        let store = RefusingStore { outcome, metric };
        let failure = query_stored_password(&store).expect_err("a refused password must fail");
        assert_eq!(failure.outcome, outcome);
        assert_eq!(failure.metric, metric);
    }
}
