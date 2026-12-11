//! Environment-aware bootstrap entry points.
//!
//! The classic entry points read the process environment; these accept an
//! injected source and share one resolver with the process-backed variants.

use std::sync::Arc;

use color_eyre::eyre::{Context, eyre};
use ortho_config::{EnvSource, ProcessEnv, ScanEnvSource};

use super::{
    BootstrapKind,
    CleanupMode,
    DEFAULT_SETUP_TIMEOUT,
    DEFAULT_START_TIMEOUT,
    TestBootstrapConfig,
    TestBootstrapSettings,
    detect_execution_privileges,
    prepare::{PrepareInputs, prepare_bootstrap},
    run_setup_only_lifecycle,
    source::{ConfigSource, ResolveInputs, resolve_inputs},
};
use crate::{
    PgEnvCfg,
    error::{BootstrapResult, Result as CrateResult},
    extensions::ExtensionRequest,
};

/// Bootstraps an embedded `PostgreSQL` instance, downloads the distribution,
/// and initializes the data directory via `initdb`.
///
/// The server is **not** started — the resulting installation is ready for
/// subsequent use by other tools. A derived data directory stays at
/// `<root>/data`, where a [`TestCluster`](crate::TestCluster) would not look:
/// it claims a per-cluster directory of its own (ADR 005). Set `PG_DATA_DIR` for
/// both to share one directory.
///
/// The function honours the following environment variables when present:
/// - `PG_EMBED_ROOT`: Replaces the per-user `/var/tmp/pg-embed-{uid}` base under which the default
///   installation and data directories are derived.
/// - `PG_RUNTIME_DIR`: Overrides the `PostgreSQL` installation directory.
/// - `PG_DATA_DIR`: Overrides the data directory used for initialization.
/// - `PG_SUPERUSER`: Sets the superuser account name.
/// - `PG_PASSWORD`: Supplies the superuser password.
///
/// When executed as `root` on Unix platforms the runtime drops privileges to the `nobody` user
/// and prepares the filesystem on that user's behalf. Unprivileged executions reuse the current
/// user identity. The function returns a [`crate::Error`] describing failures encountered during
/// bootstrap or setup.
///
/// # Examples
/// ```no_run
/// use pg_embedded_setup_unpriv::run;
///
/// fn main() -> Result<(), pg_embedded_setup_unpriv::Error> {
///     run()?;
///     Ok(())
/// }
/// ```
///
/// # Errors
/// Returns an error when bootstrap preparation fails, when the `PostgreSQL`
/// distribution cannot be downloaded, or when `initdb` fails.
pub fn run() -> CrateResult<()> { run_with_env(Arc::new(ProcessEnv)) }

/// Bootstraps from an injected environment instead of the process environment.
///
/// The `PG_*` variables, configuration discovery locations and working
/// directory come from `env`. Behaviour otherwise matches [`run`].
///
/// # Errors
/// Returns an error when the injected configuration cannot be loaded or when
/// bootstrap preparation fails.
///
/// # Examples
///
/// ```no_run
/// use std::sync::Arc;
///
/// use ortho_config::MapEnv;
/// use pg_embedded_setup_unpriv::run_with_env;
///
/// # fn main() -> Result<(), pg_embedded_setup_unpriv::Error> {
/// let env = MapEnv::new().with_var("PG_PORT", "5544");
/// run_with_env(Arc::new(env))?;
/// # Ok(())
/// # }
/// ```
#[expect(
    clippy::needless_pass_by_value,
    reason = "an Arc keeps the environment shared with the configuration loader without cloning it"
)]
pub fn run_with_env<E>(env: Arc<E>) -> CrateResult<()>
where
    E: EnvSource + ScanEnvSource + 'static,
{
    let cfg = load_config(Arc::clone(&env))?;
    let bootstrap = orchestrate_bootstrap(
        BootstrapKind::Default,
        cfg,
        ConfigSource::Ambient,
        env.as_ref(),
    )?;
    run_setup_only_lifecycle(bootstrap)
}

/// Bootstraps `PostgreSQL` for integration tests and surfaces the prepared settings.
///
/// # Examples
/// ```no_run
/// use std::process::Command;
///
/// use pg_embedded_setup_unpriv::bootstrap_for_tests;
///
/// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
/// let bootstrap = bootstrap_for_tests()?;
/// let mut command = Command::new("my-test-app");
/// for (key, value) in bootstrap.environment.to_env() {
///     match value {
///         Some(value) => {
///             command.env(key, value);
///         }
///         None => {
///             command.env_remove(key);
///         }
///     }
/// }
/// // Launch application logic that relies on `bootstrap.settings` here.
/// # Ok(())
/// # }
/// ```
///
/// # Errors
/// Returns an error when bootstrap preparation fails or when subprocess orchestration
/// cannot be configured.
pub fn bootstrap_for_tests() -> BootstrapResult<TestBootstrapSettings> {
    bootstrap_for_tests_with_env(Arc::new(ProcessEnv))
}

/// Bootstraps for integration tests using an injected environment.
///
/// The `PG_*` variables, backend selector, worker discovery, shutdown timeout,
/// time zone inputs, cache fallbacks and configuration discovery locations all
/// come from `env`. Behaviour otherwise matches [`bootstrap_for_tests`].
///
/// This is the entry point for a test that must not change the process
/// environment.
///
/// # Errors
/// Returns an error when the injected configuration is invalid or when
/// bootstrap preparation fails.
///
/// # Examples
///
/// ```no_run
/// use std::sync::Arc;
///
/// use ortho_config::MapEnv;
/// use pg_embedded_setup_unpriv::bootstrap_for_tests_with_env;
///
/// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
/// let env = MapEnv::new().with_var("PG_PORT", "5544");
/// let bootstrap = bootstrap_for_tests_with_env(Arc::new(env))?;
/// assert_eq!(bootstrap.settings.port, 5544);
/// # Ok(())
/// # }
/// ```
#[expect(
    clippy::needless_pass_by_value,
    reason = "an Arc keeps the environment shared with the configuration loader without cloning it"
)]
pub fn bootstrap_for_tests_with_env<E>(env: Arc<E>) -> BootstrapResult<TestBootstrapSettings>
where
    E: EnvSource + ScanEnvSource + 'static,
{
    install_color_eyre();
    validate_backend_selection(env.as_ref())?;
    let cfg = load_config(Arc::clone(&env))?;
    orchestrate_bootstrap(
        BootstrapKind::Test,
        cfg,
        ConfigSource::Ambient,
        env.as_ref(),
    )
}

/// Loads `PgEnvCfg` from `env`, adding the conventional error context.
fn load_config<E>(env: Arc<E>) -> BootstrapResult<PgEnvCfg>
where
    E: EnvSource + ScanEnvSource + 'static,
{
    PgEnvCfg::load_with_env(env)
        .context("failed to load configuration via OrthoConfig")
        .map_err(crate::error::BootstrapError::from)
}

/// Bootstraps `PostgreSQL` for integration tests from resolved configuration.
///
/// Unlike [`bootstrap_for_tests`], this constructor does not read
/// `PG_TEST_BACKEND`, `PG_EMBEDDED_WORKER` or `PG_SHUTDOWN_TIMEOUT_SECS`.
/// Configuration values come from the supplied [`TestBootstrapConfig`], and
/// absent explicit controls use the built-in defaults or `PATH` discovery.
///
/// Passing `PgEnvCfg::load()?` is equivalent to [`bootstrap_for_tests`] for
/// every `PgEnvCfg` field, but it still skips the ambient backend selection,
/// worker-binary, and shutdown-timeout reads. Use
/// [`TestBootstrapConfig::with_worker_binary`] and
/// [`TestBootstrapConfig::with_shutdown_timeout`] to supply those explicitly.
///
/// The prepared environment is handed to `pg_worker` by
/// [`TestCluster`](crate::TestCluster) when it starts the server. A caller
/// that launches its own child process can pass
/// [`TestBootstrapSettings::environment`]'s `to_env()` pairs to
/// `Command::env`.
///
/// # Examples
///
/// ```no_run
/// use pg_embedded_setup_unpriv::{PgEnvCfg, TestBootstrapConfig, bootstrap_for_tests_with};
///
/// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
/// let config = TestBootstrapConfig::new(PgEnvCfg {
///     port: Some(54_321),
///     ..PgEnvCfg::default()
/// });
/// let bootstrap = bootstrap_for_tests_with(config)?;
/// assert_eq!(bootstrap.settings.port, 54_321);
/// # Ok(())
/// # }
/// ```
///
/// # Errors
/// Returns an error when the explicit configuration is invalid or when
/// bootstrap preparation fails.
pub fn bootstrap_for_tests_with(
    config: impl Into<TestBootstrapConfig>,
) -> BootstrapResult<TestBootstrapSettings> {
    bootstrap_for_tests_with_config_and_env(config, &ProcessEnv)
}

/// Bootstraps for integration tests from resolved configuration and an injected
/// environment.
///
/// The configuration is taken as-is; `env` supplies the remaining inputs the
/// explicit configuration does not replace: time zone data, `PATH` worker
/// discovery, binary and extension cache fallbacks, `PG_EMBED_DURABLE` and
/// `PG_EMBED_ORPHAN_WATCHER`. The three ambient launch selectors
/// (`PG_TEST_BACKEND`, `PG_EMBEDDED_WORKER` and `PG_SHUTDOWN_TIMEOUT_SECS`) are
/// deliberately not read by the explicit path.
///
/// # Errors
/// Returns an error when the configuration is invalid or when bootstrap
/// preparation fails.
///
/// # Examples
///
/// ```no_run
/// use ortho_config::MapEnv;
/// use pg_embedded_setup_unpriv::{
///     PgEnvCfg,
///     TestBootstrapConfig,
///     bootstrap_for_tests_with_config_and_env,
/// };
///
/// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
/// let config = TestBootstrapConfig::new(PgEnvCfg {
///     port: Some(54_321),
///     ..PgEnvCfg::default()
/// });
/// let env = MapEnv::new().with_var("TZ", "UTC");
/// let bootstrap = bootstrap_for_tests_with_config_and_env(config, &env)?;
/// assert_eq!(bootstrap.settings.port, 54_321);
/// # Ok(())
/// # }
/// ```
pub fn bootstrap_for_tests_with_config_and_env(
    config: impl Into<TestBootstrapConfig>,
    env: &dyn EnvSource,
) -> BootstrapResult<TestBootstrapSettings> {
    let explicit = config.into();
    let cfg = explicit.cfg().clone();
    orchestrate_bootstrap(
        BootstrapKind::Test,
        cfg,
        ConfigSource::Explicit(Box::new(explicit)),
        env,
    )
}

pub(crate) fn orchestrate_bootstrap(
    kind: BootstrapKind,
    cfg: PgEnvCfg,
    source: ConfigSource,
    env: &dyn EnvSource,
) -> BootstrapResult<TestBootstrapSettings> {
    install_color_eyre();
    let privileges = detect_execution_privileges();
    let inputs = resolve_inputs(ResolveInputs {
        kind,
        cfg,
        source,
        privileges,
        env,
    })?;
    let extensions = ExtensionRequest::from_config_with_env(&inputs.cfg, env)?;
    let prepared = prepare_bootstrap(PrepareInputs {
        privileges,
        settings: inputs.settings,
        cfg: &inputs.cfg,
        layout: kind.data_layout(),
        env,
    })?;

    Ok(TestBootstrapSettings {
        privileges,
        execution_mode: inputs.execution_mode,
        settings: prepared.settings,
        environment: prepared.environment,
        worker_binary: inputs.worker_binary,
        setup_timeout: DEFAULT_SETUP_TIMEOUT,
        start_timeout: DEFAULT_START_TIMEOUT,
        shutdown_timeout: inputs.shutdown_timeout,
        cleanup_mode: CleanupMode::default(),
        binary_cache_dir: Some(inputs.binary_cache_dir),
        orphan_watcher_enabled: inputs.orphan_watcher_enabled,
        extensions,
        installed_extensions: Vec::new(),
        runtime_preflight: inputs.runtime_preflight,
    })
}

fn install_color_eyre() {
    if let Err(err) = color_eyre::install() {
        tracing::debug!("color_eyre already installed: {err}");
    }
}

pub(crate) fn validate_backend_selection(env: &dyn EnvSource) -> BootstrapResult<()> {
    let raw = env.get("PG_TEST_BACKEND").unwrap_or_default();
    let value = raw.to_string_lossy();
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "postgresql_embedded" {
        return Ok(());
    }
    Err(eyre!(
        "SKIP-TEST-CLUSTER: unsupported PG_TEST_BACKEND '{trimmed}'; supported backends: \
         postgresql_embedded"
    )
    .into())
}
