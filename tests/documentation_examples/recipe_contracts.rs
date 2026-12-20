//! Validate the extension exports and cache warm-up steps as documented.

use std::collections::BTreeSet;

use color_eyre::eyre::{Context, ContextCompat, Result, ensure};
use pgtestkit::test_support::resolve_test_binary;

use super::{DocumentedExample, assert_known_variables};

/// The extension example sets exactly the variables the hook requires.
pub(super) fn assert_extension_environment(example: &DocumentedExample) -> Result<()> {
    let expected: BTreeSet<String> = [
        "PG_EXTENSIONS",
        "PG_EXTENSIONS_MANIFEST",
        "PG_EXTENSIONS_MANIFEST_SHA256",
        "PG_VERSION_REQ",
    ]
    .iter()
    .map(|name| (*name).to_owned())
    .collect();
    let mut stated = BTreeSet::new();
    for line in example
        .body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let (key, value) = line
            .strip_prefix("export ")
            .and_then(|assignment| assignment.split_once('='))
            .context("expected an exported assignment")?;
        let literal = value
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
            .context("expected a quoted export value")?;
        ensure!(
            !literal.is_empty() && !literal.contains(['"', '$', '`', '\\']),
            "expected a non-empty literal for {key}"
        );
        ensure!(stated.insert(key.to_owned()), "duplicate export {key}");
    }
    ensure!(
        stated == expected,
        "{} should set {expected:?}, got {stated:?}",
        example.id
    );
    Ok(())
}

/// Required fields are deserialized by name so missing and duplicate keys fail.
#[derive(serde::Deserialize)]
struct CacheStep {
    run: String,
    env: CacheSettings,
}

#[derive(serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct CacheSettings {
    pg_version_req: String,
    pg_binary_cache_dir: String,
}

/// The CI example warms the cache used by the following test step.
pub(super) fn assert_ci_example(example: &DocumentedExample) -> Result<()> {
    assert_known_variables(example)?;
    let binary_path = resolve_test_binary("pgtestkit", Some(env!("CARGO_BIN_EXE_pgtestkit")))
        .context("resolve pgtestkit binary")?;
    let binary = std::path::Path::new(&binary_path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .context("the setup binary has a UTF-8 name")?;
    let [warm, test]: [CacheStep; 2] = ortho_config::serde_saphyr::from_str(&example.body)
        .context("expected setup and test steps with explicit cache and version settings")?;
    ensure!(
        warm.run == binary && test.run == "cargo nextest run",
        "{} should run {binary} before nextest",
        example.id
    );
    ensure!(
        warm.env == test.env
            && !warm.env.pg_version_req.trim().is_empty()
            && !warm.env.pg_binary_cache_dir.trim().is_empty(),
        "{} requires identical, non-empty version and cache settings",
        example.id
    );
    Ok(())
}
