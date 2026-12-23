//! The v0.9.0 migration guide's selector examples and error texts are real.
//!
//! Each "Common errors and fixes" message in the guide is reproduced here by
//! running the setup binary against the configuration the guide describes,
//! and compared with the published text. An invalid configuration fails
//! before any bootstrap work, so no PostgreSQL download or cluster start is
//! attempted.
#![cfg(unix)]

pub mod documentation_examples;

use std::{path::Path, process::Command, sync::Arc};

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Context, ContextCompat, Result, ensure};
use documentation_examples::documented_example;
use ortho_config::{MapEnv, OrthoConfig};
use pgtestkit::{PgEnvCfg, test_support::resolve_test_binary};
use rstest::{fixture, rstest};
use tempfile::TempDir;

/// A working directory that holds a valid `.pg.toml` and nothing else.
#[fixture]
fn project() -> TempDir {
    // The loader prints canonical paths in the chain, including on macOS
    // where the temporary directory can be reached through a symlink.
    let parent = std::env::temp_dir()
        .canonicalize()
        .expect("resolve the temporary directory");
    let dir = TempDir::new_in(parent).expect("create a project directory");
    let root =
        Dir::open_ambient_dir(dir.path(), ambient_authority()).expect("open the project directory");
    root.write(".pg.toml", "port = 5543\n")
        .expect("write a valid .pg.toml");
    dir
}

/// Run the setup binary in `project` with only the given `PG_*` variables.
fn setup_stderr(project: &Path, variables: &[(&str, &str)]) -> Result<String> {
    let binary = resolve_test_binary("pgtestkit", Some(env!("CARGO_BIN_EXE_pgtestkit")))
        .context("resolve pgtestkit binary")?;
    let mut command = Command::new(binary);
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

/// Expand only the path and chain placeholders used by the guide.
fn assert_documented(id: &str, stderr: &str, project: &Path) -> Result<()> {
    let example = documented_example(id)?;
    ensure!(
        example.language() == "text",
        "{id} should hold a diagnostic"
    );
    let directory = project.to_str().context("a UTF-8 project path")?;
    let message = example
        .body
        .trim_end()
        .replace("/path/to/parent.toml", &format!("{directory}/chain-0.toml"))
        .replace("/path/to/", &format!("{directory}/"));
    let expected = message.strip_suffix("...").unwrap_or(&message);
    ensure!(!expected.is_empty(), "{id} should hold a message");
    ensure!(
        stderr.contains(expected),
        "{id}: expected {expected:?} in {stderr}"
    );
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
    let (name, documented_path) = documented_assignment("migration-broken-selector")?;
    ensure!(name == "PG_CONFIG_PATH", "unexpected variable {name}");
    ensure!(
        documented_path == "/missing/app.toml",
        "unexpected example path {documented_path}"
    );
    let missing = project.path().join("selected.toml");
    let value = missing.to_str().context("a UTF-8 temporary path")?;
    let stderr = setup_stderr(project.path(), &[(name.as_str(), value)])?;
    ensure!(
        stderr.contains(value),
        "the error should name the selected file {value}: {stderr}"
    );
    assert_documented("migration-error-missing-file", &stderr, project.path())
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
    assert_documented("migration-error-directory", &stderr, project.path())
}

#[rstest]
fn a_malformed_selection_reports_the_documented_error(project: TempDir) -> Result<()> {
    let root = Dir::open_ambient_dir(project.path(), ambient_authority())?;
    root.write("selected.toml", "=\n")?;
    let path = project.path().join("selected.toml");
    let selected = path.to_str().context("a UTF-8 temporary path")?;
    let stderr = setup_stderr(project.path(), &[("PG_CONFIG_PATH", selected)])?;
    assert_documented("migration-error-malformed", &stderr, project.path())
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
    assert_documented(
        "migration-error-environment-conflict",
        &stderr,
        project.path(),
    )
}

/// The entry file counts towards the limit, alongside all its parents.
fn write_chain(project: &Path, parents: u32) -> Result<()> {
    let root = Dir::open_ambient_dir(project, ambient_authority())?;
    root.write(".pg.toml", "extends = \"chain-0.toml\"\n")?;
    for index in 0..parents {
        let contents = if index + 1 == parents {
            String::from("port = 5543\n")
        } else {
            format!("extends = \"chain-{}.toml\"\n", index + 1)
        };
        root.write(format!("chain-{index}.toml"), contents)?;
    }
    Ok(())
}

#[rstest]
fn sixty_four_files_load_the_inherited_port(project: TempDir) -> Result<()> {
    write_chain(project.path(), 63)?;
    let env = MapEnv::new()
        .with_current_dir(project.path())
        .with_var("PG_CONFIG_PATH", project.path().join(".pg.toml"));
    let cfg = PgEnvCfg::load_from_iter_with_env(["pgtestkit"], Arc::new(env))
        .map_err(|error| color_eyre::eyre::eyre!("64 files should load: {error:?}"))?;
    ensure!(
        cfg.port == Some(5543),
        "expected the port from the last parent"
    );
    Ok(())
}

#[rstest]
fn a_deep_extends_chain_reports_the_documented_error(project: TempDir) -> Result<()> {
    write_chain(project.path(), 64)?;
    let stderr = setup_stderr(project.path(), &[])?;
    assert_documented("migration-error-extends-depth", &stderr, project.path())
}
