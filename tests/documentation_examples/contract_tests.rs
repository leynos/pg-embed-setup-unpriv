//! Negative controls for contracts that operate on the published snippets.

use color_eyre::eyre::{ContextCompat, Result, ensure};
use rstest::rstest;

use super::{
    assert_ci_example,
    assert_dependency_snippet,
    assert_extension_environment,
    assert_rust_example_is_compiled,
    documented_example,
    repository_file,
};

#[rstest]
#[case("rust,ignore")]
#[case("rust,ignore-x86_64")]
#[case("rust,compile_fail")]
#[case("rust,ignore (requires external resources)")]
#[case("rust,compile_fail (illustrative)")]
#[case("rust,no_run ignore")]
#[case("rust,no_run compile_fail")]
#[case("rust ignore")]
#[case("rust compile_fail")]
fn a_skipped_example_is_rejected(#[case] info: &str) -> Result<()> {
    let mut example = documented_example("guide-metrics-recorder")?;
    let library = repository_file("src/lib.rs")?;
    example.info = "rust,no_run".to_owned();
    assert_rust_example_is_compiled(&example, &library)?;
    example.info = info.to_owned();
    ensure!(
        assert_rust_example_is_compiled(&example, &library).is_err(),
        "accepted {info}"
    );
    Ok(())
}

#[rstest]
#[case("readme-dependencies", "rstest")]
#[case("readme-dependencies", env!("CARGO_PKG_NAME"))]
#[case("guide-first-test-dependencies", "rstest")]
#[case("guide-first-test-dependencies", env!("CARGO_PKG_NAME"))]
fn a_missing_first_test_dependency_is_rejected(#[case] id: &str, #[case] name: &str) -> Result<()> {
    let mut example = documented_example(id)?;
    example.body = example
        .body
        .lines()
        .filter(|line| !line.starts_with(name))
        .collect::<Vec<_>>()
        .join("\n");
    ensure!(
        assert_dependency_snippet(&example).is_err(),
        "accepted malformed dependencies"
    );
    Ok(())
}

#[test]
fn a_single_feature_still_requires_an_array() -> Result<()> {
    let mut example = documented_example("readme-dependencies")?;
    example.body = format!(
        "{} = {{ version = \"{}\", features = \"async-api\" }}\nrstest = \"{}\"",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        super::requirement(&super::manifest()?, "dependencies", "rstest")?
    );
    ensure!(
        assert_dependency_snippet(&example).is_err(),
        "accepted malformed dependencies"
    );
    Ok(())
}

#[rstest]
#[case("# export ")]
#[case("")]
fn mere_mentions_do_not_export_variables(#[case] replacement: &str) -> Result<()> {
    let mut example = documented_example("guide-extensions-environment")?;
    example.body = example.body.replacen("export ", replacement, 1);
    ensure!(
        assert_extension_environment(&example).is_err(),
        "accepted missing export"
    );
    Ok(())
}

#[rstest]
#[case("PG_BINARY_CACHE_DIR")]
#[case("PG_VERSION_REQ")]
fn each_ci_step_needs_one_setting(#[case] key: &str) -> Result<()> {
    let mut example = documented_example("guide-ci-cache-warm")?;
    let line = example
        .body
        .lines()
        .find(|line| line.trim_start().starts_with(key))
        .context("documented setting")?
        .to_owned();
    for replacement in [
        String::new(),
        format!("{line}\n{line}"),
        format!("{line}-different"),
    ] {
        let mut changed = example.clone();
        changed.body = changed.body.replacen(&line, &replacement, 1);
        ensure!(
            assert_ci_example(&changed).is_err(),
            "accepted {replacement:?}"
        );
    }
    example.body =
        example
            .body
            .replace(&line, "")
            .replacen("  env:", &format!("  env:\n{line}\n{line}"), 1);
    ensure!(
        assert_ci_example(&example).is_err(),
        "accepted both settings in one step"
    );
    Ok(())
}

#[rstest]
#[case::unix("\n")]
#[case::windows("\r\n")]
fn feature_contract_ignores_line_endings_but_checks_steps(#[case] ending: &str) -> Result<()> {
    let mut example = documented_example("guide-bdd-feature")?;
    let lines = example.body.lines().collect::<Vec<_>>();
    example.body = format!("{}{ending}", lines.join(ending));
    super::assert_contract(&example, "")?;
    example.body.push_str("    Then an unexpected step runs\n");
    ensure!(
        super::assert_contract(&example, "").is_err(),
        "accepted a changed scenario"
    );
    Ok(())
}

#[rstest]
#[case(r#"#[tokio::test(flavor = "current_thread")]"#)]
#[case("# [ tokio :: test ]")]
#[case("#[ rstest ]")]
#[case("#[scenario (path = \"example.feature\")]")]
#[case("# [ test ]")]
fn configured_tests_need_a_harness(#[case] attribute: &str) -> Result<()> {
    let mut example = documented_example("guide-metrics-recorder")?;
    let library = repository_file("src/lib.rs")?;
    example.info = "rust,no_run".to_owned();
    example.body = format!("{attribute}\nasync fn broken() {{ missing_function(); }}");
    ensure!(
        assert_rust_example_is_compiled(&example, &library).is_err(),
        "accepted a test without a harness: {attribute}"
    );
    example.info = "rust,test_harness,no_run".to_owned();
    assert_rust_example_is_compiled(&example, &library)
}

#[test]
fn attribute_text_in_a_string_is_not_a_test() -> Result<()> {
    let mut example = documented_example("guide-metrics-recorder")?;
    example.info = "rust,no_run".to_owned();
    example.body = "fn main() { println!(\"#[test]\"); }".to_owned();
    assert_rust_example_is_compiled(&example, &repository_file("src/lib.rs")?)
}

#[rstest]
#[case("#[cfg_attr(all(), test)]", "rust,no_run")]
#[case("#[cfg_attr(all(), cfg_attr(all(), test))]", "rust,no_run")]
#[case("#[cfg(any())]", "rust,no_run")]
#[case("#![cfg(any())]\n#[test]", "rust,test_harness,no_run")]
#[case("#[cfg_attr(all(), ignore)]\n#[test]", "rust,test_harness,no_run")]
fn conditional_compilation_cannot_hide_examples(
    #[case] attributes: &str,
    #[case] info: &str,
) -> Result<()> {
    let mut example = documented_example("guide-metrics-recorder")?;
    example.info = info.to_owned();
    example.body = format!("{attributes}\nfn example() {{ missing_function(); }}");
    ensure!(
        assert_rust_example_is_compiled(&example, &repository_file("src/lib.rs")?).is_err(),
        "accepted conditional example: {attributes}"
    );
    Ok(())
}

/// The migration opts in to JSON5 and no longer offers a YAML parser.
#[test]
fn migration_enables_only_the_json5_parser() -> Result<()> {
    let example = documented_example("migration-format-features-after")?;
    let dependencies = super::snippet_dependencies(&example)?;
    let features = dependencies
        .get("pgtestkit")
        .and_then(|entry| entry.get("features"))
        .and_then(toml::Value::as_array)
        .context("the migration must opt in to the JSON5 parser")?;
    let names: Vec<_> = features.iter().filter_map(toml::Value::as_str).collect();
    ensure!(
        names == ["json5"],
        "the migration must enable json5 alone, got {names:?}"
    );
    Ok(())
}
