//! Unit tests for `TestCluster`.

use tracing::info_span;

use super::{
    TestCluster,
    guard::ClusterGuard,
    handle::ClusterHandle,
    runtime_mode::ClusterRuntime,
};
use crate::{
    CleanupMode,
    ExecutionPrivileges,
    observability::LOG_TARGET,
    test_support::dummy_settings,
};

#[test]
fn with_cleanup_mode_updates_the_guard() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build a current-thread runtime");
    let span = info_span!(target: LOG_TARGET, "test_cluster");
    let bootstrap = dummy_settings(ExecutionPrivileges::Unprivileged);
    let env_vars = bootstrap.environment.to_env();

    let handle = ClusterHandle::new(bootstrap.clone());
    let guard = ClusterGuard::new_sync(ClusterRuntime::Sync(runtime), bootstrap, env_vars, span);
    let cluster = TestCluster { handle, guard };

    let cluster_with_cleanup = cluster.with_cleanup_mode(CleanupMode::None);

    assert_eq!(
        cluster_with_cleanup.guard.bootstrap.cleanup_mode,
        CleanupMode::None
    );
    // The dummy settings have no worker, so a normal drop would log a missing
    // worker warning; forget the guard so this unit test stays focused.
    std::mem::forget(cluster_with_cleanup.guard);
    drop(cluster_with_cleanup.handle);
}
