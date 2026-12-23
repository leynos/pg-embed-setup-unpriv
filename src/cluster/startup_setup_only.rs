//! Setup-only lifecycle used by the CLI binary: download and `initdb` without
//! starting the server, with the same post-setup hook as a full start.
//!
//! Setup runs in `pg_worker`, so no process environment is applied by the
//! caller.

use tokio::runtime::Runtime;
use tracing::info;

use super::{
    ClusterWorkerInvoker,
    InstallLock,
    LifecycleStep,
    PostSetup,
    cache_config_from_bootstrap,
    cache_diagnostics,
    cache_integration,
    cache_validation,
    invoke_root_operation,
    log_lifecycle_start,
    run_post_setup,
};
use crate::{
    ExecutionPrivileges,
    TestBootstrapSettings,
    cache::BinaryCacheConfig,
    cluster::worker_invoker::require_worker,
    error::BootstrapResult,
    observability::LOG_TARGET,
    runtime_check::{check_staged_executables, explain_setup_failure},
};

/// Performs `PostgreSQL` setup (download + `initdb`) without starting the server.
///
/// This entry point is intended for the CLI binary, which prepares the
/// installation and data directory so that a subsequent `TestCluster::new()`
/// can reuse the cached binaries without a redundant download.
///
/// The cache directory was materialized during bootstrap, so no environment
/// is read here and none is changed.
pub(crate) fn setup_postgres_only(
    bootstrap: TestBootstrapSettings,
) -> BootstrapResult<TestBootstrapSettings> {
    require_worker(&bootstrap)?;
    let cache_config = cache_config_from_bootstrap(&bootstrap);
    let env_vars = bootstrap.environment.to_env();

    crate::cluster::runtime::run_with_runtime("setup_postgres_only", move |runtime| {
        setup_lifecycle(runtime, bootstrap, &env_vars, &cache_config)
    })
}

/// Drives the setup-only lifecycle (download + `initdb`), populating the
/// binary cache on a miss.
pub(in crate::cluster) fn setup_lifecycle(
    runtime: &Runtime,
    mut bootstrap: TestBootstrapSettings,
    env_vars: &[(String, Option<String>)],
    cache_config: &BinaryCacheConfig,
) -> BootstrapResult<TestBootstrapSettings> {
    require_worker(&bootstrap)?;
    let privileges = bootstrap.privileges;
    log_lifecycle_start(privileges, &bootstrap, false);
    // The same install-tree lock a full start takes (#261).
    let _setup = crate::cluster::setup_lock::SetupLock::acquire(&bootstrap)?;

    let version_req = bootstrap.settings.version.clone();
    let cache_hit =
        cache_integration::try_use_binary_cache(cache_config, &version_req, &mut bootstrap);

    check_staged_executables(&bootstrap)?;
    let origin = cache_validation::inspect_install(&bootstrap, cache_hit)?;
    setup_with_privileges(privileges, runtime, &mut bootstrap, env_vars)
        .map_err(|err| explain_setup_failure(&bootstrap, err))
        .map_err(|err| {
            cache_diagnostics::note_rejected_entry(
                cache_config,
                &version_req,
                &bootstrap.settings,
                err,
            )
        })?;
    run_post_setup(
        &mut bootstrap,
        PostSetup {
            cache_config,
            cache_hit,
            origin,
            install_lock: InstallLock::Held,
        },
    )?;
    log_setup_complete(privileges, cache_hit);

    Ok(bootstrap)
}

/// Runs the `Setup` operation through the worker (no `Start`).
pub(in crate::cluster) fn setup_with_privileges(
    _privileges: ExecutionPrivileges,
    runtime: &Runtime,
    bootstrap: &mut TestBootstrapSettings,
    env_vars: &[(String, Option<String>)],
) -> BootstrapResult<()> {
    require_worker(bootstrap)?;
    let invoker = ClusterWorkerInvoker::new(runtime, bootstrap, env_vars);
    invoke_root_operation(&invoker, LifecycleStep::Setup)
}

/// Logs completion of the setup-only lifecycle.
fn log_setup_complete(privileges: ExecutionPrivileges, cache_hit: bool) {
    info!(
        target: LOG_TARGET,
        privileges = ?privileges,
        cache_hit,
        "embedded postgres setup complete (server not started)"
    );
}
