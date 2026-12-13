//! Shutdown and cleanup logic for `TestCluster`.
//!
//! Every cluster lifecycle runs through `pg_worker`, so shutdown always asks
//! the worker to stop the server, then removes the directories the cleanup mode
//! allows. The worker runs as the cluster's own user, so a second pass in the
//! invoker's security context removes any parent directory the worker could not
//! unlink. The async drop path remains best-effort because a dropped future has
//! no runtime to await on.

use std::fmt::Display;

use postgresql_embedded::Settings;

use super::{
    cleanup,
    runtime::build_runtime,
    worker_invoker::WorkerInvoker as ClusterWorkerInvoker,
    worker_operation,
};
use crate::{TestBootstrapSettings, error::BootstrapResult, observability::LOG_TARGET};

/// Context for cluster drop operations.
#[derive(Clone, Copy)]
pub(super) struct DropContext<'a> {
    pub(super) bootstrap: &'a TestBootstrapSettings,
    pub(super) env_vars: &'a [(String, Option<String>)],
    pub(super) context: &'a str,
}

/// Builds a context string for logging shutdown operations.
pub(super) fn stop_context(settings: &Settings) -> String {
    let data_dir = settings.data_dir.display();
    let version = settings.version.to_string();
    format!("version {version}, data_dir {data_dir}")
}

/// Logs the start of an async stop operation.
#[cfg(feature = "async-api")]
pub(super) fn log_async_stop(context: &str, is_managed_via_worker: bool) {
    tracing::info!(
        target: LOG_TARGET,
        context = %context,
        worker_managed = is_managed_via_worker,
        async_mode = true,
        "stopping embedded postgres cluster"
    );
}

/// Stops a worker-managed cluster asynchronously.
#[cfg(feature = "async-api")]
pub(super) async fn stop_worker_managed_async(
    bootstrap: &TestBootstrapSettings,
    env_vars: &[(String, Option<String>)],
    context: &str,
) -> BootstrapResult<()> {
    let owned_bootstrap = bootstrap.clone();
    let owned_env_vars = env_vars.to_vec();
    let owned_context = context.to_owned();
    tokio::task::spawn_blocking(move || {
        stop_via_worker_sync(&owned_bootstrap, &owned_env_vars, &owned_context)
    })
    .await
    .map_err(|err| {
        crate::error::BootstrapError::from(color_eyre::eyre::eyre!(
            "worker stop task panicked: {err}"
        ))
    })?
}

/// Synchronous worker stop for use with `spawn_blocking`.
#[cfg(feature = "async-api")]
pub(super) fn stop_via_worker_sync(
    bootstrap: &TestBootstrapSettings,
    env_vars: &[(String, Option<String>)],
    context: &str,
) -> BootstrapResult<()> {
    let runtime = build_runtime()?;
    stop_worker_managed_with_runtime(&runtime, bootstrap, env_vars, context)
}

fn stop_worker_managed_with_runtime(
    runtime: &tokio::runtime::Runtime,
    bootstrap: &TestBootstrapSettings,
    env_vars: &[(String, Option<String>)],
    context: &str,
) -> BootstrapResult<()> {
    let invoker = ClusterWorkerInvoker::new(runtime, bootstrap, env_vars);
    let result = invoker.invoke_worker(worker_operation::WorkerOperation::Stop);
    if let Err(err) = &result {
        warn_stop_failure(context, err);
    }
    if result.is_ok() {
        // The worker runs as the cluster's service user, which owns the data
        // tree but not the root-owned parent the install directory sits under.
        // Removing a derived install tree therefore happens here, in the
        // invoker's own security context, as it did before every lifecycle
        // moved into the worker.
        cleanup::cleanup_worker_managed_with_runtime(runtime, bootstrap, env_vars, context);
        cleanup_in_own_context(bootstrap, context);
    }
    result
}

/// Removes directories the worker cannot, using the invoker's own identity.
///
/// The worker runs as the cluster's service user, which owns the data tree but
/// not necessarily the parent a derived install directory sits under. Running
/// the in-process cleanup afterwards lets the invoker unlink what the worker
/// could not; a directory the worker already removed is reported as missing,
/// so the repetition is harmless.
fn cleanup_in_own_context(bootstrap: &TestBootstrapSettings, context: &str) {
    cleanup::cleanup_in_process(bootstrap.cleanup_mode, &bootstrap.settings, context);
}

/// Synchronous drop path: stops the cluster using the owned runtime.
pub(super) fn drop_sync_cluster(runtime: &tokio::runtime::Runtime, ctx: DropContext<'_>) {
    let DropContext {
        bootstrap,
        env_vars,
        context,
    } = ctx;

    drop(stop_worker_managed_with_runtime(
        runtime, bootstrap, env_vars, context,
    ));
}

/// Best-effort cleanup for async clusters dropped without `stop_async()`.
///
/// Attempts to spawn the worker stop on the current runtime handle if one is
/// available.
pub(super) fn drop_async_cluster(ctx: DropContext<'_>) {
    let DropContext {
        bootstrap,
        env_vars,
        context,
    } = ctx;

    warn_async_drop_without_stop(context);
    drop_async_worker_managed(bootstrap, env_vars, context);
}

/// Best-effort worker stop for async clusters dropped without `stop_async()`.
fn drop_async_worker_managed(
    bootstrap: &TestBootstrapSettings,
    env_vars: &[(String, Option<String>)],
    context: &str,
) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        error_no_runtime_for_cleanup(context);
        return;
    };

    let owned_bootstrap = bootstrap.clone();
    let owned_env_vars = env_vars.to_vec();
    let owned_context = context.to_owned();

    drop(handle.spawn(spawn_worker_stop_task(
        owned_bootstrap,
        owned_env_vars,
        owned_context,
    )));
}

/// Spawns a blocking task to stop a worker-managed cluster.
///
/// Used by the async drop path to invoke the worker stop operation without
/// blocking the current async context.
pub(super) async fn spawn_worker_stop_task(
    bootstrap: TestBootstrapSettings,
    env_vars: Vec<(String, Option<String>)>,
    context: String,
) {
    handle_worker_stop_join(
        tokio::task::spawn_blocking(move || worker_stop_sync(&bootstrap, &env_vars, &context))
            .await,
    );
}

/// Handles the result of a worker stop task join.
fn handle_worker_stop_join(result: Result<(), tokio::task::JoinError>) {
    if let Err(err) = result {
        tracing::error!(
            target: LOG_TARGET,
            error = %err,
            "worker stop task panicked during async drop"
        );
    }
}

/// Synchronous worker stop for async drop cleanup.
///
/// Builds a temporary runtime to invoke the worker stop operation.
fn worker_stop_sync(
    bootstrap: &TestBootstrapSettings,
    env_vars: &[(String, Option<String>)],
    context: &str,
) {
    let Ok(runtime) = build_runtime() else {
        tracing::error!(
            target: LOG_TARGET,
            "failed to build runtime for worker stop during async drop"
        );
        return;
    };

    drop(stop_worker_managed_with_runtime(
        &runtime, bootstrap, env_vars, context,
    ));
}

/// Logs a warning when an async cluster is dropped without calling `stop_async()`.
pub(super) fn warn_async_drop_without_stop(context: &str) {
    tracing::warn!(
        target: LOG_TARGET,
        context = %context,
        concat!(
            "async TestCluster dropped without calling stop_async(); ",
            "attempting best-effort cleanup"
        )
    );
}

/// Logs an error when no runtime is available for cleanup.
pub(super) fn error_no_runtime_for_cleanup(context: &str) {
    tracing::error!(
        target: LOG_TARGET,
        context = %context,
        "no async runtime available for cleanup; resources may leak"
    );
}

/// Logs a warning when stopping the cluster fails.
pub(super) fn warn_stop_failure(context: &str, err: &impl Display) {
    tracing::warn!(
        "SKIP-TEST-CLUSTER: failed to stop embedded postgres instance ({}): {}",
        context,
        err
    );
}

/// Logs a warning when stopping the cluster times out.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "retained for the shutdown warning contract; the worker enforces the timeout \
                  inside the child process"
    )
)]
pub(super) fn warn_stop_timeout(timeout_secs: u64, context: &str) {
    tracing::warn!(
        "SKIP-TEST-CLUSTER: stop() timed out after {timeout_secs}s ({context}); proceeding with \
         drop"
    );
}

#[cfg(test)]
#[path = "shutdown_tests.rs"]
mod tests;
