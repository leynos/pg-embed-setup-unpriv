//! Tests for runtime test-binary resolution.

use std::{collections::HashMap, ffi::OsString};

use rstest::rstest;

use super::{is_nextest_with, resolve_with};

/// Builds an environment lookup from string pairs.
fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let values: HashMap<String, OsString> = pairs
        .iter()
        .map(|&(key, value)| (key.to_owned(), OsString::from(value)))
        .collect();
    move |key| values.get(key).cloned()
}

#[rstest]
#[case::nextest_marker("1", true)]
#[case::absent("", false)]
fn nextest_detection_requires_a_non_empty_marker(#[case] marker: &str, #[case] expected: bool) {
    let pairs = [("NEXTEST", marker)];
    let env = lookup(&pairs);
    assert_eq!(is_nextest_with(&env), expected);
}

/// One resolution scenario: environment pairs, compile-time path and winner.
#[derive(Clone, Copy)]
struct Case {
    env: &'static [(&'static str, &'static str)],
    compile: Option<&'static str>,
    expected: Option<&'static str>,
}

#[rstest]
#[case::nextest_path_wins(Case {
    env: &[
        ("NEXTEST", "1"),
        ("NEXTEST_BIN_EXE_pgtestkit", "/extracted/pgtestkit"),
        ("CARGO_BIN_EXE_pgtestkit", "/build/pgtestkit"),
    ],
    compile: Some("/compile/pgtestkit"),
    expected: Some("/extracted/pgtestkit"),
})]
#[case::nextest_prevents_stale_compile_fallback(Case {
    env: &[("NEXTEST", "1")],
    compile: Some("/compile/pgtestkit"),
    expected: None,
})]
#[case::nextest_does_not_use_cargo_runtime_path(Case {
    env: &[
        ("NEXTEST", "1"),
        ("CARGO_BIN_EXE_pgtestkit", "/build/pgtestkit"),
    ],
    compile: Some("/compile/pgtestkit"),
    expected: None,
})]
#[case::cargo_runtime_path_wins(Case {
    env: &[("CARGO_BIN_EXE_pgtestkit", "/runtime/pgtestkit")],
    compile: Some("/compile/pgtestkit"),
    expected: Some("/runtime/pgtestkit"),
})]
#[case::compile_time_fallback(Case {
    env: &[],
    compile: Some("/compile/pgtestkit"),
    expected: Some("/compile/pgtestkit"),
})]
#[case::optional_binary_absent(Case {
    env: &[("NEXTEST", "1")],
    compile: None,
    expected: None,
})]
fn resolution_prefers_runtime_paths(#[case] case: Case) {
    let env = lookup(case.env);
    let resolved = resolve_with("pgtestkit", case.compile, &env);
    assert_eq!(resolved, case.expected.map(OsString::from));
}

#[test]
fn an_empty_nextest_value_is_treated_as_unset() {
    let env = lookup(&[
        ("NEXTEST", "1"),
        ("NEXTEST_BIN_EXE_pgtestkit", ""),
        ("CARGO_BIN_EXE_pgtestkit", "/cargo/pgtestkit"),
    ]);
    assert_eq!(resolve_with("pgtestkit", None, &env), None);
}

#[test]
fn an_invalid_nextest_path_is_returned_for_the_caller_to_validate() {
    let env = lookup(&[
        ("NEXTEST", "1"),
        ("NEXTEST_BIN_EXE_pgtestkit", "/missing/pgtestkit"),
    ]);
    assert_eq!(
        resolve_with("pgtestkit", Some("/compile/pgtestkit"), &env),
        Some(OsString::from("/missing/pgtestkit"))
    );
}
