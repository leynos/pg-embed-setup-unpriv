//! Every example in the user-facing documents is bound to a contract.
//!
//! Rust examples are compiled by `make test-doc`, through the
//! `documentation_doctests` module in `src/lib.rs`; this file checks that the
//! binding holds for every one of them. Dependency snippets are compared with
//! the manifest, shell and CI snippets with the names the crate really reads,
//! and anything in a language with no contract fails the suite, so a new
//! example cannot be published untested.

pub mod documentation_examples;

#[path = "documentation_examples/contract_tests.rs"]
mod contract_tests;
#[path = "documentation_examples/recipe_contracts.rs"]
mod recipe_contracts;

use std::collections::BTreeSet;

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Context, ContextCompat, Result, bail, ensure};
use documentation_examples::{DocumentedExample, documented_example, load_documented_examples};
use pgtestkit::PgEnvCfg;
use recipe_contracts::{
    assert_ci_example,
    assert_extension_environment,
    assert_worker_cargo_config,
    assert_worker_ci_step,
};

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
    ("guide-cli-read-password", "quick_start_password_guard"),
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

/// The export the guide gives for naming the worker in a shell.
const WORKER_EXPORT: &str = "export PG_EMBEDDED_WORKER=\"$HOME/.cargo/bin/pg_worker\"\n";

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

/// Parse attributes so spacing, arguments and string literals cannot change
/// whether the example needs a test harness.
#[derive(Default)]
struct TestAttributes {
    found: bool,
    conditional: bool,
}

impl<'ast> syn::visit::Visit<'ast> for TestAttributes {
    fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
        let path = attribute.path();
        self.conditional |= path.is_ident("cfg") || path.is_ident("cfg_attr");
        self.found |= path.segments.last().is_some_and(|segment| {
            let name = &segment.ident;
            name == "test" || name == "rstest" || name == "scenario"
        });
    }
}

fn has_test_attribute(example: &DocumentedExample) -> Result<bool> {
    use syn::visit::Visit;

    let file = syn::parse_file(&example.body)
        .with_context(|| format!("parse Rust items in '{}'", example.id))?;
    let mut attributes = TestAttributes::default();
    attributes.visit_file(&file);
    ensure!(
        !attributes.conditional,
        "{} must compile unconditionally without cfg or cfg_attr",
        example.id
    );
    Ok(attributes.found)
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
        matches!(
            example.info.as_str(),
            "rust" | "rust,no_run" | "rust,test_harness,no_run"
        ),
        "{} must compile: '{}'",
        example.id,
        example.info
    );
    // Without `test_harness`, rustc drops a `#[test]` item before checking
    // its body, so the example would pass without being compiled.
    ensure!(
        example.has_attribute("test_harness") == has_test_attribute(example)?,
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
    let Some(features) = entry.get("features") else {
        return Ok(());
    };
    let requested = features.as_array().context("features must be an array")?;
    for value in requested {
        let feature = value.as_str().context("a feature is a string")?;
        ensure!(
            declared.contains_key(feature),
            "{} enables the unknown feature '{feature}'",
            example.id
        );
    }
    Ok(())
}

/// The release the rename guide leads to. A published guide keeps its versions
/// when the manifest moves on.
const RENAME_MIGRATION_VERSION: &str = "0.9.0";

/// The release the format migration guide leads to.
const FORMAT_MIGRATION_VERSION: &str = "0.9.1";

/// The version a dependency snippet must state for `name`.
fn expected_version(example: &DocumentedExample, name: &str) -> Result<String> {
    let is_before = example.id.ends_with("-before");
    let manifest = manifest()?;
    match name {
        "pgtestkit"
            if matches!(
                example.id.as_str(),
                "migration-dependency-after" | "migration-format-features-before"
            ) =>
        {
            Ok(RENAME_MIGRATION_VERSION.to_owned())
        }
        "pgtestkit" if example.id == "migration-format-features-after" => {
            Ok(FORMAT_MIGRATION_VERSION.to_owned())
        }
        _ if name == PREDECESSOR_PACKAGE && is_before => Ok(PREDECESSOR_VERSION.to_owned()),
        _ if name == env!("CARGO_PKG_NAME") => Ok(env!("CARGO_PKG_VERSION").to_owned()),
        "ortho_config" if is_before => Ok(PREDECESSOR_ORTHO_CONFIG.to_owned()),
        "rstest-bdd" | "rstest-bdd-macros" => requirement(&manifest, "dev-dependencies", name),
        "ortho_config" | "rstest" => requirement(&manifest, "dependencies", name),
        _ => bail!("{} names the unexpected dependency {name}", example.id),
    }
}

fn assert_dependency_snippet(example: &DocumentedExample) -> Result<()> {
    let dependencies = snippet_dependencies(example)?;
    ensure!(!dependencies.is_empty(), "{} is empty", example.id);
    let required: &[&str] = match example.id.as_str() {
        "readme-dependencies" | "guide-first-test-dependencies" => {
            &[env!("CARGO_PKG_NAME"), "rstest"]
        }
        "migration-format-features-before" | "migration-format-features-after" => &["pgtestkit"],
        "guide-bdd-dependencies" => &["rstest-bdd", "rstest-bdd-macros"],
        _ => &[],
    };
    for &name in required {
        ensure!(
            dependencies.contains_key(name),
            "{} requires {name}",
            example.id
        );
    }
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
        "guide-worker-export" => WORKER_EXPORT.to_owned(),
        "guide-worker-sudo" => {
            format!("{WORKER_EXPORT}sudo --preserve-env=PG_EMBEDDED_WORKER ./run-tests\n")
        }
        "guide-extensions-environment" => return assert_extension_environment(example),
        _ => return assert_tested_elsewhere(example),
    };
    ensure!(
        example.body == expected,
        "{} drifted from {expected:?}: {:?}",
        example.id,
        example.body
    );
    Ok(())
}

fn assert_tested_elsewhere(example: &DocumentedExample) -> Result<()> {
    let id = example.id.as_str();
    let (_, binary) = SHELL_EXAMPLES_TESTED_ELSEWHERE
        .iter()
        .find(|(known, _)| *known == id)
        .with_context(|| format!("shell example '{id}' has no contract"))?;
    let source = repository_file(&format!("tests/{binary}.rs"))?;
    ensure!(
        source.contains(&format!("\"{id}\"")),
        "tests/{binary}.rs should exercise the example '{id}'"
    );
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
        "toml" if example.id == "guide-worker-cargo-config" => assert_worker_cargo_config(example),
        "toml" => assert_dependency_snippet(example),
        "sh" | "bash" => assert_shell_example(example),
        "gherkin" if example.id == "guide-bdd-feature" => {
            let feature = repository_file("tests/features/guide_cluster.feature")?;
            ensure!(
                example.body.lines().eq(feature.lines()),
                "the feature used by the scenario has drifted"
            );
            Ok(())
        }
        "yaml" if example.id == "guide-worker-ci-step" => assert_worker_ci_step(example),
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
