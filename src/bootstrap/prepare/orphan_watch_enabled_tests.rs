//! Tests for the orphan-watcher opt-out toggle.
//!
//! Kept in its own module so `orphan_watch_tests` (the behavioural watcher
//! suite) stays under the module line limit.

use ortho_config::MapEnv;

/// `PG_EMBED_ORPHAN_WATCHER=off` disables the watcher; an unset or other value
/// leaves it enabled.
#[test]
fn watcher_enabled_honours_the_opt_out_variable() {
    let off = MapEnv::new().with_var(super::OPT_OUT_VAR, "off");
    assert!(
        !super::watcher_enabled(&off),
        "off must disable the watcher"
    );

    let unset = MapEnv::new();
    assert!(
        super::watcher_enabled(&unset),
        "unset must leave it enabled"
    );

    let other = MapEnv::new().with_var(super::OPT_OUT_VAR, "on");
    assert!(
        super::watcher_enabled(&other),
        "a value other than off must leave it enabled"
    );
}
