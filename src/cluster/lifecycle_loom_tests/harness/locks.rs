//! Loom lock provider for the template models.
//!
//! This mirrors the production `StdTemplateLocks` contract with Loom-tracked
//! primitives: one mutex per template name, created on first use and held only
//! for the requested operation.

use std::collections::BTreeMap;

use loom::sync::{Arc, Mutex};

use super::super::super::lifecycle_template::TemplateLockOps;

/// Loom lock provider replacing the production `DashMap` registry.
pub(super) struct LoomTemplateLocks {
    locks: Mutex<BTreeMap<String, Arc<Mutex<()>>>>,
}

impl LoomTemplateLocks {
    /// Creates an empty per-name lock registry.
    pub(super) fn new() -> Self {
        Self {
            locks: Mutex::new(BTreeMap::new()),
        }
    }
}

impl TemplateLockOps for LoomTemplateLocks {
    fn with_template_lock<R>(&self, template_name: &str, operation: impl FnOnce() -> R) -> R {
        let lock = {
            let mut locks = self
                .locks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            locks
                .entry(template_name.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        operation()
    }
}
