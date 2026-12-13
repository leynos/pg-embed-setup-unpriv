//! Resolves bootstrap inputs from the process environment or explicit config.
//!
//! Keeping source selection in its own module lets [`orchestrate_bootstrap`]
//! stay a short, linear pipeline: detect privileges, resolve inputs, prepare
//! the cluster. The ambient path preserves the historical read order so error
//! precedence does not change; the explicit path skips the variables that a
//! [`TestBootstrapConfig`] replaces.
//!
//! [`orchestrate_bootstrap`]: super::orchestrate_bootstrap

use std::time::Duration;

use camino::Utf8PathBuf;
use ortho_config::EnvSource;
use postgresql_embedded::Settings;

use super::{
    BootstrapKind,
    env::{
        DEFAULT_SHUTDOWN_TIMEOUT,
        EXPLICIT_WORKER_SOURCE,
        resolve_explicit_worker_with,
        shutdown_timeout_from_env_with,
        validate_explicit_shutdown_timeout,
        worker_binary_from_env_with,
    },
    mode::{ExecutionMode, ExecutionPrivileges, determine_execution_mode},
};
use crate::{
    PgEnvCfg,
    RuntimePreflight,
    TestBootstrapConfig,
    cache::resolve_cache_dir_with_env,
    error::{BootstrapError, BootstrapResult},
};

/// How the cluster will be launched: the worker to run and the shutdown grace period.
struct LaunchPlan {
    worker_binary: Option<Utf8PathBuf>,
    execution_mode: ExecutionMode,
    shutdown_timeout: Duration,
}

impl LaunchPlan {
    /// Resolves the worker binary, the execution mode it implies and the shutdown timeout
    /// from `env`.
    fn resolve(privileges: ExecutionPrivileges, env: &dyn EnvSource) -> BootstrapResult<Self> {
        let worker_binary = worker_binary_from_env_with(privileges, env)?;
        let execution_mode = determine_execution_mode(
            privileges,
            worker_binary.as_ref(),
            AMBIENT_MISSING_WORKER_HINT,
        )?;
        let shutdown_timeout = shutdown_timeout_from_env_with(env)?;
        Ok(Self {
            worker_binary,
            execution_mode,
            shutdown_timeout,
        })
    }
}

/// Error text for the ambient path when root execution has no worker binary.
const AMBIENT_MISSING_WORKER_HINT: &str =
    "PG_EMBEDDED_WORKER must be set when running with root privileges";

/// Error text for the explicit path when root execution has no worker binary.
///
/// The explicit path never reads `PG_EMBEDDED_WORKER`, so the message names the
/// inputs that actually apply.
const EXPLICIT_MISSING_WORKER_HINT: &str = concat!(
    "explicit configuration must supply a worker binary when running with root ",
    "privileges; call TestBootstrapConfig::with_worker_binary or put pg_worker on PATH"
);

/// Where a cluster's settings come from.
///
/// One type covers both the bootstrap pipeline, which consumes a source once,
/// and the shared-cluster singleton, which remembers the source that produced
/// its cached settings so later callers can be checked against it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ConfigSource {
    /// Read the process environment, as `run` and `bootstrap_for_tests` do.
    Ambient,
    /// Use a caller-supplied [`TestBootstrapConfig`].
    ///
    /// Boxed because the configuration is much larger than the `Ambient`
    /// variant, and the source is moved through the bootstrap pipeline and
    /// compared in the shared-cluster cache.
    Explicit(Box<TestBootstrapConfig>),
}

impl ConfigSource {
    /// Returns whether a call with `requested` may reuse the cached settings.
    ///
    /// Ambient callers always accept cached settings. Explicit callers only
    /// accept settings produced by an equal explicit configuration.
    pub(crate) fn permits(&self, requested: &Self) -> bool {
        match (self, requested) {
            (_, Self::Ambient) => true,
            (Self::Explicit(existing), Self::Explicit(requested_cfg)) => existing == requested_cfg,
            (Self::Ambient, Self::Explicit(_)) => false,
        }
    }
}

/// Inputs resolved from either source before preparation begins.
pub(super) struct ResolvedInputs {
    pub(super) cfg: PgEnvCfg,
    pub(super) settings: Settings,
    pub(super) worker_binary: Option<Utf8PathBuf>,
    pub(super) execution_mode: ExecutionMode,
    pub(super) shutdown_timeout: Duration,
    pub(super) binary_cache_dir: Utf8PathBuf,
    pub(super) orphan_watcher_enabled: bool,
    pub(super) runtime_preflight: RuntimePreflight,
}

/// Inputs for [`resolve_inputs`], grouped to keep the call readable.
pub(super) struct ResolveInputs<'a> {
    pub(super) kind: BootstrapKind,
    pub(super) cfg: PgEnvCfg,
    pub(super) source: ConfigSource,
    pub(super) privileges: ExecutionPrivileges,
    pub(super) env: &'a dyn EnvSource,
}

/// Resolves the inputs for `source`, dispatching to the matching reader.
///
/// The configuration itself is loaded by the caller, so one resolver serves
/// both the process environment and an injected source: `cfg` is the loaded
/// configuration and `env` supplies every remaining launch input.
pub(super) fn resolve_inputs(inputs: ResolveInputs<'_>) -> BootstrapResult<ResolvedInputs> {
    let ResolveInputs {
        kind,
        cfg,
        source,
        privileges,
        env,
    } = inputs;
    match source {
        ConfigSource::Ambient => resolve_ambient_inputs(kind, cfg, privileges, env),
        ConfigSource::Explicit(config) => resolve_explicit_inputs(kind, &config, privileges, env),
    }
}

/// Resolves inputs from `env` under ambient precedence.
fn resolve_ambient_inputs(
    kind: BootstrapKind,
    cfg: PgEnvCfg,
    privileges: ExecutionPrivileges,
    env: &dyn EnvSource,
) -> BootstrapResult<ResolvedInputs> {
    let settings = build_settings(kind, &cfg, env)?;
    let launch = LaunchPlan::resolve(privileges, env)?;
    let binary_cache_dir = resolve_binary_cache_dir(&cfg, env);
    let orphan_watcher_enabled = resolve_orphan_watcher_enabled(env);

    Ok(ResolvedInputs {
        binary_cache_dir,
        orphan_watcher_enabled,
        cfg,
        settings,
        worker_binary: launch.worker_binary,
        execution_mode: launch.execution_mode,
        shutdown_timeout: launch.shutdown_timeout,
        runtime_preflight: RuntimePreflight::default(),
    })
}

/// Resolves inputs from an explicit configuration without reading the
/// configuration variables the explicit path replaces.
fn resolve_explicit_inputs(
    kind: BootstrapKind,
    config: &TestBootstrapConfig,
    privileges: ExecutionPrivileges,
    env: &dyn EnvSource,
) -> BootstrapResult<ResolvedInputs> {
    let cfg = config.cfg().clone();
    let mut settings = build_settings(kind, &cfg, env)?;
    if let Some(url) = config.releases_url() {
        settings.releases_url = validate_releases_url(url)?;
    }
    let worker_binary = resolve_explicit_worker_with(
        privileges,
        config.worker_binary().cloned(),
        EXPLICIT_WORKER_SOURCE,
        env,
    )?;
    let execution_mode = determine_execution_mode(
        privileges,
        worker_binary.as_ref(),
        EXPLICIT_MISSING_WORKER_HINT,
    )?;
    let shutdown_timeout = match config.shutdown_timeout() {
        Some(timeout) => validate_explicit_shutdown_timeout(timeout)?,
        None => DEFAULT_SHUTDOWN_TIMEOUT,
    };
    let binary_cache_dir = resolve_binary_cache_dir(&cfg, env);
    let orphan_watcher_enabled = resolve_orphan_watcher_enabled(env);

    Ok(ResolvedInputs {
        cfg,
        binary_cache_dir,
        orphan_watcher_enabled,
        settings,
        worker_binary,
        execution_mode,
        shutdown_timeout,
        runtime_preflight: config.runtime_preflight(),
    })
}

fn build_settings(
    kind: BootstrapKind,
    cfg: &PgEnvCfg,
    env: &dyn EnvSource,
) -> BootstrapResult<Settings> {
    match kind {
        BootstrapKind::Default => Ok(cfg.to_settings_with_env(env)?),
        BootstrapKind::Test => Ok(cfg.to_settings_for_tests_with_env(env)?),
    }
}

/// Materializes the binary cache directory before any lifecycle begins.
fn resolve_binary_cache_dir(cfg: &PgEnvCfg, env: &dyn EnvSource) -> Utf8PathBuf {
    cfg.binary_cache_dir
        .clone()
        .unwrap_or_else(|| resolve_cache_dir_with_env(env))
}

/// Materializes the orphan-watcher choice before any lifecycle begins.
fn resolve_orphan_watcher_enabled(env: &dyn EnvSource) -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::bootstrap::watcher_enabled(env)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = env;
        true
    }
}

/// Rejects an empty release URL before it reaches `postgresql_embedded`.
fn validate_releases_url(url: &str) -> BootstrapResult<String> {
    if url.trim().is_empty() {
        return Err(BootstrapError::from(color_eyre::eyre::eyre!(
            "releases URL must not be empty or whitespace-only"
        )));
    }

    Ok(url.to_owned())
}
