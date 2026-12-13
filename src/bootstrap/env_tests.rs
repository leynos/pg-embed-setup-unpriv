//! Tests for bootstrap environment discovery helpers.

#[cfg(all(unix, not(target_os = "macos")))]
use std::ffi::OsString;
#[cfg(all(unix, not(target_os = "macos")))]
use std::os::unix::ffi::OsStringExt;
#[cfg(all(unix, not(target_os = "macos")))]
use std::os::unix::fs::PermissionsExt;

use ortho_config::MapEnv;

#[cfg(all(unix, not(target_os = "macos")))]
use super::worker_binary_from_env_with;
#[cfg(all(unix, not(target_os = "macos")))]
use super::{BootstrapErrorKind, WORKER_BINARY_NAME};
use super::{
    DEFAULT_SHUTDOWN_TIMEOUT,
    discover_worker_from_path_value,
    find_timezone_dir,
    parse_shutdown_timeout,
    prepare_timezone_env_with,
    shutdown_timeout_from_env_with,
    validate_shutdown_timeout_secs,
    validate_worker_path,
};
#[cfg(all(unix, not(target_os = "macos")))]
use crate::bootstrap::mode::ExecutionPrivileges;

/// Builds an injected source from explicit set/unset pairs.
fn map_env(vars: &[(&str, Option<&str>)]) -> MapEnv {
    let mut env = MapEnv::new();
    for (key, value) in vars {
        match value {
            Some(candidate) => env.insert(*key, *candidate),
            None => env.remove(key),
        }
    }
    env
}

#[cfg(all(unix, not(target_os = "macos")))]
fn write_executable(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(path, b"#!/bin/sh\nexit 0\n")?;
    let mut perms = std::fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms)?;
    Ok(())
}

#[test]
fn shutdown_timeout_defaults_when_env_absent() {
    let env = map_env(&[("PG_SHUTDOWN_TIMEOUT_SECS", None)]);
    let timeout = shutdown_timeout_from_env_with(&env).expect("absent env yields default");
    assert_eq!(timeout, DEFAULT_SHUTDOWN_TIMEOUT);
}

#[test]
fn shutdown_timeout_reads_valid_value() {
    let env = map_env(&[("PG_SHUTDOWN_TIMEOUT_SECS", Some(" 42 "))]);
    let timeout = shutdown_timeout_from_env_with(&env).expect("valid env parses");
    assert_eq!(timeout, std::time::Duration::from_secs(42));
}

#[test]
fn parse_shutdown_timeout_rejects_empty_and_non_numeric() {
    assert!(parse_shutdown_timeout("").is_err(), "empty must fail");
    assert!(
        parse_shutdown_timeout("abc").is_err(),
        "non-numeric must fail"
    );
}

#[test]
fn validate_shutdown_timeout_secs_enforces_bounds() {
    assert!(
        validate_shutdown_timeout_secs(0, "0").is_err(),
        "zero rejected"
    );
    assert!(
        validate_shutdown_timeout_secs(601, "601").is_err(),
        "over-limit rejected"
    );
    assert_eq!(
        validate_shutdown_timeout_secs(30, "30").expect("in-range accepted"),
        std::time::Duration::from_secs(30),
    );
}

#[test]
fn validate_worker_path_rejects_empty_and_root() {
    assert!(
        validate_worker_path(&camino::Utf8PathBuf::from(""), "PG_EMBEDDED_WORKER").is_err(),
        "empty path rejected"
    );
    assert!(
        validate_worker_path(&camino::Utf8PathBuf::from("/"), "PG_EMBEDDED_WORKER").is_err(),
        "filesystem root rejected"
    );
}

#[test]
fn find_timezone_dir_returns_existing_candidate() {
    // The probe must return an existing directory when one is present, or
    // `None` when the platform lacks a time zone database.
    assert!(
        find_timezone_dir().is_none_or(camino::Utf8Path::exists),
        "reported timezone dir must exist when present"
    );
}

#[test]
fn prepare_timezone_env_defaults_zone_to_utc() {
    // Provide an explicit TZDIR so the call never depends on host tzdata (it
    // errors when no zoneinfo directory is discoverable), letting the UTC
    // default be asserted unconditionally.
    let temp = tempfile::tempdir().expect("tempdir");
    let tzdir = temp.path().to_str().expect("utf8 tempdir");
    let env = map_env(&[("TZ", None), ("TZDIR", Some(tzdir))]);
    let tz = prepare_timezone_env_with(&env).expect("timezone env prepared");
    assert_eq!(tz.zone, "UTC", "an unset TZ must default the zone to UTC");
    assert_eq!(tz.dir.as_deref().map(camino::Utf8Path::as_str), Some(tzdir));
}

#[test]
fn prepare_timezone_env_honours_explicit_zone_and_dir() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tzdir = temp.path().to_str().expect("utf8 tempdir");
    let env = map_env(&[("TZ", Some("Europe/London")), ("TZDIR", Some(tzdir))]);
    let tz = prepare_timezone_env_with(&env).expect("timezone env prepared");
    assert_eq!(tz.zone, "Europe/London");
    assert_eq!(tz.dir.as_deref().map(camino::Utf8Path::as_str), Some(tzdir),);
}

#[test]
fn prepare_timezone_env_rejects_missing_tzdir() {
    let env = map_env(&[("TZDIR", Some("/definitely/missing/zoneinfo"))]);
    assert!(
        prepare_timezone_env_with(&env).is_err(),
        "missing TZDIR should be rejected"
    );
}

#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn worker_binary_from_env_accepts_executable_override() {
    let temp = tempfile::tempdir().expect("tempdir");
    let worker = temp.path().join("pg_worker");
    write_executable(&worker).expect("stage executable fixture");
    let env = map_env(&[(
        "PG_EMBEDDED_WORKER",
        Some(worker.to_str().expect("utf8 path")),
    )]);

    let resolved = worker_binary_from_env_with(ExecutionPrivileges::Root, &env)
        .expect("executable override should validate")
        .expect("override should resolve to a path");
    assert_eq!(resolved.as_std_path(), worker);
}

#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn worker_binary_from_env_reports_missing_binary() {
    let temp = tempfile::tempdir().expect("tempdir");
    let missing = temp.path().join("pg_worker");
    let env = map_env(&[(
        "PG_EMBEDDED_WORKER",
        Some(missing.to_str().expect("utf8 path")),
    )]);

    let err = worker_binary_from_env_with(ExecutionPrivileges::Root, &env)
        .expect_err("missing worker binary should error");
    assert_eq!(err.kind(), BootstrapErrorKind::WorkerBinaryMissing);
}

#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn worker_binary_from_env_rejects_non_executable_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    let worker = temp.path().join("pg_worker");
    std::fs::write(&worker, b"not executable").expect("write file");
    let mut perms = std::fs::metadata(&worker).expect("stat").permissions();
    perms.set_mode(0o644);
    std::fs::set_permissions(&worker, perms).expect("chmod");
    let env = map_env(&[(
        "PG_EMBEDDED_WORKER",
        Some(worker.to_str().expect("utf8 path")),
    )]);

    let err = worker_binary_from_env_with(ExecutionPrivileges::Root, &env)
        .expect_err("non-executable worker binary should error");
    assert!(
        err.to_string().contains("executable"),
        "expected executability error, got: {err}"
    );
}

#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn worker_binary_from_env_discovers_worker_on_path() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bin_dir = temp.path().join("bin");
    std::fs::create_dir_all(&bin_dir).expect("create bin dir");
    write_executable(&bin_dir.join(WORKER_BINARY_NAME)).expect("stage executable fixture");

    let path_value = std::env::join_paths([bin_dir.clone()])
        .expect("join PATH")
        .to_str()
        .expect("utf8 PATH")
        .to_owned();
    let env = map_env(&[
        ("PG_EMBEDDED_WORKER", None),
        ("PATH", Some(path_value.as_str())),
    ]);

    let resolved = worker_binary_from_env_with(ExecutionPrivileges::Root, &env)
        .expect("discovery should validate")
        .expect("discovery should resolve to a path");
    assert_eq!(resolved.as_std_path(), bin_dir.join(WORKER_BINARY_NAME));
}

#[test]
fn discover_worker_returns_none_when_path_is_absent() {
    let result = discover_worker_from_path_value(None).expect("None PATH should not error");
    assert!(result.is_none(), "expected Ok(None) when PATH is absent");
}

#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn worker_binary_from_env_accepts_unprivileged_override() {
    let temp = tempfile::tempdir().expect("tempdir");
    let worker = temp.path().join("pg_worker");
    write_executable(&worker).expect("stage executable fixture");
    let env = map_env(&[(
        "PG_EMBEDDED_WORKER",
        Some(worker.to_str().expect("utf8 path")),
    )]);

    let resolved = worker_binary_from_env_with(ExecutionPrivileges::Unprivileged, &env)
        .expect("unprivileged execution now validates the worker")
        .expect("the override should resolve");
    assert_eq!(resolved.as_std_path(), worker);
}

#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn discover_worker_errors_on_non_utf8_path_entry() {
    let temp = tempfile::tempdir().expect("tempdir");
    let valid_dir = temp.path().join("valid");
    std::fs::create_dir_all(&valid_dir).expect("create valid dir");

    let non_utf8_component = OsString::from_vec(vec![0xff, 0xfe, 0xfd]);
    let non_utf8_dir = temp.path().join(&non_utf8_component);
    std::fs::create_dir_all(&non_utf8_dir).expect("create non-utf8 dir");

    let worker_path = valid_dir.join(WORKER_BINARY_NAME);
    std::fs::write(&worker_path, b"#!/bin/sh\nexit 0\n").expect("create pg_worker");
    let mut perms = std::fs::metadata(&worker_path)
        .expect("stat pg_worker")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&worker_path, perms).expect("chmod pg_worker");

    let path_value = std::env::join_paths([non_utf8_dir, valid_dir]).expect("join PATH");
    let err = discover_worker_from_path_value(Some(path_value))
        .expect_err("discover_worker_from_path should reject non-UTF-8 PATH entries");
    let message = err.to_string().to_lowercase();
    assert_eq!(
        err.kind(),
        BootstrapErrorKind::WorkerBinaryPathNonUtf8,
        "expected PATH UTF-8 error kind"
    );
    assert!(
        message.contains("path") && message.contains("non-utf-8"),
        "expected error mentioning PATH non-UTF-8, got: {message}"
    );
}
