//! Bootstraps embedded `PostgreSQL` while adapting to the caller's privileges.
//!
//! Provides [`bootstrap_for_tests`] so suites can retrieve structured settings and
//! prepared environment variables without reimplementing bootstrap orchestration.
mod config;
mod env;
mod env_api;
mod env_types;
mod mode;
mod prepare;
mod source;

#[cfg(test)]
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub use config::TestBootstrapConfig;
pub(crate) use env::discover_worker_from_path_with_env;
pub use env::{TestBootstrapEnvironment, find_timezone_dir};
pub use env_api::{
    bootstrap_for_tests,
    bootstrap_for_tests_with,
    bootstrap_for_tests_with_config_and_env,
    bootstrap_for_tests_with_env,
    run,
    run_with_env,
};
#[cfg(test)]
pub(crate) use env_api::{orchestrate_bootstrap, validate_backend_selection};
pub use mode::{ExecutionMode, ExecutionPrivileges, detect_execution_privileges};
pub(crate) use mode::{root_privilege_drop_supported, unsupported_root_privilege_drop_error};
use postgresql_embedded::Settings;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use prepare::is_watching;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use prepare::watch_slot_owner;
pub(crate) use prepare::{
    ClaimGuard,
    claim_guard_at,
    claim_guard_for,
    derived_slot_parent,
    has_live_peers,
    has_live_slots_in,
};
pub use prepare::{
    PasswordReuseOutcome,
    default_paths_under,
    reuse_existing_password,
    stored_cluster_password,
};
#[cfg(target_os = "linux")]
pub(crate) use prepare::{release_watcher, watch_slot_owner_with, watcher_enabled};
use serde::{Deserialize, Serialize};
pub(crate) use source::ConfigSource;

use self::prepare::DataLayout;
#[cfg(test)]
use crate::PgEnvCfg;
#[cfg(test)]
use crate::error::BootstrapResult;
use crate::{
    error::Result as CrateResult,
    extensions::{ExtensionRequest, InstalledExtension},
    runtime_check::RuntimePreflight,
};

const DEFAULT_SETUP_TIMEOUT: Duration = Duration::from_mins(3);
const DEFAULT_START_TIMEOUT: Duration = Duration::from_mins(1);

#[cfg(test)]
type SetupOnlyLifecycleHook =
    Arc<dyn Fn(TestBootstrapSettings) -> BootstrapResult<()> + Send + Sync>;

#[cfg(test)]
static SETUP_ONLY_LIFECYCLE_HOOK: OnceLock<Mutex<Option<SetupOnlyLifecycleHook>>> = OnceLock::new();

#[derive(Clone, Copy)]
pub(super) enum BootstrapKind {
    Default,
    Test,
}

impl BootstrapKind {
    /// Returns the data layout this kind of bootstrap needs (ADR 005).
    ///
    /// The setup-only `run` initializes a cluster to be used later, possibly
    /// by another process, so it keeps the persistent `data` directory. A test
    /// bootstrap takes a per-cluster slot that dies with its process.
    const fn data_layout(self) -> DataLayout {
        match self {
            Self::Default => DataLayout::Persistent,
            Self::Test => DataLayout::PerCluster,
        }
    }
}

/// Controls cleanup behaviour when a cluster is dropped.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize, Default)]
pub enum CleanupMode {
    /// Remove only the data directory.
    #[default]
    DataOnly,
    /// Remove both the data and installation directories.
    Full,
    /// Skip cleanup entirely, keeping every directory (useful for debugging).
    None,
}

/// Structured settings returned from [`bootstrap_for_tests`].
#[derive(Debug, Clone)]
pub struct TestBootstrapSettings {
    /// Privilege level detected for the current process.
    pub privileges: ExecutionPrivileges,
    /// Strategy for executing `PostgreSQL` lifecycle commands.
    pub execution_mode: ExecutionMode,
    /// `PostgreSQL` configuration prepared for the embedded instance.
    pub settings: Settings,
    /// Environment variables required to exercise the embedded instance.
    pub environment: TestBootstrapEnvironment,
    /// Optional path to the helper binary used for subprocess execution.
    pub worker_binary: Option<camino::Utf8PathBuf>,
    /// Maximum time to allow the worker to complete the setup phase.
    pub setup_timeout: Duration,
    /// Maximum time to allow the worker to complete the start phase.
    pub start_timeout: Duration,
    /// Grace period granted to `PostgreSQL` during drop before teardown proceeds regardless.
    pub shutdown_timeout: Duration,
    /// Controls cleanup behaviour when the cluster drops.
    pub cleanup_mode: CleanupMode,
    /// Binary cache directory resolved during bootstrap.
    ///
    /// The explicit `PG_BINARY_CACHE_DIR` or `binary_cache_dir` configuration
    /// wins; otherwise the directory is resolved from the same environment
    /// source that supplied the rest of the bootstrap inputs. The value is
    /// materialized here so a later cluster start needs no environment read.
    pub binary_cache_dir: Option<camino::Utf8PathBuf>,
    /// Whether the Linux orphan watcher may be armed for this cluster.
    ///
    /// Resolved from `PG_EMBED_ORPHAN_WATCHER` during bootstrap, so a start
    /// needs no second read of the caller's environment. Always `true` on
    /// platforms without the watcher.
    pub orphan_watcher_enabled: bool,
    /// Extensions to install before the server starts, from `PG_EXTENSIONS*`.
    pub extensions: Option<ExtensionRequest>,
    /// What the extension hook installed, filled in once the cluster started.
    pub installed_extensions: Vec<InstalledExtension>,
    /// Whether staged binaries are checked for unresolved shared libraries.
    pub runtime_preflight: RuntimePreflight,
}

/// Executes the setup-only lifecycle for CLI invocations.
///
/// Keeping this as a dedicated helper keeps the public `run()` flow linear:
/// bootstrap preparation first, then setup lifecycle execution.
fn run_setup_only_lifecycle(bootstrap: TestBootstrapSettings) -> CrateResult<()> {
    #[cfg(test)]
    {
        let installed_setup_hook = SETUP_ONLY_LIFECYCLE_HOOK
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(setup_hook) = installed_setup_hook {
            return setup_hook(bootstrap).map_err(Into::into);
        }
    }

    crate::cluster::setup_postgres_only(bootstrap)?;
    Ok(())
}

#[cfg(test)]
pub(crate) struct SetupOnlyLifecycleHookGuard;

#[cfg(test)]
impl Drop for SetupOnlyLifecycleHookGuard {
    fn drop(&mut self) {
        let mut slot = SETUP_ONLY_LIFECYCLE_HOOK
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.take();
    }
}

#[cfg(test)]
pub(crate) fn install_setup_only_lifecycle_hook<F>(hook: F) -> SetupOnlyLifecycleHookGuard
where
    F: Fn(TestBootstrapSettings) -> BootstrapResult<()> + Send + Sync + 'static,
{
    let mut slot = SETUP_ONLY_LIFECYCLE_HOOK
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *slot = Some(Arc::new(hook));
    SetupOnlyLifecycleHookGuard
}

#[cfg(test)]
mod mod_tests;
