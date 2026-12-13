//! Compile-time fixture for the environment-injected public surface.
//!
//! `tests/ui.rs` includes this as a module of the `ui` integration test on
//! every platform. It proves that a consumer crate can build a `MapEnv`, pass
//! it to each environment-aware constructor, and satisfy the
//! `EnvSource + ScanEnvSource + 'static` bound, without starting a cluster.

use std::sync::Arc;

use ortho_config::{EnvSource as _, MapEnv};
use pg_embedded_setup_unpriv::{
    BootstrapResult,
    TestBootstrapConfig,
    TestCluster,
    bootstrap_for_tests_with_config_and_env,
    bootstrap_for_tests_with_env,
    run_with_env,
};

/// Builds an injected source the way a caller would.
fn injected() -> Arc<MapEnv> { Arc::new(MapEnv::new().with_var("TZ", "UTC")) }

/// Names the environment-aware constructors without running them.
///
/// Keeping the calls in an uncalled function proves that each signature
/// accepts an `Arc<MapEnv>` under the `EnvSource + ScanEnvSource + 'static`
/// bound, whilst leaving the fixture safe to execute.
fn constructors_compile(config: TestBootstrapConfig) -> BootstrapResult<()> {
    let source = injected();
    // `run_with_env` returns unit, so its result is a bare statement. The rest
    // return values a caller would use, so they bind to `_` like the sibling
    // `explicit_settings_surface` fixture.
    run_with_env(Arc::clone(&source))?;
    let _ = bootstrap_for_tests_with_env(Arc::clone(&source))?;
    let _ = bootstrap_for_tests_with_config_and_env(config.clone(), source.as_ref())?;
    let _ = TestCluster::new_with_env(Arc::clone(&source))?;
    let _ = TestCluster::new_with_config_and_env(config.clone(), source.as_ref())?;
    let _ = TestCluster::new_split_with_env(Arc::clone(&source))?;
    let _ = TestCluster::new_split_with_config_and_env(config, source.as_ref())?;
    Ok(())
}

/// References the constructor signatures without invoking them.
pub fn verify_surface() {
    const _: fn(TestBootstrapConfig) -> BootstrapResult<()> = constructors_compile;

    let env = MapEnv::new().with_var("TZ", "UTC");
    assert_eq!(env.get("TZ").as_deref(), Some(std::ffi::OsStr::new("UTC")));
}
