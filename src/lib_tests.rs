//! Tests for crate-root helpers that do not belong to a sub-module.

use camino::Utf8PathBuf;
use ortho_config::MapEnv;
use rstest::rstest;

use super::{default_settings_for, env_source_double::SourceWithHomeFallback};

/// The installation directory is derived from `HOME`, then `USERPROFILE`, then
/// the source's home fallback, then the temporary directory. An empty variable
/// is treated as absent.
#[rstest]
#[case::home(Some("/home/home"), None, None, "/home/home")]
#[case::empty_home_uses_userprofile(Some(""), Some("/home/profile"), None, "/home/profile")]
#[case::fallback_when_no_home(None, None, Some("/home/fallback"), "/home/fallback")]
fn default_settings_installation_dir_follows_home_order(
    #[case] home: Option<&str>,
    #[case] userprofile: Option<&str>,
    #[case] fallback: Option<&str>,
    #[case] expected_home: &str,
) {
    let mut env = MapEnv::new();
    if let Some(value) = home {
        env.insert("HOME", value);
    }
    if let Some(value) = userprofile {
        env.insert("USERPROFILE", value);
    }
    let settings = match fallback {
        Some(path) => default_settings_for(&SourceWithHomeFallback::new(path)),
        None => default_settings_for(&env),
    };
    let expected = Utf8PathBuf::from(expected_home)
        .join(".theseus")
        .join("postgresql");
    assert_eq!(
        Utf8PathBuf::from_path_buf(settings.installation_dir).expect("installation_dir is UTF-8"),
        expected,
    );
}

/// A closed source with no home at all falls back to the temporary directory.
#[test]
fn default_settings_uses_the_temp_dir_for_a_closed_source() {
    let settings = default_settings_for(&MapEnv::new());
    let temp = Utf8PathBuf::from_path_buf(std::env::temp_dir())
        .expect("temp dir is UTF-8")
        .join(".theseus")
        .join("postgresql");
    assert_eq!(
        Utf8PathBuf::from_path_buf(settings.installation_dir).expect("installation_dir is UTF-8"),
        temp,
    );
}
