//! Resolves the `root_playbook_cluster` example binary for the e2e test.
//!
//! `cargo nextest run --all-targets` runs tests but does not build examples, so
//! a test run alone leaves no example binary. When one already exists beside
//! the test executable, the ancestor search finds it. Otherwise the fallback
//! builds the example and returns the exact path Cargo reports, so a
//! release-profile test still finds the debug binary the fallback produced.

use std::{
    path::PathBuf,
    process::{Command, Stdio},
};

/// The example this test drives.
const EXAMPLE: &str = "root_playbook_cluster";

/// Returns the example binary, building it when nextest did not.
pub(crate) fn example_binary() -> PathBuf {
    if let Some(binary) = find_example_binary() {
        return binary;
    }
    build_example()
}

/// Finds the example binary in an ancestor's `examples` directory.
fn find_example_binary() -> Option<PathBuf> {
    let executable = std::env::current_exe().expect("current test executable");
    executable.ancestors().find_map(|ancestor| {
        let candidate = ancestor.join("examples").join(EXAMPLE);
        candidate.is_file().then_some(candidate)
    })
}

/// Builds the example and returns the executable path Cargo reports.
fn build_example() -> PathBuf {
    let output = Command::new(env!("CARGO"))
        .args(["build", "--example", EXAMPLE, "--message-format=json"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stderr(Stdio::inherit())
        .output()
        .expect("run cargo build --example root_playbook_cluster");
    assert!(
        output.status.success(),
        "cargo build --example root_playbook_cluster failed ({:?})",
        output.status,
    );
    example_executable(&String::from_utf8_lossy(&output.stdout))
        .expect("cargo reported the example executable")
}

/// Returns the `root_playbook_cluster` executable from Cargo's JSON messages.
fn example_executable(messages: &str) -> Option<PathBuf> {
    messages.lines().find_map(|line| {
        let message: serde_json::Value = serde_json::from_str(line).ok()?;
        if !is_example_artifact(&message) {
            return None;
        }
        message
            .get("executable")
            .and_then(serde_json::Value::as_str)
            .map(PathBuf::from)
    })
}

/// Returns whether `message` is the compiled `root_playbook_cluster` example.
fn is_example_artifact(message: &serde_json::Value) -> bool {
    let Some(target) = message.get("target") else {
        return false;
    };
    message.get("reason").and_then(serde_json::Value::as_str) == Some("compiler-artifact")
        && target.get("name").and_then(serde_json::Value::as_str) == Some(EXAMPLE)
        && target.get("kind").is_some_and(is_example_kind)
}

/// Returns whether a target `kind` list marks the artifact as an example.
fn is_example_kind(kinds: &serde_json::Value) -> bool {
    kinds
        .as_array()
        .is_some_and(|items| items.iter().any(|kind| kind == "example"))
}
