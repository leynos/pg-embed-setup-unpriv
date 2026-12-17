//! Async lifecycle API for [`TestCluster`].
//!
//! Hosts the `async-api` feature surface: asynchronous startup on the
//! caller's Tokio runtime and explicit asynchronous shutdown.

use std::sync::Arc;

use ortho_config::{EnvSource, ScanEnvSource};
use tracing::info_span;

use super::{
    TestCluster,
    guard::ClusterGuard,
    handle::ClusterHandle,
    shutdown,
    startup::{cache_config_from_bootstrap, start_postgres_async},
};
use crate::{
    TestBootstrapConfig,
    TestBootstrapSettings,
    bootstrap_for_tests,
    bootstrap_for_tests_with,
    bootstrap_for_tests_with_config_and_env,
    bootstrap_for_tests_with_env,
    error::BootstrapResult,
    observability::LOG_TARGET,
};

impl TestCluster {
    /// Boots a `PostgreSQL` instance asynchronously for use in `#[tokio::test]` contexts.
    ///
    /// Unlike [`TestCluster::new`], this constructor does not create its own Tokio runtime.
    /// Instead, it runs on the caller's async runtime, making it safe to call from within
    /// `#[tokio::test]` and other async contexts.
    ///
    /// **Important:** Clusters created with `start_async()` should be shut down explicitly
    /// using [`stop_async()`](Self::stop_async). The `Drop` implementation will attempt
    /// best-effort cleanup but may not succeed if the runtime is no longer available.
    ///
    /// # Errors
    ///
    /// Returns an error if the bootstrap configuration cannot be prepared or if starting
    /// the embedded cluster fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use pg_embedded_setup_unpriv::TestCluster;
    ///
    /// #[tokio::test]
    /// async fn test_with_embedded_postgres() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    ///     let cluster = TestCluster::start_async().await?;
    ///     let url = cluster.settings().url("my_database");
    ///     // ... async database operations ...
    ///     cluster.stop_async().await?;
    ///     Ok(())
    /// }
    /// ```
    pub async fn start_async() -> BootstrapResult<Self> {
        let (handle, guard) = Self::start_async_split().await?;
        Ok(Self { handle, guard })
    }

    /// Boots a `PostgreSQL` instance asynchronously from resolved configuration.
    ///
    /// This is the explicit-configuration counterpart to
    /// [`start_async`](Self::start_async). It does not read `PG_TEST_BACKEND`,
    /// `PG_EMBEDDED_WORKER` or `PG_SHUTDOWN_TIMEOUT_SECS`.
    ///
    /// # Errors
    ///
    /// Returns an error if the explicit configuration is invalid or if starting
    /// the embedded cluster fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use pg_embedded_setup_unpriv::{PgEnvCfg, TestBootstrapConfig, TestCluster};
    ///
    /// #[tokio::test]
    /// async fn test_with_explicit_config() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    ///     let config = TestBootstrapConfig::new(PgEnvCfg::default());
    ///     let cluster = TestCluster::start_async_with(config).await?;
    ///     cluster.stop_async().await?;
    ///     Ok(())
    /// }
    /// ```
    pub async fn start_async_with(config: impl Into<TestBootstrapConfig>) -> BootstrapResult<Self> {
        let (handle, guard) = Self::start_async_split_with(config).await?;
        Ok(Self { handle, guard })
    }

    /// Boots a `PostgreSQL` instance asynchronously using an injected
    /// environment.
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
    /// #[tokio::test]
    /// async fn test_with_injected_env() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    ///     let env = MapEnv::new()
    ///         .with_var("PG_PORT", "5544")
    ///         .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    ///     let cluster = TestCluster::start_async_with_env(Arc::new(env)).await?;
    ///     cluster.stop_async().await?;
    ///     Ok(())
    /// }
    /// ```
    pub async fn start_async_with_env<E>(env: Arc<E>) -> BootstrapResult<Self>
    where
        E: EnvSource + ScanEnvSource + 'static,
    {
        let (handle, guard) = Self::start_async_split_with_env(env).await?;
        Ok(Self { handle, guard })
    }

    /// Boots a `PostgreSQL` instance asynchronously from resolved configuration
    /// and an injected environment.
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
    /// #[tokio::test]
    /// async fn test_with_config_and_env() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    ///     let config = TestBootstrapConfig::new(PgEnvCfg::default());
    ///     let env = MapEnv::new()
    ///         .with_var("TZ", "UTC")
    ///         .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    ///     let cluster = TestCluster::start_async_with_config_and_env(config, &env).await?;
    ///     cluster.stop_async().await?;
    ///     Ok(())
    /// }
    /// ```
    pub async fn start_async_with_config_and_env(
        config: impl Into<TestBootstrapConfig>,
        env: &dyn EnvSource,
    ) -> BootstrapResult<Self> {
        let (handle, guard) = Self::start_async_split_with_config_and_env(config, env).await?;
        Ok(Self { handle, guard })
    }

    /// Boots a `PostgreSQL` instance asynchronously and returns a separate handle and guard.
    ///
    /// This is the async equivalent of [`new_split()`](Self::new_split).
    ///
    /// # Returns
    ///
    /// A tuple of:
    /// - [`ClusterHandle`]: `Send + Sync` handle for accessing the cluster
    /// - [`ClusterGuard`]: `!Send` guard managing shutdown
    ///
    /// # Errors
    ///
    /// Returns an error if the bootstrap configuration cannot be prepared or if
    /// starting the embedded cluster fails.
    pub async fn start_async_split() -> BootstrapResult<(ClusterHandle, ClusterGuard)> {
        Self::start_async_split_from_bootstrap(bootstrap_for_tests()?).await
    }

    /// Boots a `PostgreSQL` instance asynchronously from resolved configuration
    /// and returns a separate handle and guard.
    ///
    /// This is the explicit-configuration counterpart to
    /// [`start_async_split`](Self::start_async_split).
    ///
    /// # Errors
    ///
    /// Returns an error if the explicit configuration is invalid or if starting
    /// the embedded cluster fails.
    pub async fn start_async_split_with(
        config: impl Into<TestBootstrapConfig>,
    ) -> BootstrapResult<(ClusterHandle, ClusterGuard)> {
        Self::start_async_split_from_bootstrap(bootstrap_for_tests_with(config)?).await
    }

    /// Boots a `PostgreSQL` instance asynchronously using an injected
    /// environment and returns a separate handle and guard.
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
    /// #[tokio::test]
    /// async fn test_with_injected_env() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    ///     let env = MapEnv::new()
    ///         .with_var("PG_PORT", "5544")
    ///         .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    ///     let (handle, guard) = TestCluster::start_async_split_with_env(Arc::new(env)).await?;
    ///     assert_eq!(handle.settings().port, 5544);
    ///     drop(guard);
    ///     Ok(())
    /// }
    /// ```
    pub async fn start_async_split_with_env<E>(
        env: Arc<E>,
    ) -> BootstrapResult<(ClusterHandle, ClusterGuard)>
    where
        E: EnvSource + ScanEnvSource + 'static,
    {
        Self::start_async_split_from_bootstrap(bootstrap_for_tests_with_env(env)?).await
    }

    /// Boots a `PostgreSQL` instance asynchronously from resolved configuration
    /// and an injected environment, returning a separate handle and guard.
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
    /// #[tokio::test]
    /// async fn test_with_config_and_env() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    ///     let config = TestBootstrapConfig::new(PgEnvCfg::default());
    ///     let env = MapEnv::new()
    ///         .with_var("TZ", "UTC")
    ///         .with_var("PG_EMBEDDED_WORKER", "/usr/local/bin/pg_worker");
    ///     let (handle, guard) =
    ///         TestCluster::start_async_split_with_config_and_env(config, &env).await?;
    ///     assert!(handle.database_exists("postgres")?);
    ///     drop(guard);
    ///     Ok(())
    /// }
    /// ```
    pub async fn start_async_split_with_config_and_env(
        config: impl Into<TestBootstrapConfig>,
        env: &dyn EnvSource,
    ) -> BootstrapResult<(ClusterHandle, ClusterGuard)> {
        Self::start_async_split_from_bootstrap(bootstrap_for_tests_with_config_and_env(
            config, env,
        )?)
        .await
    }

    /// Starts a cluster from already-resolved bootstrap settings.
    ///
    /// Keeping the post-bootstrap body in one place ensures the ambient and
    /// explicit constructors share cache resolution, worker environment handoff,
    /// startup error handling and guard ownership.
    async fn start_async_split_from_bootstrap(
        initial_bootstrap: TestBootstrapSettings,
    ) -> BootstrapResult<(ClusterHandle, ClusterGuard)> {
        use tracing::Instrument;

        let span = info_span!(target: LOG_TARGET, "test_cluster", async_mode = true);

        // Sync bootstrap preparation (no await needed).
        let cache_config = cache_config_from_bootstrap(&initial_bootstrap);
        let env_vars = initial_bootstrap.environment.to_env();

        // Async postgres startup, instrumented with the span.
        // Box::pin to avoid large future on the stack.
        let outcome = Box::pin(start_postgres_async(
            initial_bootstrap,
            &env_vars,
            &cache_config,
        ))
        .instrument(span.clone())
        .await?;

        let handle = ClusterHandle::new(outcome.bootstrap.clone());
        let guard = ClusterGuard::new_async(outcome.bootstrap, env_vars, span);

        Ok((handle, guard))
    }

    /// Explicitly shuts down an async cluster.
    ///
    /// This method should be called for clusters created with [`start_async()`](Self::start_async)
    /// to ensure proper cleanup. It consumes `self` to prevent the `Drop` implementation from
    /// attempting duplicate shutdown.
    ///
    /// For worker-managed clusters (root privileges), the worker subprocess is invoked
    /// synchronously via `spawn_blocking`.
    ///
    /// # Errors
    ///
    /// Returns an error if the shutdown operation fails. The cluster resources are released
    /// regardless of whether shutdown succeeds.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use pg_embedded_setup_unpriv::TestCluster;
    ///
    /// #[tokio::test]
    /// async fn test_explicit_shutdown() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
    ///     let cluster = TestCluster::start_async().await?;
    ///     // ... use cluster ...
    ///     cluster.stop_async().await?;
    ///     Ok(())
    /// }
    /// ```
    pub async fn stop_async(mut self) -> BootstrapResult<()> {
        let context = shutdown::stop_context(self.handle.settings());
        shutdown::log_async_stop(&context, true);

        let result = shutdown::stop_worker_managed_async(
            &self.guard.bootstrap,
            &self.guard.env_vars,
            &context,
        )
        .await;
        self.guard.stopped = true;
        result
    }
}
