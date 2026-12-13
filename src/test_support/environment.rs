//! Injected environment sources for tests that must not mutate the process.
//!
//! The library no longer applies a scoped process environment. Tests that need
//! configuration variables build a [`MapEnv`] from the current process values
//! (a read, never a write), add their overrides, and pass it to an
//! environment-aware entry point. The worker discovered by
//! [`worker_binary_for_tests`](super::worker_binary_for_tests) is installed as
//! `PG_EMBEDDED_WORKER` so cluster starts can find it without a process-wide
//! write.

use std::ffi::OsStr;

use ortho_config::MapEnv;

use super::worker_env;

/// Builds an environment source from the current process values.
///
/// # Examples
///
/// ```
/// use ortho_config::EnvSource;
/// use pg_embedded_setup_unpriv::test_support::injected_env;
///
/// let env = injected_env();
/// assert_eq!(env.get("PATH"), std::env::var_os("PATH"));
/// ```
#[must_use]
pub fn injected_env() -> MapEnv {
    injected_env_with(std::iter::empty::<(String, Option<String>)>())
}

/// Builds an environment source from the process values plus `overrides`.
///
/// A `None` value removes the variable, matching the set/unset convention the
/// removed scoped-environment helper used. Unless an override names
/// `PG_EMBEDDED_WORKER`, the worker resolved for this test binary is installed
/// so a cluster lifecycle can launch it.
///
/// # Examples
///
/// ```
/// use ortho_config::EnvSource;
/// use pg_embedded_setup_unpriv::test_support::injected_env_with;
///
/// let env = injected_env_with([("PG_PORT", Some("5544")), ("TZ", None)]);
/// assert_eq!(env.get("PG_PORT").as_deref(), Some("5544".as_ref()));
/// assert!(env.get("TZ").is_none());
/// ```
#[must_use]
pub fn injected_env_with<I, K, V>(overrides: I) -> MapEnv
where
    I: IntoIterator<Item = (K, Option<V>)>,
    K: Into<String>,
    V: AsRef<OsStr>,
{
    let mut env = process_environment();
    let worker_named = apply_overrides(&mut env, overrides);
    install_worker_unless_named(&mut env, worker_named);
    env
}

/// Copies every UTF-8 process variable into a fresh source.
fn process_environment() -> MapEnv {
    let mut env = MapEnv::new();
    for (key, value) in std::env::vars_os() {
        if let Ok(key_string) = key.into_string() {
            env.insert(key_string, value);
        }
    }
    env
}

/// Applies each override, returning whether one named `PG_EMBEDDED_WORKER`.
fn apply_overrides<I, K, V>(env: &mut MapEnv, overrides: I) -> bool
where
    I: IntoIterator<Item = (K, Option<V>)>,
    K: Into<String>,
    V: AsRef<OsStr>,
{
    let mut worker_named = false;
    for (override_key, override_value) in overrides {
        let key = override_key.into();
        worker_named |= key == "PG_EMBEDDED_WORKER";
        match override_value {
            Some(value) => env.insert(key, value),
            None => env.remove(&key),
        }
    }
    worker_named
}

/// Installs the test binary's worker unless an override already named one.
fn install_worker_unless_named(env: &mut MapEnv, worker_named: bool) {
    if worker_named {
        return;
    }
    if let Some(worker) = worker_env::worker_binary() {
        env.insert("PG_EMBEDDED_WORKER", worker);
    }
}
