//! Every example in the user-facing documents is bound to a contract.
//!
//! Rust examples are compiled by `make test-doc`, through the
//! `documentation_doctests` module in `src/lib.rs`; this file checks that the
//! binding holds for every one of them. Dependency snippets are compared with
//! the manifest, shell and CI snippets with the names the crate really reads,
//! and anything in a language with no contract fails the suite, so a new
//! example cannot be published untested.

pub mod documentation_examples;

use std::collections::BTreeSet;

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Context, ContextCompat, Result, bail, ensure};
use documentation_examples::{DocumentedExample, documented_example, load_documented_examples};
use pg_embedded_setup_unpriv::PgEnvCfg;

/// The package name the previous release was published under.
///
/// Written in two halves so a mechanical rename of the current name leaves it
/// alone: the migration guide's "before" example must keep naming the 0.8.0
/// package whatever this crate is called.
const PREDECESSOR_PACKAGE: &str = concat!("pg-embed", "-setup-unpriv");
const PREDECESSOR_VERSION: &str = "0.8.0";
const PREDECESSOR_ORTHO_CONFIG: &str = "0.11.0";

/// Shell examples whose behaviour another test binary exercises.
const SHELL_EXAMPLES_TESTED_ELSEWHERE: &[(&str, &str)] = &[
    (
        "guide-cli-read-password",
        "quick_start_password_handoff_e2e",
    ),
    (
        "guide-cli-export-configuration",
        "quick_start_password_guard",
    ),
    (
        "migration-broken-selector",
        "documentation_migration_errors",
    ),
    ("migration-unset-selector", "documentation_migration_errors"),
];

/// `PG_*` variables read outside `PgEnvCfg`.
const AMBIENT_VARIABLES: &[&str] = &[
    "PG_CONFIG_PATH",
    "PG_EMBEDDED_WORKER",
    "PG_EMBED_DURABLE",
    "PG_EMBED_ORPHAN_WATCHER",
    "PG_SHUTDOWN_TIMEOUT_SECS",
    "PG_TEST_BACKEND",
];

fn repository_file(path: &str) -> Result<String> {
    Dir::open_ambient_dir(env!("CARGO_MANIFEST_DIR"), ambient_authority())
        .context("open the repository root")?
        .read_to_string(path)
        .with_context(|| format!("read {path}"))
}

fn manifest() -> Result<toml::Table> {
    repository_file("Cargo.toml")?
        .parse()
        .context("parse Cargo.toml")
}

/// The `PG_*` names the crate reads: one per `PgEnvCfg` field, plus the
/// ambient ones.
fn known_variables() -> Result<BTreeSet<String>> {
    let configuration = serde_json::to_value(PgEnvCfg::default()).context("serialize PgEnvCfg")?;
    let fields = configuration.as_object().context("PgEnvCfg is a map")?;
    ensure!(!fields.is_empty(), "PgEnvCfg should expose its fields");
    Ok(fields
        .keys()
        .map(|field| format!("PG_{}", field.to_uppercase()))
        .chain(AMBIENT_VARIABLES.iter().map(|name| (*name).to_owned()))
        .collect())
}

/// The names of the `PG_*` variables an example sets, exports or maps.
fn pg_variables(body: &str) -> BTreeSet<String> {
    body.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|word| word.starts_with("PG_"))
        .map(str::to_owned)
        .collect()
}

fn assert_known_variables(example: &DocumentedExample) -> Result<()> {
    let known = known_variables()?;
    for name in pg_variables(&example.body) {
        ensure!(
            known.contains(&name),
            "{} names {name}, which the crate does not read",
            example.id
        );
    }
    Ok(())
}

fn has_test_attribute(body: &str) -> bool {
    ["#[rstest]", "#[tokio::test]", "#[scenario(", "#[test]"]
        .iter()
        .any(|attribute| body.contains(attribute))
}

/// A Rust example is compiled only if its document is a doctest source and
/// its fence attributes let rustdoc see the whole body.
fn assert_rust_example_is_compiled(example: &DocumentedExample, library: &str) -> Result<()> {
    let inclusion = format!("#[doc = include_str!(\"../{}\")]", example.source);
    ensure!(
        library.contains(&inclusion),
        "{} is not compiled: src/lib.rs lacks {inclusion}",
        example.id
    );
    ensure!(
        !example.has_attribute("ignore") && !example.has_attribute("compile_fail"),
        "{} must compile: '{}'",
        example.id,
        example.info
    );
    // Without `test_harness`, rustc drops a `#[test]` item before checking
    // its body, so the example would pass without being compiled.
    ensure!(
        example.has_attribute("test_harness") == has_test_attribute(&example.body),
        "{} must use `test_harness` exactly when it declares a test: '{}'",
        example.id,
        example.info
    );
    Ok(())
}

fn requirement(table: &toml::Table, section: &str, name: &str) -> Result<String> {
    let entry = table
        .get(section)
        .and_then(toml::Value::as_table)
        .and_then(|dependencies| dependencies.get(name))
        .with_context(|| format!("Cargo.toml should declare {name} in [{section}]"))?;
    dependency_version(entry).with_context(|| format!("{name} should carry a version"))
}

fn dependency_version(entry: &toml::Value) -> Option<String> {
    entry
        .as_str()
        .or_else(|| entry.get("version").and_then(toml::Value::as_str))
        .map(str::to_owned)
}

/// The dependency entries of a snippet, with or without a section header.
fn snippet_dependencies(example: &DocumentedExample) -> Result<toml::Table> {
    let table: toml::Table = example
        .body
        .parse()
        .with_context(|| format!("{} should be valid TOML", example.id))?;
    let nested = ["dependencies", "dev-dependencies"]
        .iter()
        .find_map(|section| table.get(*section).and_then(toml::Value::as_table));
    Ok(nested.cloned().unwrap_or(table))
}

fn assert_features_exist(example: &DocumentedExample, entry: &toml::Value) -> Result<()> {
    let manifest = manifest()?;
    let declared = manifest
        .get("features")
        .and_then(toml::Value::as_table)
        .context("Cargo.toml should declare [features]")?;
    let requested = entry.get("features").and_then(toml::Value::as_array);
    for value in requested.into_iter().flatten() {
        let feature = value.as_str().context("a feature is a string")?;
        ensure!(
            declared.contains_key(feature),
            "{} enables the unknown feature '{feature}'",
            example.id
        );
    }
    Ok(())
}

/// The version a dependency snippet must state for `name`.
fn expected_version(example: &DocumentedExample, name: &str) -> Result<String> {
    let is_before = example.id.ends_with("-before");
    let manifest = manifest()?;
    match name {
        _ if name == PREDECESSOR_PACKAGE && is_before => Ok(PREDECESSOR_VERSION.to_owned()),
        _ if name == env!("CARGO_PKG_NAME") => Ok(env!("CARGO_PKG_VERSION").to_owned()),
        "ortho_config" if is_before => Ok(PREDECESSOR_ORTHO_CONFIG.to_owned()),
        "ortho_config" | "rstest" => requirement(&manifest, "dependencies", name),
        _ => bail!("{} names the unexpected dependency {name}", example.id),
    }
}

fn assert_dependency_snippet(example: &DocumentedExample) -> Result<()> {
    let dependencies = snippet_dependencies(example)?;
    ensure!(!dependencies.is_empty(), "{} is empty", example.id);
    for (name, entry) in &dependencies {
        let stated = dependency_version(entry)
            .with_context(|| format!("{}: {name} should carry a version", example.id))?;
        let expected = expected_version(example, name)?;
        ensure!(
            stated == expected,
            "{}: {name} is \"{stated}\", but the manifest says \"{expected}\"",
            example.id
        );
        assert_features_exist(example, entry)?;
    }
    Ok(())
}

fn assert_shell_example(example: &DocumentedExample) -> Result<()> {
    assert_known_variables(example)?;
    let package = env!("CARGO_PKG_NAME");
    let expected = match example.id.as_str() {
        "readme-run-tests" | "guide-first-test-run" => "cargo test\n".to_owned(),
        "guide-binstall" => format!("cargo binstall {package}\n"),
        "guide-platform-linker-build" => "RUSTFLAGS=\"\" cargo build --release\n".to_owned(),
        "guide-extensions-environment" => return assert_extension_environment(example),
        id => return assert_tested_elsewhere(id),
    };
    ensure!(
        example.body == expected,
        "{} drifted from {expected:?}: {:?}",
        example.id,
        example.body
    );
    Ok(())
}

fn assert_tested_elsewhere(id: &str) -> Result<()> {
    let (_, binary) = SHELL_EXAMPLES_TESTED_ELSEWHERE
        .iter()
        .find(|(known, _)| *known == id)
        .with_context(|| format!("shell example '{id}' has no contract"))?;
    let source = repository_file(&format!("tests/{binary}.rs"))?;
    ensure!(
        source.contains("users-guide.md") || source.contains(id),
        "tests/{binary}.rs should exercise the example '{id}'"
    );
    Ok(())
}

/// The extension example sets exactly the variables the hook requires.
fn assert_extension_environment(example: &DocumentedExample) -> Result<()> {
    let expected: BTreeSet<String> = [
        "PG_EXTENSIONS",
        "PG_EXTENSIONS_MANIFEST",
        "PG_EXTENSIONS_MANIFEST_SHA256",
        "PG_VERSION_REQ",
    ]
    .iter()
    .map(|name| (*name).to_owned())
    .collect();
    let stated = pg_variables(&example.body);
    ensure!(
        stated == expected,
        "{} should set {expected:?}, got {stated:?}",
        example.id
    );
    Ok(())
}

/// The CI example runs the real setup binary with variables the crate reads,
/// and gives both steps the same version and cache.
fn assert_ci_example(example: &DocumentedExample) -> Result<()> {
    assert_known_variables(example)?;
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pg_embedded_setup_unpriv"))
        .file_stem()
        .and_then(|stem| stem.to_str())
        .context("the setup binary has a UTF-8 name")?;
    ensure!(
        example.body.contains(&format!("run: {binary}\n")),
        "{} should run the setup binary `{binary}`",
        example.id
    );
    for shared in ["PG_VERSION_REQ:", "PG_BINARY_CACHE_DIR:"] {
        let values: BTreeSet<&str> = example
            .body
            .lines()
            .filter_map(|line| line.trim().strip_prefix(shared))
            .collect();
        ensure!(
            values.len() == 1 && example.body.matches(shared).count() == 2,
            "{}: both steps should give {shared} the same value",
            example.id
        );
    }
    Ok(())
}

/// Mermaid diagrams are rendered by `make nixie` in CI; here they must carry
/// the accessible title and description the style guide requires.
fn assert_diagram(example: &DocumentedExample) -> Result<()> {
    for required in ["accTitle:", "accDescr:"] {
        ensure!(
            example.body.contains(required),
            "{} should declare {required}",
            example.id
        );
    }
    Ok(())
}

/// Error texts are reproduced by `documentation_migration_errors`.
fn assert_error_text(example: &DocumentedExample) -> Result<()> {
    let tests = repository_file("tests/documentation_migration_errors.rs")?;
    ensure!(
        tests.contains(&format!("\"{}\"", example.id)),
        "tests/documentation_migration_errors.rs should reproduce '{}'",
        example.id
    );
    Ok(())
}

fn assert_contract(example: &DocumentedExample, library: &str) -> Result<()> {
    match example.language() {
        "rust" => assert_rust_example_is_compiled(example, library),
        "toml" => assert_dependency_snippet(example),
        "sh" | "bash" => assert_shell_example(example),
        "yaml" => assert_ci_example(example),
        "mermaid" => assert_diagram(example),
        "text" => assert_error_text(example),
        language => bail!("{}: no contract covers '{language}' examples", example.id),
    }
}

#[test]
fn every_documented_example_meets_its_contract() -> Result<()> {
    let library = repository_file("src/lib.rs")?;
    let examples = load_documented_examples()?;
    ensure!(
        examples.len() >= 40,
        "found only {} examples",
        examples.len()
    );
    for example in &examples {
        assert_contract(example, &library)?;
    }
    Ok(())
}

/// The doctest module compiles the same documents the loader reads, under a
/// gate that `make test-doc` satisfies.
#[test]
fn doctests_cover_every_loaded_document() -> Result<()> {
    let library = repository_file("src/lib.rs")?;
    for document in documentation_examples::DOCUMENTS {
        ensure!(
            library.contains(&format!("include_str!(\"../{document}\")")),
            "src/lib.rs should compile the examples in {document}"
        );
    }
    let makefile = repository_file("Makefile")?;
    ensure!(
        makefile.contains("test --doc --all-features"),
        "`make test-doc` must enable every feature, or the gated doctests vanish"
    );
    Ok(())
}

/// The README and the guide teach the same first test.
#[test]
fn the_first_test_is_the_same_in_the_readme_and_the_guide() -> Result<()> {
    let readme = documented_example("readme-basic-usage")?;
    let guide = documented_example("guide-first-test")?;
    let without_comments = |body: &str| -> String {
        body.lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    ensure!(
        without_comments(&readme.body) == without_comments(&guide.body),
        "the README and users' guide first tests have drifted apart"
    );
    let readme_dependencies = documented_example("readme-dependencies")?;
    let guide_dependencies = documented_example("guide-first-test-dependencies")?;
    ensure!(
        readme_dependencies.body == guide_dependencies.body,
        "the README and users' guide dependency snippets have drifted apart"
    );
    Ok(())
}
