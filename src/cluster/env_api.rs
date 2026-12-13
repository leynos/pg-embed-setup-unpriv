//! Environment-aware `TestCluster` constructors.
//!
//! These constructors accept an injected [`ortho_config::EnvSource`] instead of
//! reading the process environment. They are kept apart from the classic
//! constructors so both surfaces stay easy to compare.

use std::sync::Arc;

use ortho_config::{EnvSource, ScanEnvSource};

use super::{ClusterGuard, ClusterHandle, TestCluster};
use crate::{
    TestBootstrapConfig,
    bootstrap_for_tests_with_config_and_env,
    bootstrap_for_tests_with_env,
    error::BootstrapResult,
};

impl TestCluster {
    /// Boots a `PostgreSQL` instance using an injected environment.
    ///
    /// The environment supplies every bootstrap input, including `PG_*`
    /// configuration variables, worker discovery, time zone data and cache
    /// fallbacks. The process environment is neither read for configuration
    /// (beyond what `env` itself exposes) nor changed.
    ///
    /// # Errors
    /// Returns an error if the injected configuration is invalid or if starting
    /// the embedded cluster fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::sync::Arc;
    ///
    /// use ortho_config::MapEnv;
    /// use pg_embedded_setup_unpriv::TestCluster;
    ///
    /// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    /// let env = MapEnv::new()
    ///     .with_var("PG_PORT", "5544")
    ///     .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    /// let cluster = TestCluster::new_with_env(Arc::new(env))?;
    /// assert_eq!(cluster.settings().port, 5544);
    /// # Ok(())
    /// # }
    /// ```
    pub fn new_with_env<E>(env: Arc<E>) -> BootstrapResult<Self>
    where
        E: EnvSource + ScanEnvSource + 'static,
    {
        let (handle, guard) = Self::new_split_with_env(env)?;
        Ok(Self { handle, guard })
    }

    /// Boots a `PostgreSQL` instance from resolved configuration and an
    /// injected environment.
    ///
    /// The configuration is taken as-is; `env` supplies the remaining inputs
    /// the explicit configuration does not replace.
    ///
    /// # Errors
    /// Returns an error if the configuration is invalid or if starting the
    /// embedded cluster fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use ortho_config::MapEnv;
    /// use pg_embedded_setup_unpriv::{PgEnvCfg, TestBootstrapConfig, TestCluster};
    ///
    /// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    /// let config = TestBootstrapConfig::new(PgEnvCfg {
    ///     port: Some(54_321),
    ///     ..PgEnvCfg::default()
    /// });
    /// let env = MapEnv::new()
    ///     .with_var("TZ", "UTC")
    ///     .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    /// let cluster = TestCluster::new_with_config_and_env(config, &env)?;
    /// assert_eq!(cluster.settings().port, 54_321);
    /// # Ok(())
    /// # }
    /// ```
    pub fn new_with_config_and_env(
        config: impl Into<TestBootstrapConfig>,
        env: &dyn EnvSource,
    ) -> BootstrapResult<Self> {
        let (handle, guard) = Self::new_split_with_config_and_env(config, env)?;
        Ok(Self { handle, guard })
    }

    /// Boots a `PostgreSQL` instance using an injected environment and returns
    /// a separate handle and guard.
    ///
    /// # Errors
    /// Returns an error if the injected configuration is invalid or if starting
    /// the embedded cluster fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::sync::Arc;
    ///
    /// use ortho_config::MapEnv;
    /// use pg_embedded_setup_unpriv::TestCluster;
    ///
    /// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    /// let env = MapEnv::new()
    ///     .with_var("PG_PORT", "5544")
    ///     .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    /// let (handle, guard) = TestCluster::new_split_with_env(Arc::new(env))?;
    /// assert_eq!(handle.settings().port, 5544);
    /// drop(guard);
    /// # Ok(())
    /// # }
    /// ```
    pub fn new_split_with_env<E>(env: Arc<E>) -> BootstrapResult<(ClusterHandle, ClusterGuard)>
    where
        E: EnvSource + ScanEnvSource + 'static,
    {
        Self::new_split_from_bootstrap(bootstrap_for_tests_with_env(env)?)
    }

    /// Boots a `PostgreSQL` instance from resolved configuration and an
    /// injected environment, returning a separate handle and guard.
    ///
    /// # Errors
    /// Returns an error if the configuration is invalid or if starting the
    /// embedded cluster fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use ortho_config::MapEnv;
    /// use pg_embedded_setup_unpriv::{PgEnvCfg, TestBootstrapConfig, TestCluster};
    ///
    /// # fn main() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    /// let config = TestBootstrapConfig::new(PgEnvCfg::default());
    /// let env = MapEnv::new()
    ///     .with_var("TZ", "UTC")
    ///     .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    /// let (handle, guard) = TestCluster::new_split_with_config_and_env(config, &env)?;
    /// assert!(handle.database_exists("postgres")?);
    /// drop(guard);
    /// # Ok(())
    /// # }
    /// ```
    pub fn new_split_with_config_and_env(
        config: impl Into<TestBootstrapConfig>,
        env: &dyn EnvSource,
    ) -> BootstrapResult<(ClusterHandle, ClusterGuard)> {
        Self::new_split_from_bootstrap(bootstrap_for_tests_with_config_and_env(config, env)?)
    }
}
