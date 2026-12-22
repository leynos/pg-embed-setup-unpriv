//! The ordinary use of the supported environment-injected shared handle: two
//! separate calls, each with its own `injected_env()`, share one cluster.
//!
//! The singleton can be primed only once per process, so this file holds one
//! test.
#![cfg(unix)]

#[path = "support/cluster_skip.rs"]
mod cluster_skip;
#[path = "support/skip.rs"]
mod skip;

use cluster_skip::cluster_skip_message;
use pgtestkit::{
    PgEnvCfg,
    fixtures::{injected_env, injected_env_with, shared_cluster_handle_in},
};
use tracing::warn;

#[test]
fn separate_injected_environments_share_one_cluster() {
    let ambient: Vec<_> = std::env::vars_os().collect();
    let first = shared_cluster_handle_in(injected_env());
    let second = shared_cluster_handle_in(injected_env());

    match (&first, &second) {
        (Ok(one), Ok(two)) => assert!(std::ptr::eq(*one, *two), "expected the same handle"),
        (Err(one), Err(two)) => {
            // A host that cannot start PostgreSQL must still replay, not conflict.
            assert!(
                two.to_string().contains("previously failed"),
                "expected the cached failure: {two}"
            );
            let debug = format!("{one:?}");
            if let Some(reason) = cluster_skip_message(&one.to_string(), Some(&debug)) {
                warn!("SKIP: {reason}");
                return;
            }
        }
        _ => panic!("the second call must repeat the first outcome"),
    }
    first.expect("the cluster should start");

    // Whatever the process already sets, the override must differ from it. The
    // loaded value is compared, because the loader trims what it reads.
    let ambient_limit = PgEnvCfg::load()
        .expect("load the ambient configuration")
        .max_connections;
    let other = if ambient_limit == Some(41) {
        "42"
    } else {
        "41"
    };
    let conflict =
        shared_cluster_handle_in(injected_env_with([("PG_MAX_CONNECTIONS", Some(other))]))
            .expect_err("a different setting must not reuse the cluster")
            .to_string();
    assert!(conflict.contains("PG_MAX_CONNECTIONS"), "{conflict}");
    assert!(!conflict.contains(other), "leaked a value: {conflict}");
    assert_eq!(
        ambient,
        std::env::vars_os().collect::<Vec<_>>(),
        "the process environment must not change"
    );
}
