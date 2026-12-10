//! The v0.9.0 migration guide's selector examples and error texts are real.
//!
//! Each "Common errors and fixes" message in the guide is reproduced here by
//! running the setup binary against the configuration the guide describes,
//! and compared with the published text. An invalid configuration fails
//! before any bootstrap work, so no PostgreSQL download or cluster start is
//! attempted.
#![cfg(unix)]

pub mod documentation_examples;

use std::{path::Path, process::Command};

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Context, ContextCompat, Result, ensure};
use documentation_examples::documented_example;
use rstest::{fixture, rstest};
use tempfile::TempDir;

/// A working directory that holds a valid `.pg.toml` and nothing else.
#[fixture]
fn project() -> TempDir {
    let dir = TempDir::new().expect("create a project directory");
    let root =
        Dir::open_ambient_dir(dir.path(), ambient_authority()).expect("open the project directory");
    root.write(".pg.toml", "port = 5543\n")
        .expect("write a valid .pg.toml");
    dir
}

/// Run the setup binary in `project` with only the given `PG_*` variables.
fn setup_stderr(project: &Path, variables: &[(&str, &str)]) -> Result<String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pg_embedded_setup_unpriv"));
    command
        .current_dir(project)
        .env_clear()
        .env("HOME", project)
        .env("XDG_CONFIG_HOME", project)
        .env("XDG_CONFIG_DIRS", project)
        .env("NO_COLOR", "1");
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    for (name, value) in variables {
        command.env(name, value);
    }
    let output = command.output().context("run the setup binary")?;
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    ensure!(
        output.status.code() == Some(1),
        "an invalid configuration should exit with status 1, got {:?}: {stderr}",
        output.status
    );
    Ok(stderr)
}

/// The documented message, split around the paths the guide abbreviates.
///
/// The guide writes `/path/to/...` where a real run prints the caller's own
/// path, and elides the tail of a long `extends` chain. What surrounds those
/// placeholders is the contract.
fn documented_fragments(id: &str) -> Result<Vec<String>> {
    let example = documented_example(id)?;
    ensure!(
        example.language() == "text",
        "{id} should be a text example, got '{}'",
        example.info
    );
    let message = example.body.trim_end();
    let fragments: Vec<String> = message
        .split(' ')
        .filter(|word| !word.contains("/path/to/") && *word != "..." && *word != "->")
        .map(str::to_owned)
        .collect();
    ensure!(!fragments.is_empty(), "{id} should hold a message");
    Ok(fragments)
}

/// Assert that every documented word appears in `stderr`, in order.
fn assert_documented(id: &str, stderr: &str) -> Result<()> {
    let mut rest = stderr;
    for fragment in documented_fragments(id)? {
        let (_, after) = rest
            .split_once(fragment.as_str())
            .with_context(|| format!("{id}: '{fragment}' should appear, in order, in: {stderr}"))?;
        rest = after;
    }
    Ok(())
}

/// Read the single `NAME=value` assignment a shell example holds.
fn documented_assignment(id: &str) -> Result<(String, String)> {
    let example = documented_example(id)?;
    let (name, value) = example
        .body
        .trim()
        .split_once('=')
        .with_context(|| format!("{id} should hold one NAME=value assignment"))?;
    Ok((name.to_owned(), value.to_owned()))
}

/// The "before" selector names a missing file, which now fails the load even
/// though a valid `.pg.toml` is discoverable.
#[rstest]
fn a_broken_selector_no_longer_falls_back(project: TempDir) -> Result<()> {
    let (name, value) = documented_assignment("migration-broken-selector")?;
    ensure!(name == "PG_CONFIG_PATH", "unexpected variable {name}");
    let stderr = setup_stderr(project.path(), &[(name.as_str(), value.as_str())])?;
    ensure!(
        stderr.contains(value.as_str()),
        "the error should name the selected file {value}: {stderr}"
    );
    assert_documented("migration-error-missing-file", &stderr)
}

/// The "after" example unsets the selector, which returns the load to
/// automatic discovery: the error then comes from `.pg.toml` itself.
#[rstest]
fn unsetting_the_selector_restores_discovery(project: TempDir) -> Result<()> {
    let example = documented_example("migration-unset-selector")?;
    ensure!(
        example.body == "unset PG_CONFIG_PATH\n",
        "the example should unset the selector: {:?}",
        example.body
    );
    let root = Dir::open_ambient_dir(project.path(), ambient_authority())?;
    root.write(".pg.toml", "port = \"not-a-port\"\n")?;
    let stderr = setup_stderr(project.path(), &[])?;
    ensure!(
        stderr.contains("not-a-port"),
        "the discovered .pg.toml should be the file that fails: {stderr}"
    );
    Ok(())
}

#[rstest]
fn a_selected_directory_reports_the_documented_error(project: TempDir) -> Result<()> {
    let root = Dir::open_ambient_dir(project.path(), ambient_authority())?;
    root.create_dir("config-dir")?;
    let path = project.path().join("config-dir");
    let selected = path.to_str().context("a UTF-8 temporary path")?;
    let stderr = setup_stderr(project.path(), &[("PG_CONFIG_PATH", selected)])?;
    assert_documented("migration-error-directory", &stderr)
}

#[rstest]
fn a_malformed_selection_reports_the_documented_error(project: TempDir) -> Result<()> {
    let root = Dir::open_ambient_dir(project.path(), ambient_authority())?;
    root.write("selected.toml", "=\n")?;
    let path = project.path().join("selected.toml");
    let selected = path.to_str().context("a UTF-8 temporary path")?;
    let stderr = setup_stderr(project.path(), &[("PG_CONFIG_PATH", selected)])?;
    assert_documented("migration-error-malformed", &stderr)
}

/// The guide's own example, `PG_PORT` beside `PG_PORT__NESTED`, is rejected
/// with the documented message.
#[rstest]
fn a_scalar_object_overlap_reports_the_documented_error(project: TempDir) -> Result<()> {
    let stderr = setup_stderr(
        project.path(),
        &[("PG_PORT", "5432"), ("PG_PORT__NESTED", "1")],
    )?;
    ensure!(
        stderr.contains("Failed to merge CLI with configuration:"),
        "the report should begin as the guide says: {stderr}"
    );
    assert_documented("migration-error-environment-conflict", &stderr)
}

/// A chain of 65 files, counting `.pg.toml`, exceeds the documented bound.
#[rstest]
fn a_deep_extends_chain_reports_the_documented_error(project: TempDir) -> Result<()> {
    let root = Dir::open_ambient_dir(project.path(), ambient_authority())?;
    root.write(".pg.toml", "extends = \"chain-0.toml\"\n")?;
    for index in 0..64_u32 {
        let contents = if index == 63 {
            String::from("port = 5543\n")
        } else {
            format!("extends = \"chain-{}.toml\"\n", index + 1)
        };
        root.write(format!("chain-{index}.toml"), contents)?;
    }
    let stderr = setup_stderr(project.path(), &[])?;
    assert_documented("migration-error-extends-depth", &stderr)
}
