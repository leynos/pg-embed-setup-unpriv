//! Cached failure and environment matching for the supported
//! environment-injected shared handle.
//!
//! The singleton can be primed only once per process, so this file holds one
//! test.
#![cfg(unix)]

use ortho_config::MapEnv;
use pgtestkit::{
    PgEnvCfg,
    TestBootstrapConfig,
    fixtures::{
        injected_env_with,
        shared_cluster_handle,
        shared_cluster_handle_in,
        shared_cluster_handle_with_config_in,
    },
    test_support,
};

const MISSING_WORKER: &str = "/nonexistent/pg_worker";

/// Fails bootstrap before any download by naming a worker that does not exist.
fn missing_worker_with(extra: &[(&str, &str)]) -> MapEnv {
    injected_env_with(
        std::iter::once(("PG_EMBEDDED_WORKER", Some(MISSING_WORKER)))
            .chain(extra.iter().map(|&(key, value)| (key, Some(value)))),
    )
}

#[test]
fn a_cached_failure_is_replayed_only_to_a_matching_environment() {
    let ambient: Vec<_> = std::env::vars_os().collect();
    let first = shared_cluster_handle_in(missing_worker_with(&[]))
        .expect_err("a missing worker must fail")
        .to_string();
    assert!(!first.contains("previously failed"), "{first}");

    for env in [
        missing_worker_with(&[]),
        missing_worker_with(&[("UNRELATED", "1")]),
        missing_worker_with(&[("PG_FOO", "1")]),
    ] {
        let replayed = shared_cluster_handle_in(env)
            .expect_err("the failure is cached")
            .to_string();
        assert!(replayed.contains("previously failed"), "{replayed}");
    }

    let conflict = shared_cluster_handle_in(injected_env_with([(
        "PG_EMBEDDED_WORKER",
        Some("/nonexistent/other_worker"),
    )]))
    .expect_err("a different worker must conflict")
    .to_string();
    assert!(conflict.contains("PG_EMBEDDED_WORKER"), "{conflict}");
    assert!(
        conflict.contains("first initialization attempt failed"),
        "{conflict}"
    );
    assert!(
        !conflict.contains("other_worker"),
        "leaked a value: {conflict}"
    );

    let explicit = shared_cluster_handle_with_config_in(
        TestBootstrapConfig::new(PgEnvCfg::default()),
        missing_worker_with(&[]),
    )
    .expect_err("an explicit call cannot reuse an environment's cluster")
    .to_string();
    assert!(explicit.contains("different configuration"), "{explicit}");

    // Callers who supplied no environment, or used the unsupported helpers,
    // behave as before.
    for reused in [
        shared_cluster_handle(),
        test_support::shared_cluster_handle_in(injected_env_with([("PG_PORT", Some("1"))])),
    ] {
        let message = reused.expect_err("the failure is cached").to_string();
        assert!(message.contains("previously failed"), "{message}");
    }
    assert_eq!(
        ambient,
        std::env::vars_os().collect::<Vec<_>>(),
        "the process environment must not change"
    );
}
