//! Resolves the suite-built `root_playbook_cluster_bin` binary for the e2e test.
//!
//! The binary is a Cargo target compiled from
//! `examples/root_playbook_cluster.rs` under this test's feature selection, so
//! the suite builds it before any test runs. Nextest exposes its runtime path
//! through `NEXTEST_BIN_EXE_root_playbook_cluster_bin`, and Cargo exposes a
//! compile-time fallback through `CARGO_BIN_EXE_root_playbook_cluster_bin`.
//! This module never invokes Cargo; a missing executable is reported as a test
//! failure carrying its path.

use std::{env, ffi::OsString, fmt, path::PathBuf};

/// The binary target that runs the root-playbook example.
const BINARY: &str = "root_playbook_cluster_bin";

/// Nextest's runtime path to the binary target.
const NEXTEST_BIN_EXE: &str = "NEXTEST_BIN_EXE_root_playbook_cluster_bin";

/// Cargo's compile-time path to the binary target.
const CARGO_BIN_EXE: &str = "CARGO_BIN_EXE_root_playbook_cluster_bin";

/// A failure to locate the suite-built example binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExampleBinaryError {
    /// Neither nextest nor Cargo supplied a path.
    Unset,
    /// The selected path does not name an existing file.
    Missing {
        /// The path that was expected to contain the binary.
        path: PathBuf,
        /// The environment variable that supplied the path.
        variable: &'static str,
    },
}

impl fmt::Display for ExampleBinaryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unset => write!(
                formatter,
                "no suite-built {BINARY} binary: neither {NEXTEST_BIN_EXE} nor {CARGO_BIN_EXE} is \
                 set",
            ),
            Self::Missing { path, variable } => write!(
                formatter,
                "the suite-built {BINARY} binary from {variable} is missing at {}",
                path.display(),
            ),
        }
    }
}

impl std::error::Error for ExampleBinaryError {}

/// Returns the suite-built example binary.
///
/// Nextest's runtime path takes precedence over Cargo's compile-time path. The
/// selected path must exist as a file; otherwise the returned error names the
/// path so the end-to-end test fails with a useful diagnostic.
///
/// # Errors
///
/// Returns [`ExampleBinaryError`] when neither environment variable is set or
/// when the selected path does not name an existing file.
pub(crate) fn example_binary() -> Result<PathBuf, ExampleBinaryError> {
    resolve_example_binary(
        env::var_os(NEXTEST_BIN_EXE),
        option_env!("CARGO_BIN_EXE_root_playbook_cluster_bin").map(OsString::from),
    )
}

/// Selects a binary path from the runner-provided candidates.
fn resolve_example_binary(
    nextest: Option<OsString>,
    cargo: Option<OsString>,
) -> Result<PathBuf, ExampleBinaryError> {
    let (value, variable) = nextest
        .filter(|value| !value.is_empty())
        .map(|value| (value, NEXTEST_BIN_EXE))
        .or_else(|| {
            cargo
                .filter(|value| !value.is_empty())
                .map(|value| (value, CARGO_BIN_EXE))
        })
        .ok_or(ExampleBinaryError::Unset)?;
    let path = PathBuf::from(value);
    if path.is_file() {
        Ok(path)
    } else {
        Err(ExampleBinaryError::Missing { path, variable })
    }
}

#[cfg(test)]
mod tests {
    //! Check runner precedence and diagnostics for absent or missing binaries.

    use std::{
        ffi::OsString,
        fs,
        path::{Path, PathBuf},
    };

    use super::{
        CARGO_BIN_EXE,
        ExampleBinaryError,
        NEXTEST_BIN_EXE,
        example_binary,
        resolve_example_binary,
    };

    /// Writes a placeholder file that stands in for the built binary.
    fn placeholder(directory: &Path, name: &str) -> PathBuf {
        let path = directory.join(name);
        fs::write(&path, b"#!/bin/sh\n").expect("write placeholder binary");
        path
    }

    #[test]
    fn nextest_path_takes_precedence_over_cargo() {
        let directory = tempfile::tempdir().expect("create tempdir");
        let nextest = placeholder(directory.path(), "nextest-bin");
        let cargo = placeholder(directory.path(), "cargo-bin");
        let resolved = resolve_example_binary(
            Some(nextest.clone().into_os_string()),
            Some(cargo.into_os_string()),
        )
        .expect("resolve nextest binary");
        assert_eq!(resolved, nextest);
    }

    #[test]
    fn cargo_path_is_used_without_nextest() {
        let directory = tempfile::tempdir().expect("create tempdir");
        let cargo = placeholder(directory.path(), "cargo-bin");
        let resolved = resolve_example_binary(None, Some(cargo.clone().into_os_string()))
            .expect("resolve cargo binary");
        assert_eq!(resolved, cargo);
    }

    #[rstest::rstest]
    #[case::nextest(NEXTEST_BIN_EXE)]
    #[case::cargo(CARGO_BIN_EXE)]
    fn missing_binary_names_its_source_and_path(#[case] variable: &'static str) {
        let directory = tempfile::tempdir().expect("create tempdir");
        let missing = directory.path().join("missing-bin");
        let (nextest, cargo) = if variable == NEXTEST_BIN_EXE {
            // A stale runner path must fail even when Cargo has a valid binary.
            (
                Some(missing.as_os_str().to_owned()),
                placeholder(directory.path(), "cargo-bin"),
            )
        } else {
            (None, missing.clone())
        };
        let error = resolve_example_binary(nextest, Some(cargo.into_os_string()))
            .expect_err("missing binary must fail");
        assert_eq!(
            error,
            ExampleBinaryError::Missing {
                path: missing.clone(),
                variable,
            },
        );
        let message = error.to_string();
        assert!(message.contains(variable));
        assert!(message.contains(&missing.display().to_string()));
    }

    #[test]
    fn no_configured_path_is_reported() {
        let error = resolve_example_binary(None, None).expect_err("unconfigured binary must fail");
        assert_eq!(error, ExampleBinaryError::Unset);
        let message = error.to_string();
        assert!(
            message.contains(NEXTEST_BIN_EXE) && message.contains(CARGO_BIN_EXE),
            "unset error must name both variables: {message}",
        );
    }

    #[test]
    fn an_empty_nextest_value_falls_back_to_cargo() {
        let directory = tempfile::tempdir().expect("create tempdir");
        let cargo = placeholder(directory.path(), "cargo-bin");
        let resolved =
            resolve_example_binary(Some(OsString::new()), Some(cargo.clone().into_os_string()))
                .expect("resolve cargo binary");
        assert_eq!(resolved, cargo);
    }

    #[test]
    fn empty_values_are_reported_as_unset() {
        let error = resolve_example_binary(Some(OsString::new()), Some(OsString::new()))
            .expect_err("empty binary paths must fail");
        assert_eq!(error, ExampleBinaryError::Unset);
    }

    #[test]
    fn the_suite_builds_the_example_binary() {
        let path = example_binary().expect("resolve the suite-built example binary");
        assert!(
            path.is_file(),
            "the suite-built example binary is missing at {}",
            path.display(),
        );
    }
}
