//! Supported `rstest` fixtures and shared-cluster helpers.
//!
//! This is the documented home of the crate's test fixtures. The same items
//! remain reachable through the internal `test_support` module, whose other
//! contents are test plumbing rather than a supported surface.
//!
//! Import a fixture by name and declare a parameter of its type in an
//! `#[rstest]` function; the macro injects a running cluster:
//!
//! ```no_run
//! use pgtestkit::{TestCluster, fixtures::test_cluster};
//! use rstest::rstest;
//!
//! #[rstest]
//! fn exercises_database(test_cluster: TestCluster) {
//!     assert!(test_cluster.connection().metadata().port() > 0);
//! }
//! ```
//!
//! For a process-wide cluster that tests share, use [`shared_test_cluster`] or
//! [`shared_test_cluster_handle`]; the handle is `Send + Sync` and suits
//! `rstest` timeouts. Programmatic callers that are not using `rstest` can call
//! [`shared_cluster`], [`shared_cluster_handle`] and
//! [`shared_cluster_handle_with`] directly.
//!
//! To build the shared cluster from an environment you supply, rather than
//! from the process environment, use [`shared_cluster_handle_in`] or
//! [`shared_cluster_handle_with_config_in`] with a source from
//! [`injected_env`] or [`injected_env_with`].

use ortho_config::MapEnv;

pub use crate::test_support::{
    injected_env,
    injected_env_with,
    shared_cluster,
    shared_cluster_handle,
    shared_cluster_handle_with,
    shared_test_cluster,
    shared_test_cluster_handle,
    test_cluster,
};
use crate::{ClusterHandle, TestBootstrapConfig, error::BootstrapResult, test_support};

/// Returns the shared cluster handle, built from `env` rather than from the
/// process environment.
///
/// The cluster is the same process-wide singleton that
/// [`shared_cluster_handle`] returns. The first initialization records the
/// values bootstrap reads from its environment, and a later call reuses the
/// result only if `env` gives the same ones. Variables bootstrap does not read
/// never count, and `PATH` counts only through the worker found on it.
///
/// Build `env` with [`injected_env`] or [`injected_env_with`], which stage the
/// worker binary as `PG_EMBEDDED_WORKER`. An empty [`MapEnv`] stages none.
///
/// # Errors
///
/// Returns a [`BootstrapError`](crate::BootstrapError) if the cluster cannot be
/// started, or replays that failure to later matching calls. Returns a
/// configuration error if `env` differs, naming the variables and never their
/// values, or if the cluster was initialized from an explicit configuration.
///
/// # Examples
///
/// ```no_run
/// use pgtestkit::fixtures::{injected_env_with, shared_cluster_handle_in};
///
/// # fn main() -> pgtestkit::BootstrapResult<()> {
/// let env = injected_env_with([("PG_MAX_CONNECTIONS", Some("40"))]);
/// let handle = shared_cluster_handle_in(env)?;
/// assert!(handle.database_exists("postgres")?);
/// # Ok(())
/// # }
/// ```
#[expect(
    clippy::needless_pass_by_value,
    reason = "callers build an owned environment inline, as for the other constructors"
)]
pub fn shared_cluster_handle_in(env: MapEnv) -> BootstrapResult<&'static ClusterHandle> {
    test_support::matching_shared_cluster_handle_in(&env)
}

/// Returns the shared cluster handle, built from `config` and `env`.
///
/// `config` supplies the settings and `env` the inputs it does not replace,
/// such as the time zone and cache locations. `PG_EMBEDDED_WORKER` is not read:
/// name a worker with [`TestBootstrapConfig::with_worker_binary`], or put
/// `pg_worker` on `env`'s `PATH`.
///
/// A later call reuses the result only if `config` equals the first and `env`
/// gives the values the first initialization read.
///
/// # Errors
///
/// As [`shared_cluster_handle_in`], and also a configuration error if `config`
/// differs from the one that initialized the cluster.
///
/// # Examples
///
/// ```no_run
/// use pgtestkit::{
///     PgEnvCfg,
///     TestBootstrapConfig,
///     fixtures::{injected_env, shared_cluster_handle_with_config_in},
/// };
///
/// # fn main() -> pgtestkit::BootstrapResult<()> {
/// let config = TestBootstrapConfig::new(PgEnvCfg::default());
/// let handle = shared_cluster_handle_with_config_in(config, injected_env())?;
/// assert!(handle.database_exists("postgres")?);
/// # Ok(())
/// # }
/// ```
#[expect(
    clippy::needless_pass_by_value,
    reason = "callers build an owned environment inline, as for the other constructors"
)]
pub fn shared_cluster_handle_with_config_in(
    config: impl Into<TestBootstrapConfig>,
    env: MapEnv,
) -> BootstrapResult<&'static ClusterHandle> {
    test_support::matching_shared_cluster_handle_with_config_in(config.into(), &env)
}
