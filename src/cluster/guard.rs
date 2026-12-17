//! Lifecycle guard for a running `PostgreSQL` cluster.
//!
//! [`ClusterGuard`] manages the non-`Send` components of a cluster's lifecycle:
//! worker shutdown and the tracing span. It is intentionally `!Send` to keep
//! the documented guard contract stable and to ensure shutdown happens on the
//! thread that created the cluster.
//!
//! # Architecture
//!
//! The guard holds:
//! - **Shutdown resources**: the runtime mode, bootstrap settings and the environment handed to
//!   every worker lifecycle call
//! - **Tracing span**: keeps the cluster's observability span alive
//!
//! # Drop Behaviour
//!
//! When dropped, the guard asks `pg_worker` to stop the cluster and then runs
//! the configured cleanup. No process environment is changed.
//!
//! # Thread Safety
//!
//! `ClusterGuard` is intentionally `!Send`. A guard is tied to the thread that
//! created its runtime and observability span; moving it would break that
//! ownership even though the environment no longer uses thread-local storage.

use std::{marker::PhantomData, rc::Rc};

use tracing::{info, warn};

use super::{runtime_mode::ClusterRuntime, shutdown};
use crate::{CleanupMode, TestBootstrapSettings, observability::LOG_TARGET};

/// Lifecycle guard for a running `PostgreSQL` cluster.
///
/// This guard manages cluster shutdown. It is intentionally `!Send` to keep the
/// documented ownership contract.
///
/// # Obtaining a Guard
///
/// Use [`TestCluster::new_split()`](super::TestCluster::new_split) to obtain
/// a handle and guard pair:
///
/// ```no_run
/// use pg_embedded_setup_unpriv::TestCluster;
///
/// let (handle, guard) = TestCluster::new_split()?;
/// // handle: ClusterHandle (Send + Sync)
/// // guard: ClusterGuard (!Send, manages lifecycle)
///
/// // When guard drops, the cluster shuts down
/// # Ok::<(), pg_embedded_setup_unpriv::BootstrapError>(())
/// ```
///
/// # Shared Cluster Pattern
///
/// For shared clusters that should run for the entire process lifetime,
/// the guard must be explicitly forgotten to prevent shutdown on drop.
/// Use [`std::mem::forget`] to keep the cluster running, and register
/// the shutdown hook so the postmaster is stopped on process exit:
///
/// ```no_run
/// use std::sync::OnceLock;
///
/// use pg_embedded_setup_unpriv::{ClusterHandle, TestCluster};
///
/// static SHARED: OnceLock<ClusterHandle> = OnceLock::new();
///
/// fn shared_handle() -> &'static ClusterHandle {
///     SHARED.get_or_init(|| {
///         let (handle, guard) = TestCluster::new_split().expect("cluster bootstrap failed");
///         handle
///             .register_shutdown_on_exit()
///             .expect("shutdown hook registration failed");
///         std::mem::forget(guard);
///         handle
///     })
/// }
/// ```
///
/// **Warning**: Dropping the guard shuts down the cluster. Do not use the
/// handle after the guard has been dropped unless the guard was forgotten.
#[derive(Debug)]
pub struct ClusterGuard {
    /// Runtime mode: either owns a runtime (sync) or runs on caller's runtime (async).
    pub(super) runtime: ClusterRuntime,
    /// Bootstrap settings needed for shutdown operations.
    pub(super) bootstrap: TestBootstrapSettings,
    /// Environment variables applied to the worker lifecycle.
    pub(super) env_vars: Vec<(String, Option<String>)>,
    /// Keeps the cluster span alive for the lifetime of the guard.
    pub(super) _cluster_span: tracing::Span,
    /// Set once an explicit stop has run, so drop does not stop again.
    pub(super) stopped: bool,
    /// `!Send` and `!Sync` so drops stay on the creating thread.
    _not_send_or_sync: PhantomData<Rc<()>>,
}

impl ClusterGuard {
    /// Builds a guard for a synchronous cluster that owns `runtime`.
    pub(super) const fn new_sync(
        runtime: ClusterRuntime,
        bootstrap: TestBootstrapSettings,
        env_vars: Vec<(String, Option<String>)>,
        cluster_span: tracing::Span,
    ) -> Self {
        Self {
            runtime,
            bootstrap,
            env_vars,
            _cluster_span: cluster_span,
            stopped: false,
            _not_send_or_sync: PhantomData,
        }
    }

    /// Builds a guard for an async cluster on the caller's runtime.
    #[cfg(feature = "async-api")]
    pub(super) const fn new_async(
        bootstrap: TestBootstrapSettings,
        env_vars: Vec<(String, Option<String>)>,
        cluster_span: tracing::Span,
    ) -> Self {
        Self {
            runtime: ClusterRuntime::Async,
            bootstrap,
            env_vars,
            _cluster_span: cluster_span,
            stopped: false,
            _not_send_or_sync: PhantomData,
        }
    }

    /// Overrides the cleanup mode used when the guard is dropped.
    ///
    /// # Examples
    /// ```no_run
    /// use pg_embedded_setup_unpriv::{CleanupMode, TestCluster};
    ///
    /// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    /// let (handle, guard) = TestCluster::new_split()?;
    /// let guard = guard.with_cleanup_mode(CleanupMode::None);
    /// # drop(handle);
    /// # drop(guard);
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub const fn with_cleanup_mode(mut self, cleanup_mode: CleanupMode) -> Self {
        self.bootstrap.cleanup_mode = cleanup_mode;
        self
    }
}

impl Drop for ClusterGuard {
    fn drop(&mut self) {
        if self.stopped {
            return;
        }
        self.perform_shutdown();
    }
}

impl ClusterGuard {
    /// Performs cluster shutdown, logging and delegating to the appropriate
    /// runtime path.
    fn perform_shutdown(&mut self) {
        let context = shutdown::stop_context(&self.bootstrap.settings);
        let is_async = self.runtime.is_async();
        info!(
            target: LOG_TARGET,
            context = %context,
            async_mode = is_async,
            "stopping embedded postgres cluster"
        );

        let drop_context = shutdown::DropContext {
            bootstrap: &self.bootstrap,
            env_vars: &self.env_vars,
            context: &context,
        };
        if is_async {
            shutdown::drop_async_cluster(drop_context);
        } else if let ClusterRuntime::Sync(ref runtime) = self.runtime {
            shutdown::drop_sync_cluster(runtime, drop_context);
        } else {
            // Should never happen: the async mode was handled above.
            warn!(
                target: LOG_TARGET,
                "sync drop reached an async runtime mode; skipping shutdown"
            );
        }
    }
}
