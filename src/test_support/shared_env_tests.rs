//! Unit and property tests for `shared_env::CapturedEnv`, which decides whether
//! a later environment may reuse the shared cluster.
//!
//! They drive the recorder and the comparison directly, so no cluster is
//! bootstrapped. The fresh-process tests in `tests/shared_fixtures_env_*.rs`
//! cover the wiring into the singleton.

use ortho_config::{EnvSource, MapEnv};
use proptest::prelude::*;
use rstest::rstest;

use super::*;
use crate::test_support::{injected_env, injected_env_with};

/// Captures `env` as if bootstrap had read `keys` from it.
fn captured(source: &ConfigSource, env: MapEnv, keys: &[&str]) -> CapturedEnv {
    let recorder = RecordingEnv::new(env);
    for key in keys {
        drop(recorder.get(key));
    }
    CapturedEnv::new(source, &recorder, None)
}

fn explicit() -> ConfigSource {
    ConfigSource::Explicit(Box::new(crate::TestBootstrapConfig::new(
        PgEnvCfg::default(),
    )))
}

const KEYS: [&str; 4] = ["PG_EMBEDDED_WORKER", "PATH", "HOME", "TZDIR"];

#[rstest]
fn two_injected_environments_always_match() {
    let first = captured(&ConfigSource::Ambient, injected_env(), &KEYS);

    first
        .ensure_matches(&ConfigSource::Ambient, &injected_env(), false)
        .expect("two calls to injected_env() must count as the same");
}

#[rstest]
#[case::unrelated_variable("UNRELATED", "changed")]
#[case::unrecognized_setting("PG_FOO", "changed")]
#[case::search_path_finding_the_same_worker("PATH", "/nonexistent/elsewhere")]
fn differences_bootstrap_does_not_see_are_accepted(#[case] key: &str, #[case] value: &str) {
    let env = MapEnv::new().with_var("PATH", "/nonexistent/first");
    let first = captured(&ConfigSource::Ambient, env.clone(), &KEYS);

    first
        .ensure_matches(&ConfigSource::Ambient, &env.with_var(key, value), false)
        .expect("the difference should not count");
}

#[rstest]
#[case::read_variable("TZDIR")]
#[case::setting_added_later("PG_PASSWORD")]
fn a_difference_names_the_variable_and_not_its_value(#[case] key: &str) {
    let env = MapEnv::new();
    let first = captured(&ConfigSource::Ambient, env.clone(), &KEYS);
    let changed = env.with_var(key, "s3cret-value");

    let message = first
        .ensure_matches(&ConfigSource::Ambient, &changed, false)
        .expect_err("the difference should count")
        .to_string();

    assert!(message.contains(key), "should name {key}: {message}");
    assert!(!message.contains("s3cret"), "leaked a value: {message}");
    assert!(!message.contains("attempt failed"), "{message}");
}

#[rstest]
fn an_explicit_capture_ignores_settings_it_never_read() {
    let first = captured(&explicit(), MapEnv::new(), &["TZDIR"]);

    first
        .ensure_matches(&explicit(), &MapEnv::new().with_var("PG_PORT", "1"), false)
        .expect("the explicit path does not read PG_PORT");
}

#[rstest]
fn an_environment_call_cannot_reuse_an_explicit_capture() {
    let first = captured(&explicit(), injected_env_with([("TZ", None::<&str>)]), &[]);

    let message = first
        .ensure_matches(&ConfigSource::Ambient, &injected_env(), true)
        .expect_err("the cluster came from an explicit configuration")
        .to_string();

    assert!(message.contains("explicit configuration"), "{message}");
    assert!(message.contains("attempt failed"), "{message}");
}

#[rstest]
fn loads_that_differ_without_a_nameable_setting_still_differ() {
    let mut differences = Differences::default();

    compare_configs(
        &LoadedConfig::Failed(BTreeMap::new()),
        &LoadedConfig::Loaded(Box::default()),
        &mut differences,
    );

    assert!(differences.loads);
    assert!(differences.names.is_empty());
}

#[rstest]
fn a_failed_load_matches_itself_and_nothing_else() {
    let broken = MapEnv::new().with_var("PG_PORT", "not-a-port");
    let first = captured(&ConfigSource::Ambient, broken.clone(), &[]);

    first
        .ensure_matches(&ConfigSource::Ambient, &broken, true)
        .expect("the same failing load must replay the failure");

    let message = first
        .ensure_matches(&ConfigSource::Ambient, &MapEnv::new(), true)
        .expect_err("a load that now succeeds differs")
        .to_string();
    assert!(message.contains("loads differ"), "{message}");
    assert!(!message.contains("not-a-port"), "leaked a value: {message}");
}

/// A directory holding an executable named as the worker is.
#[cfg(unix)]
fn directory_with_worker() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().expect("create a temporary directory");
    let worker = directory.path().join("pg_worker");
    std::fs::write(&worker, "").expect("write the worker");
    std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o755))
        .expect("make the worker executable");
    directory
}

#[cfg(unix)]
#[rstest]
fn a_search_path_finding_another_worker_is_a_difference() {
    let (first_dir, other_dir) = (directory_with_worker(), directory_with_worker());
    let on_path = |directory: &tempfile::TempDir| MapEnv::new().with_var("PATH", directory.path());
    let first = captured(&ConfigSource::Ambient, on_path(&first_dir), &KEYS);

    let message = first
        .ensure_matches(&ConfigSource::Ambient, &on_path(&other_dir), false)
        .expect_err("another worker must count")
        .to_string();

    assert!(message.contains("PATH"), "{message}");
    let leaked = other_dir.path().to_string_lossy();
    assert!(
        !message.contains(leaked.as_ref()),
        "leaked a value: {message}"
    );
}

/// Two inputs can fail with one message, which must not make them match.
#[rstest]
fn distinct_inputs_that_fail_alike_do_not_match() {
    let broken = |port: &str| MapEnv::new().with_var("PG_PORT", port);
    let first = captured(&ConfigSource::Ambient, broken("[1]"), &[]);

    first
        .ensure_matches(
            &ConfigSource::Ambient,
            &broken("[1]").with_var("PG_FOO", "1"),
            true,
        )
        .expect("an unrecognized name must not count beside a failed load");
    let message = first
        .ensure_matches(&ConfigSource::Ambient, &broken("[2]"), true)
        .expect_err("another invalid value differs")
        .to_string();
    assert!(message.contains("PG_PORT"), "{message}");
    assert!(!message.contains("[2]"), "leaked a value: {message}");
}

#[cfg(unix)]
#[rstest]
fn the_worker_bootstrap_chose_is_retained() {
    let (chosen_dir, searched_dir) = (directory_with_worker(), directory_with_worker());
    let on_path = |directory: &tempfile::TempDir| MapEnv::new().with_var("PATH", directory.path());
    let chosen = Utf8PathBuf::from_path_buf(chosen_dir.path().join("pg_worker"))
        .expect("the temporary path should be UTF-8");
    let recorder = RecordingEnv::new(on_path(&searched_dir));
    drop(recorder.get("PATH"));

    let first = CapturedEnv::new(&ConfigSource::Ambient, &recorder, Some(&chosen));

    first
        .ensure_matches(&ConfigSource::Ambient, &on_path(&chosen_dir), false)
        .expect("a search finding the chosen worker matches");
    first
        .ensure_matches(&ConfigSource::Ambient, &on_path(&searched_dir), false)
        .expect_err("the captured PATH finds another worker than the one chosen");
}

#[cfg(unix)]
#[rstest]
fn an_unusable_search_path_matches_only_itself() {
    use std::os::unix::ffi::OsStringExt;

    let unusable = MapEnv::new().with_var("PATH", OsString::from_vec(vec![0xff]));
    let usable = MapEnv::new().with_var("PATH", "/nonexistent/first");

    captured(&ConfigSource::Ambient, unusable.clone(), &KEYS)
        .ensure_matches(&ConfigSource::Ambient, &unusable, true)
        .expect("the same value must replay the failure");
    let message = captured(&ConfigSource::Ambient, usable, &KEYS)
        .ensure_matches(&ConfigSource::Ambient, &unusable, false)
        .expect_err("a PATH that cannot be searched differs")
        .to_string();
    assert!(message.contains("PATH"), "{message}");
}

proptest! {
    #[test]
    fn variables_bootstrap_never_read_do_not_count(
        read in "[a-z0-9/]{0,12}",
        name in "UNREAD_[A-Z]{1,8}",
        value in "[a-z0-9]{0,12}",
    ) {
        let env = MapEnv::new().with_var("TZDIR", &read);
        let first = captured(&ConfigSource::Ambient, env.clone(), &KEYS);

        let result = first.ensure_matches(&ConfigSource::Ambient, &env.with_var(name, value), false);

        prop_assert!(result.is_ok());
    }

    #[test]
    fn any_change_to_a_read_value_names_only_the_variable(
        before in "before-[a-z0-9]{0,12}",
        after in "after-[a-z0-9]{8,12}",
    ) {
        let env = MapEnv::new().with_var("TZDIR", &before);
        let first = captured(&ConfigSource::Ambient, env.clone(), &KEYS);

        let message = first
            .ensure_matches(&ConfigSource::Ambient, &env.with_var("TZDIR", &after), false)
            .map_err(|err| err.to_string())
            .err()
            .unwrap_or_default();

        prop_assert!(message.contains("TZDIR"), "{message}");
        prop_assert!(!message.contains(&before) && !message.contains(&after), "{message}");
    }
}
