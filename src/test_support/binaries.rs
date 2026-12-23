//! Runtime resolution of test helper binaries for Cargo and nextest runs.
//!
//! `cargo test` bakes a binary path into an integration test at compile time.
//! `cargo nextest run --archive-file` extracts binaries into a fresh target
//! directory and exposes the remapped paths through `NEXTEST_BIN_EXE_<name>`
//! at run time. Resolving through this module keeps archive runs from
//! executing a stale binary from the original build tree, and keeps optional
//! binaries absent when their feature was not compiled.

use std::ffi::OsString;

/// Returns whether this process is running under `cargo nextest`.
///
/// # Examples
///
/// ```
/// use pgtestkit::test_support::is_nextest_run;
///
/// # let _ = is_nextest_run();
/// ```
#[must_use]
pub fn is_nextest_run() -> bool { is_nextest_with(&|key| std::env::var_os(key)) }

/// Resolves a test helper binary, preferring nextest's runtime path.
///
/// Under nextest, a missing `NEXTEST_BIN_EXE_<name>` is not replaced by the
/// compile-time Cargo path, because that path can name the build tree rather
/// than the archive's extracted directory. For ordinary Cargo tests, the
/// runtime `CARGO_BIN_EXE_<name>` value is preferred, then the supplied
/// compile-time value.
///
/// # Examples
///
/// ```
/// use pgtestkit::test_support::resolve_test_binary;
///
/// let binary = resolve_test_binary("pgtestkit", Some("target/debug/pgtestkit"));
/// # let _ = binary;
/// ```
#[must_use]
pub fn resolve_test_binary(name: &str, cargo_compile_time: Option<&str>) -> Option<OsString> {
    resolve_with(name, cargo_compile_time, &|key| std::env::var_os(key))
}

/// Returns whether `lookup` reports a nextest run.
fn is_nextest_with(lookup: &impl Fn(&str) -> Option<OsString>) -> bool {
    non_empty(lookup("NEXTEST")).is_some()
}

/// Resolves a binary path from a supplied environment lookup.
///
/// A non-empty nextest path is returned even when it points at no file: the
/// caller then fails on the missing executable instead of silently running a
/// stale build-tree copy. When nextest is active, an absent nextest value has
/// no fallback. For ordinary Cargo runs, runtime `CARGO_BIN_EXE_<name>` is
/// preferred and the compile-time value is the final fallback.
fn resolve_with(
    name: &str,
    cargo_compile_time: Option<&str>,
    lookup: &impl Fn(&str) -> Option<OsString>,
) -> Option<OsString> {
    let nextest_key = format!("NEXTEST_BIN_EXE_{name}");
    if let Some(path) = non_empty(lookup(&nextest_key)) {
        return Some(path);
    }
    if is_nextest_with(lookup) {
        return None;
    }
    let cargo_key = format!("CARGO_BIN_EXE_{name}");
    if let Some(path) = non_empty(lookup(&cargo_key)) {
        return Some(path);
    }
    cargo_compile_time
        .filter(|path| !path.is_empty())
        .map(OsString::from)
}

/// Drops empty values, which Cargo treats as unset.
fn non_empty(value: Option<OsString>) -> Option<OsString> {
    value.filter(|candidate| !candidate.is_empty())
}

#[cfg(test)]
#[path = "binaries_tests.rs"]
mod tests;
