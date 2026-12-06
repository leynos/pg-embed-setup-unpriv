//! Loom scenarios for template readiness, retry, and lock independence.
//!
//! Every scenario drives the production
//! `ensure_template_exists_with_lock` through the traced fake backend, so the
//! assertions describe the shared orchestration rather than a parallel model.

mod failures;
mod success;

use loom::thread;

use super::harness::{TemplateHarness, WorkerReport};

/// Joins a worker, preserving the original panic payload on failure.
fn join_worker(handle: thread::JoinHandle<WorkerReport>) -> WorkerReport {
    match handle.join() {
        Ok(report) => report,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Runs two workers on one harness and sorts their reports by outcome.
fn run_workers(
    harness: &TemplateHarness,
    first: &'static str,
    second: &'static str,
) -> Vec<WorkerReport> {
    let first_harness = harness.clone();
    let second_harness = harness.clone();
    let first_thread = thread::spawn(move || first_harness.ensure_template(first));
    let second_thread = thread::spawn(move || second_harness.ensure_template(second));
    let mut reports = vec![join_worker(first_thread), join_worker(second_thread)];
    reports.sort_by(|left, right| left.outcome.cmp(&right.outcome));
    reports
}

/// Borrows the two sorted reports without assuming worker identity.
fn sorted_pair(reports: &[WorkerReport]) -> (&WorkerReport, &WorkerReport) {
    match reports {
        [first, second] => (first, second),
        _ => panic!("expected exactly two worker reports, got {}", reports.len()),
    }
}
