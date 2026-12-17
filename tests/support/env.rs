//! Environment helpers for integration tests.
//!
//! Tests never change the process environment. These helpers build an injected
//! [`MapEnv`] from the process values plus the scenario's overrides; the
//! library reads configuration and launch inputs from that source.

use std::ffi::{OsStr, OsString};

use ortho_config::MapEnv;
use pg_embedded_setup_unpriv::test_support;

/// Collection type for environment overrides.
pub type ScopedEnvVars = Vec<(OsString, Option<OsString>)>;

/// Builds environment overrides from any iterable of key/value pairs.
pub fn build_env<I, K, V>(vars: I) -> ScopedEnvVars
where
    I: IntoIterator<Item = (K, V)>,
    K: Into<OsString>,
    V: Into<OsString>,
{
    let mut env: ScopedEnvVars = vars
        .into_iter()
        .map(|(key, value)| (key.into(), Some(value.into())))
        .collect();

    if env
        .iter()
        .any(|(key, _)| key.as_os_str() == OsStr::new("PG_EMBEDDED_WORKER"))
    {
        return env;
    }

    if let Some(worker) = test_support::worker_binary_for_tests() {
        env.push((OsString::from("PG_EMBEDDED_WORKER"), Some(worker)));
    }

    env
}

/// Builds an injected environment from the process values plus `overrides`.
///
/// The process environment is read, never written. An override with a `None`
/// value removes the variable from the injected source. Unless an override
/// names `PG_EMBEDDED_WORKER`, the worker resolved for this test binary is
/// installed so a cluster lifecycle can launch it.
pub fn injected_env(vars: impl IntoIterator<Item = (OsString, Option<OsString>)>) -> MapEnv {
    let mut env = process_env();
    let mut worker_named = false;
    for (raw_key, raw_value) in vars {
        let Ok(key) = raw_key.into_string() else {
            continue;
        };
        worker_named |= key == "PG_EMBEDDED_WORKER";
        match raw_value {
            Some(value) => env.insert(key, value),
            None => env.remove(&key),
        }
    }
    if !worker_named && let Some(worker) = test_support::worker_binary_for_tests() {
        env.insert("PG_EMBEDDED_WORKER", worker);
    }
    env
}

/// Copies the current process environment into a closed source.
fn process_env() -> MapEnv {
    let mut env = MapEnv::new();
    for (raw_key, value) in std::env::vars_os() {
        if let Ok(key) = raw_key.into_string() {
            env.insert(key, value);
        }
    }
    env
}
