//! Shared fixtures for tests that need bootstrap scaffolding.

use std::{sync::Arc, time::Duration};

use camino::Utf8PathBuf;
use color_eyre::eyre::{Result, eyre};
use postgresql_embedded::Settings;
#[cfg(not(doc))]
use rstest::fixture;
use tokio::runtime::{Builder, Runtime};

use super::environment::injected_env;
use crate::{
    CleanupMode,
    ClusterHandle,
    ExecutionMode,
    ExecutionPrivileges,
    TestBootstrapEnvironment,
    TestBootstrapSettings,
    TestCluster,
};

/// Builds a single-threaded Tokio runtime for synchronous tests.
///
/// # Examples
/// ```rust
/// use pg_embedded_setup_unpriv::test_support::test_runtime;
///
/// # fn demo() -> color_eyre::eyre::Result<()> {
/// let runtime = test_runtime()?;
/// # drop(runtime);
/// # Ok(())
/// # }
/// # demo().unwrap();
/// ```
pub fn test_runtime() -> Result<Runtime> {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| eyre!(err))
}

/// Creates a deterministic sandboxed environment description for tests.
///
/// # Examples
/// ```rust
/// use pg_embedded_setup_unpriv::test_support::dummy_environment;
///
/// let env = dummy_environment();
/// assert_eq!(env.timezone, "UTC");
/// ```
#[must_use]
pub fn dummy_environment() -> TestBootstrapEnvironment {
    TestBootstrapEnvironment {
        home: Utf8PathBuf::from("/tmp/pg-home"),
        xdg_cache_home: Utf8PathBuf::from("/tmp/pg-cache"),
        xdg_runtime_dir: Utf8PathBuf::from("/tmp/pg-run"),
        pgpass_file: Utf8PathBuf::from("/tmp/.pgpass"),
        tz_dir: Some(Utf8PathBuf::from("/usr/share/zoneinfo")),
        timezone: "UTC".into(),
    }
}

/// Synthesizes bootstrap settings for unit tests targeting the invoker logic.
///
/// # Examples
/// ```rust
/// use pg_embedded_setup_unpriv::{ExecutionPrivileges, test_support::dummy_settings};
///
/// let settings = dummy_settings(ExecutionPrivileges::Unprivileged);
/// assert_eq!(settings.privileges, ExecutionPrivileges::Unprivileged);
/// ```
#[must_use]
pub fn dummy_settings(privileges: ExecutionPrivileges) -> TestBootstrapSettings {
    TestBootstrapSettings {
        privileges,
        execution_mode: match privileges {
            ExecutionPrivileges::Unprivileged => ExecutionMode::InProcess,
            ExecutionPrivileges::Root => ExecutionMode::Subprocess,
        },
        settings: Settings::default(),
        environment: dummy_environment(),
        worker_binary: None,
        setup_timeout: Duration::from_mins(3),
        start_timeout: Duration::from_mins(1),
        shutdown_timeout: Duration::from_secs(15),
        cleanup_mode: CleanupMode::default(),
        binary_cache_dir: None,
        orphan_watcher_enabled: true,
        extensions: None,
        installed_extensions: Vec::new(),
        runtime_preflight: crate::RuntimePreflight::default(),
    }
}

#[must_use]
#[cfg_attr(not(doc), fixture)]
pub fn test_cluster() -> TestCluster {
    let cluster = match TestCluster::new_with_env(Arc::new(injected_env())) {
        Ok(cluster) => cluster,
        Err(err) => {
            panic!("SKIP-TEST-CLUSTER: test_cluster fixture failed to start PostgreSQL: {err:?}")
        }
    };
    cluster
}

// Re-export shared singleton functions from submodules.
pub use super::{
    shared_legacy::shared_cluster,
    shared_singleton::{shared_cluster_handle, shared_cluster_handle_with},
};

// ============================================================================
// Fixture functions
// ============================================================================

/// rstest fixture returning a shared `TestCluster` reference.
///
/// Panics if the cluster cannot be started, enabling tests to fail fast
/// with a clear error message.
#[must_use]
#[cfg_attr(not(doc), fixture)]
pub fn shared_test_cluster() -> &'static TestCluster {
    match shared_cluster() {
        Ok(cluster) => cluster,
        Err(err) => panic!(
            "SKIP-TEST-CLUSTER: shared_test_cluster fixture failed to start PostgreSQL: {err:?}"
        ),
    }
}

/// rstest fixture returning a shared `ClusterHandle` reference.
///
/// This fixture is `Send + Sync`, making it suitable for use with rstest
/// timeouts and other thread-safe contexts.
///
/// Panics if the cluster cannot be started, enabling tests to fail fast
/// with a clear error message.
///
/// # Examples
///
/// ```ignore
/// use rstest::rstest;
/// use pg_embedded_setup_unpriv::test_support::shared_test_cluster_handle;
/// use pg_embedded_setup_unpriv::ClusterHandle;
///
/// #[rstest]
/// #[timeout(std::time::Duration::from_secs(30))]
/// fn test_with_shared_cluster(shared_test_cluster_handle: &'static ClusterHandle) {
///     assert!(shared_test_cluster_handle.database_exists("postgres").unwrap());
/// }
/// ```
#[must_use]
#[cfg_attr(not(doc), fixture)]
pub fn shared_test_cluster_handle() -> &'static ClusterHandle {
    match shared_cluster_handle() {
        Ok(handle) => handle,
        Err(err) => panic!(
            "SKIP-TEST-CLUSTER: shared_test_cluster_handle fixture failed to start PostgreSQL: \
             {err:?}"
        ),
    }
}
