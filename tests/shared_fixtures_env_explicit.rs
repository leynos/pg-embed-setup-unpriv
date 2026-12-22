//! Environment matching when an explicit configuration primed the shared
//! cluster.
//!
//! The singleton can be primed only once per process, so this file holds one
//! test.
#![cfg(unix)]

use camino::Utf8PathBuf;
use ortho_config::{EnvSource, MapEnv};
use pgtestkit::{
    PgEnvCfg,
    TestBootstrapConfig,
    fixtures::{
        injected_env,
        injected_env_with,
        shared_cluster_handle_in,
        shared_cluster_handle_with_config_in,
    },
};

/// Fails bootstrap quickly on a time zone directory that does not exist.
fn environment(tzdir: &str) -> MapEnv { injected_env_with([("TZDIR", Some(tzdir)), ("TZ", None)]) }

/// Names the staged worker, without which a root run fails before it reads the
/// time zone, leaving that difference nothing to be compared with.
fn config() -> TestBootstrapConfig {
    let config = TestBootstrapConfig::new(PgEnvCfg::default());
    match injected_env().get("PG_EMBEDDED_WORKER") {
        Some(worker) => config.with_worker_binary(
            Utf8PathBuf::from_path_buf(worker.into()).expect("the worker path should be UTF-8"),
        ),
        None => config,
    }
}

#[test]
fn an_explicit_first_call_governs_later_environments() {
    let first =
        shared_cluster_handle_with_config_in(config(), environment("/nonexistent/first-zones"))
            .expect_err("an invalid TZDIR must fail")
            .to_string();

    assert!(
        first.contains("time zone database not found"),
        "the priming call must get as far as the time zone: {first}"
    );

    let replayed =
        shared_cluster_handle_with_config_in(config(), environment("/nonexistent/first-zones"))
            .expect_err("the failure is cached")
            .to_string();
    assert!(
        replayed.contains("previously failed"),
        "{first}\n{replayed}"
    );

    let differing =
        shared_cluster_handle_with_config_in(config(), environment("/nonexistent/other-zones"))
            .expect_err("a different value must conflict")
            .to_string();
    assert!(differing.contains("TZDIR"), "{differing}");
    assert!(
        !differing.contains("other-zones"),
        "leaked a value: {differing}"
    );

    let injected = shared_cluster_handle_in(environment("/nonexistent/first-zones"))
        .expect_err("an environment call cannot reuse an explicit configuration")
        .to_string();
    assert!(injected.contains("explicit configuration"), "{injected}");
    assert!(
        injected.contains("first initialization attempt failed"),
        "{injected}"
    );
}
