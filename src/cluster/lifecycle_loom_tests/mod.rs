//! Loom checks for template database lifecycle coordination.
//!
//! The models drive the production `ensure_template_exists_with_lock` through
//! a traced fake backend. They assert what each caller observed at the moment
//! it returned, rather than final counters, and they explore contended setup
//! failure, rollback, retry, and distinct-name schedules.
//!
//! Bounds come from [`crate::loom_model`]. The models prove properties of the
//! shared orchestration; native conformance tests in
//! `lifecycle_template::lock_conformance_tests` cover the production lock
//! adapter and the real unwind path.

mod harness;
mod scenarios;
