//! Unit tests for the lifecycle helpers in `shared_singleton`.
//!
//! They check that a guard is dropped, not leaked, when the shutdown hook
//! cannot be registered, without starting a cluster.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::*;
use crate::{ExecutionPrivileges, test_support::dummy_settings};

struct DropProbe(Arc<AtomicBool>);

impl Drop for DropProbe {
    fn drop(&mut self) { self.0.store(true, Ordering::SeqCst); }
}

#[test]
fn registration_failure_drops_guard_instead_of_leaking_shared_handle() {
    let was_dropped = Arc::new(AtomicBool::new(false));
    let handle = ClusterHandle::from(dummy_settings(ExecutionPrivileges::Unprivileged));
    let guarded = DropProbe(Arc::clone(&was_dropped));

    let result = leak_shared_handle_after_shutdown_hook(handle, guarded, |_| {
        Err(BootstrapError::from(color_eyre::eyre::eyre!(
            "injected shutdown hook failure"
        )))
    });

    assert!(
        result.is_err(),
        "shared-handle initialization should fail when shutdown hook registration fails"
    );
    assert!(
        was_dropped.load(Ordering::SeqCst),
        concat!(
            "guard must drop on registration failure so postmaster.pid is removed ",
            "and no orphaned PostgreSQL process remains"
        )
    );
}
