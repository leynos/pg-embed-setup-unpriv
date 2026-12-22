//! Shared cluster singleton implementations.
//!
//! This module provides thread-safe singleton patterns for shared test clusters.
//! The clusters are initialized lazily on first access and persist for the entire
//! process lifetime.

use std::sync::{Arc, Mutex, OnceLock};

use ortho_config::MapEnv;

use super::{
    bootstrap_retry::{RetryPolicy, retry_transient},
    environment::injected_env,
    shared_config::{ensure_compatible, record_origin},
    shared_env::{CapturedEnv, RecordingEnv},
    shared_singleton_core::{SharedInitState, get_or_try_init_shared},
};
use crate::{
    ClusterGuard,
    ClusterHandle,
    TestBootstrapConfig,
    TestCluster,
    bootstrap::ConfigSource,
    error::{BootstrapError, BootstrapResult},
};

// ============================================================================
// Shared cluster handle singleton
// ============================================================================

/// Global state for the shared cluster handle singleton.
///
/// Uses `OnceLock<Mutex<...>>` to support fallible initialization whilst
/// maintaining thread-safe singleton semantics. The `Mutex` protects
/// initialization; once complete, the pointer is stable.
///
/// The handle is leaked to obtain a `'static` reference for the entire
/// process lifetime.
static SHARED_CLUSTER_HANDLE: OnceLock<Mutex<SharedHandleState>> = OnceLock::new();

/// Cached handle state plus the configuration that produced it.
struct SharedHandleState {
    state: SharedInitState<&'static ClusterHandle, Arc<BootstrapError>>,
    origin: Option<ConfigSource>,
    captured: Option<CapturedEnv>,
}

impl SharedHandleState {
    const fn uninitialized() -> Self {
        Self {
            state: SharedInitState::Uninitialized,
            origin: None,
            captured: None,
        }
    }
}
/// Returns a reference to the shared cluster handle.
///
/// The cluster is initialized lazily on first access using [`OnceLock`] for
/// thread-safe singleton semantics. Subsequent calls return the same handle
/// instance, eliminating per-test bootstrap overhead.
///
/// This function returns a [`ClusterHandle`] which is `Send + Sync`, making it
/// suitable for use in contexts requiring thread safety (e.g., rstest fixtures
/// with timeouts).
///
/// # Errors
///
/// Returns a [`BootstrapError`] if the cluster cannot be started. A transient
/// failure (a download or extraction I/O error, a lifecycle timeout, or an
/// extension archive that could not be fetched) is retried up to three
/// attempts in all, one then two seconds apart, and reports the attempt count
/// if it persists. Any other failure is returned at once. Once
/// initialization fails, subsequent calls return an error with the same
/// [`BootstrapErrorKind`](crate::error::BootstrapErrorKind) and a message
/// indicating the previous failure.
///
/// # Thread Safety
///
/// This function is safe to call from multiple threads concurrently. The first
/// caller to reach the initialization path will bootstrap the cluster while
/// other callers wait.
///
/// # Examples
///
/// ```no_run
/// use pgtestkit::test_support::shared_cluster_handle;
///
/// # fn main() -> pgtestkit::BootstrapResult<()> {
/// let handle = shared_cluster_handle()?;
/// assert!(handle.database_exists("postgres")?);
///
/// // Second call returns the same instance
/// let handle2 = shared_cluster_handle()?;
/// assert!(std::ptr::eq(handle, handle2));
/// # Ok(())
/// # }
/// ```
pub fn shared_cluster_handle() -> BootstrapResult<&'static ClusterHandle> {
    shared_cluster_handle_in(injected_env())
}

/// Returns a reference to the shared cluster handle built from `env`.
///
/// The first caller decides which environment the singleton uses. Prefer this
/// to [`shared_cluster_handle`] when a test must supply configuration without
/// changing the process environment.
#[expect(
    clippy::needless_pass_by_value,
    reason = "callers build an owned environment inline; the singleton borrows it for the \
              initialisation call and never stores it"
)]
pub fn shared_cluster_handle_in(env: MapEnv) -> BootstrapResult<&'static ClusterHandle> {
    shared_cluster_handle_with_origin(&ConfigSource::Ambient, &env, EnvCheck::Skip)
}

/// Returns a reference to the shared cluster handle built from `config`.
///
/// The shared cluster is a process-wide singleton, so the first caller decides
/// which configuration it runs with. An explicit call reuses the cached result
/// only when the singleton was initialized with an equal
/// [`TestBootstrapConfig`]; otherwise it returns a configuration error that
/// names the conflict without printing configuration values. Ambient callers
/// of [`shared_cluster_handle`] always reuse the cached result.
///
/// # Errors
///
/// Returns a [`BootstrapError`] when the cluster cannot be started, when a
/// previous initialization failure is replayed, or when the requested
/// configuration conflicts with the singleton's origin.
///
/// # Examples
///
/// ```no_run
/// use pgtestkit::{PgEnvCfg, TestBootstrapConfig, test_support::shared_cluster_handle_with};
///
/// # fn main() -> pgtestkit::BootstrapResult<()> {
/// let config = TestBootstrapConfig::new(PgEnvCfg::default());
/// let handle = shared_cluster_handle_with(config)?;
/// assert!(handle.database_exists("postgres")?);
/// # Ok(())
/// # }
/// ```
pub fn shared_cluster_handle_with(
    config: impl Into<TestBootstrapConfig>,
) -> BootstrapResult<&'static ClusterHandle> {
    shared_cluster_handle_with_config_in(config, injected_env())
}

/// Returns a reference to the shared cluster handle built from `config` and `env`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "callers build an owned environment inline; the singleton borrows it for the \
              initialisation call and never stores it"
)]
pub fn shared_cluster_handle_with_config_in(
    config: impl Into<TestBootstrapConfig>,
    env: MapEnv,
) -> BootstrapResult<&'static ClusterHandle> {
    shared_cluster_handle_with_origin(
        &ConfigSource::Explicit(Box::new(config.into())),
        &env,
        EnvCheck::Skip,
    )
}

/// Backs the `fixtures` `*_in` helpers: the cached result is returned only if
/// `env` matches what the first initialization read. `config` is `None` when
/// the settings come from `env` as well.
pub(crate) fn matching_shared_cluster_handle(
    config: Option<TestBootstrapConfig>,
    env: &MapEnv,
) -> BootstrapResult<&'static ClusterHandle> {
    let requested = config.map_or(ConfigSource::Ambient, |explicit| {
        ConfigSource::Explicit(Box::new(explicit))
    });
    shared_cluster_handle_with_origin(&requested, env, EnvCheck::Match)
}

/// Whether a later call's environment is compared with the first one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EnvCheck {
    Skip,
    Match,
}

fn shared_cluster_handle_with_origin(
    requested: &ConfigSource,
    env: &MapEnv,
    check: EnvCheck,
) -> BootstrapResult<&'static ClusterHandle> {
    let mutex =
        SHARED_CLUSTER_HANDLE.get_or_init(|| Mutex::new(SharedHandleState::uninitialized()));
    let mut guard = mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ensure_compatible(guard.origin.as_ref(), requested)?;
    ensure_environment_matches(&guard, requested, env, check)?;

    let recorder = Arc::new(RecordingEnv::new(env.clone()));
    let result = initialize_shared_handle_once(&mut guard.state, requested, &recorder);
    // An initializer that panics unwinds past this point, leaving the origin
    // unset so a later call can still take over the uninitialized singleton.
    if guard.origin.is_none() {
        record_origin(&mut guard.origin, requested);
        let worker = result
            .as_ref()
            .ok()
            .and_then(|handle| handle.bootstrap().worker_binary.as_ref());
        guard.captured = Some(CapturedEnv::new(requested, &recorder, worker));
    }
    result
}

/// Rejects a comparing caller whose environment differs from the captured one.
fn ensure_environment_matches(
    cached: &SharedHandleState,
    requested: &ConfigSource,
    env: &MapEnv,
    check: EnvCheck,
) -> BootstrapResult<()> {
    match (check, cached.captured.as_ref()) {
        (EnvCheck::Match, Some(captured)) => {
            let failed = matches!(cached.state, SharedInitState::Failed(_));
            captured.ensure_matches(requested, env, failed)
        }
        _ => Ok(()),
    }
}

/// Initializes the singleton state from `requested`, at most once.
fn initialize_shared_handle_once(
    state: &mut SharedInitState<&'static ClusterHandle, Arc<BootstrapError>>,
    requested: &ConfigSource,
    env: &Arc<RecordingEnv>,
) -> BootstrapResult<&'static ClusterHandle> {
    match requested {
        ConfigSource::Ambient => get_or_try_init_shared(
            state,
            || initialize_shared_cluster_handle(env),
            cached_shared_handle_error,
        ),
        ConfigSource::Explicit(config) => get_or_try_init_shared(
            state,
            || initialize_shared_cluster_handle_with(config, env),
            cached_shared_handle_error,
        ),
    }
}

fn initialize_shared_cluster_handle(
    env: &Arc<RecordingEnv>,
) -> Result<&'static ClusterHandle, (Arc<BootstrapError>, BootstrapError)> {
    finish_shared_handle(retry_transient(
        RetryPolicy::SHARED_CLUSTER,
        || TestCluster::new_split_with_env(Arc::clone(env)),
        std::thread::sleep,
    ))
}

fn initialize_shared_cluster_handle_with(
    config: &TestBootstrapConfig,
    env: &RecordingEnv,
) -> Result<&'static ClusterHandle, (Arc<BootstrapError>, BootstrapError)> {
    // The explicit path supplies its own worker binary (or relies on PATH
    // discovery), so it must not read or mutate `PG_EMBEDDED_WORKER`.
    finish_shared_handle(retry_transient(
        RetryPolicy::SHARED_CLUSTER,
        || TestCluster::new_split_with_config_and_env(config.clone(), env),
        std::thread::sleep,
    ))
}

fn finish_shared_handle(
    outcome: BootstrapResult<(ClusterHandle, ClusterGuard)>,
) -> Result<&'static ClusterHandle, (Arc<BootstrapError>, BootstrapError)> {
    match outcome {
        Ok((handle, cluster_guard)) => {
            // The guard manages shutdown; leaking it means the cluster
            // runs for the process lifetime.
            log_shared_cluster_event("shared cluster handle initialized");
            leak_shared_handle_after_shutdown_hook(
                handle,
                cluster_guard,
                ClusterHandle::register_shutdown_on_exit,
            )
        }
        Err(err) => {
            log_shared_cluster_error(&err, "shared cluster handle initialization failed");
            // Store error info for subsequent callers to retrieve.
            let stored = Arc::new(BootstrapError::new(
                err.kind(),
                color_eyre::eyre::eyre!("bootstrap failed: {:?}", err),
            ));
            // Return the original error with full diagnostics.
            Err((stored, err))
        }
    }
}

pub(super) fn cached_shared_handle_error(original_err: &Arc<BootstrapError>) -> BootstrapError {
    log_cached_shared_handle_error(original_err);
    let report = color_eyre::eyre::eyre!(
        "shared cluster initialization previously failed: {:?}",
        original_err
    );
    BootstrapError::new(original_err.kind(), report)
}

pub(super) fn register_shutdown_hook_or_fail<T, Register>(
    target: &T,
    register_shutdown_hook: Register,
    failure_message: &'static str,
) -> Result<(), (Arc<BootstrapError>, BootstrapError)>
where
    Register: FnOnce(&T) -> BootstrapResult<()>,
{
    if let Err(err) = register_shutdown_hook(target) {
        log_shared_cluster_error(&err, failure_message);
        let stored = Arc::new(BootstrapError::new(
            err.kind(),
            color_eyre::eyre::eyre!("shutdown hook registration failed: {:?}", err),
        ));
        return Err((stored, err));
    }

    Ok(())
}

fn leak_shared_handle_after_shutdown_hook<Guard, Register>(
    handle: ClusterHandle,
    guarded: Guard,
    register_shutdown_hook: Register,
) -> Result<&'static ClusterHandle, (Arc<BootstrapError>, BootstrapError)>
where
    Register: FnOnce(&ClusterHandle) -> BootstrapResult<()>,
{
    register_shutdown_hook_or_fail(
        &handle,
        register_shutdown_hook,
        "shared cluster shutdown hook registration failed; dropping guard",
    )?;

    // Leak the guard only after the process-exit hook is armed. If hook
    // registration fails, `guarded` drops here and stops the cluster.
    std::mem::forget(guarded);

    log_shared_cluster_event("shared cluster shutdown hook registered; leaking handle");
    Ok(Box::leak(Box::new(handle)))
}

pub(super) fn log_shared_cluster_event(message: &'static str) {
    tracing::debug!(
        target: crate::observability::LOG_TARGET,
        "{message}"
    );
}

pub(super) fn log_shared_cluster_error(err: &BootstrapError, message: &'static str) {
    tracing::error!(
        target: crate::observability::LOG_TARGET,
        error = ?err,
        "{message}"
    );
}

fn log_cached_shared_handle_error(original_err: &Arc<BootstrapError>) {
    tracing::debug!(
        target: crate::observability::LOG_TARGET,
        error = ?original_err,
        "replaying cached shared cluster initialization failure"
    );
}

#[cfg(test)]
#[path = "shared_singleton_tests.rs"]
mod tests;
