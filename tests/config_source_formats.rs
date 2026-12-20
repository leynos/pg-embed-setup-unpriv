//! A supplied configuration file that cannot be used is never defaulted away.
//!
//! `PgEnvCfg::load_with_env` returns the default configuration only when no
//! source supplied a field (#317, #366). A file the user supplied but that
//! cannot be read as configuration is a different case: the load must fail, and
//! the error must name the file, so a typo cannot silently hand the caller the
//! defaults.
//!
//! The existing coverage pinned malformed TOML and the zero-source default but
//! not the other formats `ortho_config` 0.12 can parse (#507). These tests
//! supply JSON5 and YAML through automatic discovery, which reads format
//! variants of `config.toml` beneath the application directory, and through the
//! required `PG_CONFIG_PATH` selector. Every unusable document is paired with a
//! valid one at the same location, so a rejection cannot pass merely because
//! discovery never reached the file.
//!
//! JSON5 and YAML are opt-in through this crate's `json5` and `yaml` features
//! (#531). The enabled-format tests run in the `--all-features` lane; the
//! disabled-format tests run in the existing `--no-default-features` lane and
//! assert that a format whose feature is off is neither discovered nor loaded
//! through an explicit selector.

use std::sync::Arc;

use color_eyre::eyre::{Result, ensure, eyre};
use pgtestkit::PgEnvCfg;
use rstest::rstest;
use tempfile::TempDir;

#[path = "support/ortho_env.rs"]
mod ortho_env;

use ortho_env::{empty, isolated_environment, write_config, write_pg_toml};

/// A supported configuration format and the file discovery looks for.
#[derive(Clone, Copy, Debug)]
enum SuppliedFormat {
    /// A JSON5 document, parsed by the `json5` feature.
    Json5,
    /// A YAML document, parsed by the `yaml` feature.
    Yaml,
}

impl SuppliedFormat {
    /// The candidate path automatic discovery reads beneath the `pg/` directory.
    ///
    /// `ortho_config` 0.12 adds one candidate per enabled format extension
    /// beside the canonical `config.toml`, so either name supplies the same
    /// configuration a TOML file would.
    #[cfg(any(feature = "json5", feature = "yaml"))]
    const fn candidate_path(self) -> &'static str {
        match self {
            Self::Json5 => "pg/config.json5",
            Self::Yaml => "pg/config.yaml",
        }
    }

    /// The file extension the parser dispatches on.
    #[cfg(any(feature = "json5", feature = "yaml"))]
    const fn extension(self) -> &'static str {
        match self {
            Self::Json5 => "json5",
            Self::Yaml => "yaml",
        }
    }

    /// The file name an error must name for this format.
    ///
    /// Only the final component is compared: the loader reports the
    /// canonicalised path, whose directory spelling a Windows runner may
    /// expand into its 8.3 short form.
    #[cfg(any(feature = "json5", feature = "yaml"))]
    fn file_name(self) -> String { format!("config.{}", self.extension()) }

    /// A document in this format that loads a distinct port.
    fn valid_document(self, port: u16) -> String {
        match self {
            Self::Json5 => format!("{{ port: {port} }}"),
            Self::Yaml => format!("port: {port}\n"),
        }
    }

    /// The name of the feature that enables this format's parser.
    #[cfg(any(not(feature = "json5"), not(feature = "yaml")))]
    const fn feature_name(self) -> &'static str {
        match self {
            Self::Json5 => "json5",
            Self::Yaml => "yaml",
        }
    }
}

/// A supplied document that carries no usable configuration.
#[cfg(any(feature = "json5", feature = "yaml"))]
#[derive(Clone, Copy, Debug)]
enum UnusableDocument {
    /// Text the format's parser rejects.
    Malformed,
    /// An explicit top-level `null`: the file is present and parses, but the
    /// document is not a configuration map, so it supplies no fields.
    Null,
}

#[cfg(any(feature = "json5", feature = "yaml"))]
impl UnusableDocument {
    /// The contents of this document in `format`.
    const fn contents(self, format: SuppliedFormat) -> &'static str {
        match (self, format) {
            (Self::Null, _) => "null\n",
            // An object whose brace is never closed, and a flow sequence that
            // is never closed.
            (Self::Malformed, SuppliedFormat::Json5) => "{ port: 5543\n",
            (Self::Malformed, SuppliedFormat::Yaml) => "port: [5543\n",
        }
    }
}

/// Load configuration through the isolated injected environment.
fn load(empty: &TempDir) -> std::result::Result<PgEnvCfg, String> {
    PgEnvCfg::load_with_env(Arc::new(isolated_environment(empty.path())))
        .map_err(|err| format!("{err:?}"))
}

/// Assert that loading `empty` fails and the error names `file_name`.
#[cfg(any(feature = "json5", feature = "yaml"))]
fn assert_rejected(empty: &TempDir, file_name: &str) -> Result<()> {
    match load(empty) {
        Ok(cfg) => Err(eyre!(
            "the supplied {file_name} was defaulted to {cfg:?} instead of failing"
        )),
        Err(report) => {
            ensure!(
                report.contains(file_name),
                "the error should name the supplied {file_name}: {report}"
            );
            Ok(())
        }
    }
}

/// A malformed document is an error, not the default configuration.
///
/// The valid-loading test below reaches the same candidate path, so a
/// rejection here proves the file was read and refused rather than missed.
#[rstest]
#[cfg_attr(feature = "json5", case::json5(SuppliedFormat::Json5))]
#[cfg_attr(feature = "yaml", case::yaml(SuppliedFormat::Yaml))]
#[cfg(any(feature = "json5", feature = "yaml"))]
fn malformed_supplied_document_fails(empty: TempDir, #[case] format: SuppliedFormat) -> Result<()> {
    let contents = UnusableDocument::Malformed.contents(format);
    write_config(&empty, format.candidate_path(), contents)?;
    assert_rejected(&empty, &format.file_name())
}

/// An explicit top-level `null` is a supplied source, not an absent one.
///
/// The first half proves the isolated environment really is empty, so the
/// second half cannot pass because an unrelated file failed to load. A `null`
/// document carries no fields, which is what makes it indistinguishable from an
/// absent source unless the loader reports it.
#[rstest]
#[cfg_attr(feature = "json5", case::json5(SuppliedFormat::Json5))]
#[cfg_attr(feature = "yaml", case::yaml(SuppliedFormat::Yaml))]
#[cfg(any(feature = "json5", feature = "yaml"))]
fn explicit_null_is_not_an_absent_source(
    empty: TempDir,
    #[case] format: SuppliedFormat,
) -> Result<()> {
    let absent = load(&empty)
        .map_err(|report| eyre!("an empty environment should load the defaults, got: {report}"))?;
    ensure!(
        absent == PgEnvCfg::default(),
        "an empty environment should load the defaults, got {absent:?}"
    );
    let contents = UnusableDocument::Null.contents(format);
    write_config(&empty, format.candidate_path(), contents)?;
    assert_rejected(&empty, &format.file_name())
}

/// The same candidate paths load when the supplied document is valid.
///
/// A port that only the supplied file names distinguishes a real load from the
/// defaults, which leave `port` unset.
#[rstest]
#[cfg_attr(feature = "json5", case::json5(SuppliedFormat::Json5, 5546))]
#[cfg_attr(feature = "yaml", case::yaml(SuppliedFormat::Yaml, 5547))]
#[cfg(any(feature = "json5", feature = "yaml"))]
fn valid_supplied_document_loads(
    empty: TempDir,
    #[case] format: SuppliedFormat,
    #[case] expected_port: u16,
) -> Result<()> {
    let contents = format.valid_document(expected_port);
    write_config(&empty, format.candidate_path(), &contents)?;
    let cfg = load(&empty).map_err(|report| eyre!("a valid document failed: {report}"))?;
    ensure!(
        cfg.port == Some(expected_port),
        "expected the supplied port {expected_port}, got {:?}",
        cfg.port
    );
    Ok(())
}

/// An explicitly selected document that cannot be used fails the load.
///
/// The selector is a required source, so its failure must be reported even
/// though a valid `.pg.toml` would otherwise supply the configuration. This is
/// the case where defaulting is most tempting and least defensible: the user
/// pointed at the file.
#[rstest]
#[cfg_attr(
    feature = "json5",
    case::json5_malformed(SuppliedFormat::Json5, UnusableDocument::Malformed)
)]
#[cfg_attr(
    feature = "json5",
    case::json5_null(SuppliedFormat::Json5, UnusableDocument::Null)
)]
#[cfg_attr(
    feature = "yaml",
    case::yaml_malformed(SuppliedFormat::Yaml, UnusableDocument::Malformed)
)]
#[cfg_attr(
    feature = "yaml",
    case::yaml_null(SuppliedFormat::Yaml, UnusableDocument::Null)
)]
#[cfg(any(feature = "json5", feature = "yaml"))]
fn explicit_selector_rejects_an_unusable_document(
    empty: TempDir,
    #[case] format: SuppliedFormat,
    #[case] document: UnusableDocument,
) -> Result<()> {
    write_pg_toml(&empty, "port = 5543\n")?;
    let name = format!("selected.{}", format.extension());
    let contents = document.contents(format);
    write_config(&empty, &name, contents)?;
    let selector = empty.path().join(&name);
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    match PgEnvCfg::load_with_env(Arc::new(env)).map_err(|err| format!("{err:?}")) {
        Ok(cfg) => Err(eyre!(
            "the explicitly selected {name} was defaulted to {cfg:?} instead of failing"
        )),
        Err(report) => {
            ensure!(
                report.contains(&name),
                "the error should name the selected {name}: {report}"
            );
            Ok(())
        }
    }
}

/// A valid document loaded through the required selector supplies its port.
#[rstest]
#[cfg_attr(feature = "json5", case::json5(SuppliedFormat::Json5, 5548))]
#[cfg_attr(feature = "yaml", case::yaml(SuppliedFormat::Yaml, 5549))]
#[cfg(any(feature = "json5", feature = "yaml"))]
fn explicit_selector_loads_a_valid_document(
    empty: TempDir,
    #[case] format: SuppliedFormat,
    #[case] expected_port: u16,
) -> Result<()> {
    let name = format!("selected.{}", format.extension());
    let contents = format.valid_document(expected_port);
    write_config(&empty, &name, &contents)?;
    let selector = empty.path().join(&name);
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    let cfg = PgEnvCfg::load_with_env(Arc::new(env))
        .map_err(|err| eyre!("the selected {name} failed to load: {err:?}"))?;
    ensure!(
        cfg.port == Some(expected_port),
        "expected the selected port {expected_port}, got {:?}",
        cfg.port
    );
    Ok(())
}

/// Discovery skips disabled extensions, but explicit selection must fail
/// even when a valid TOML fallback exists.
#[rstest]
#[cfg_attr(not(feature = "json5"), case::json(SuppliedFormat::Json5, "json"))]
#[cfg_attr(not(feature = "json5"), case::json5(SuppliedFormat::Json5, "json5"))]
#[cfg_attr(not(feature = "yaml"), case::yaml(SuppliedFormat::Yaml, "yaml"))]
#[cfg_attr(not(feature = "yaml"), case::yml(SuppliedFormat::Yaml, "yml"))]
#[cfg(any(not(feature = "json5"), not(feature = "yaml")))]
fn disabled_format_requires_an_enabled_parser(
    empty: TempDir,
    #[case] format: SuppliedFormat,
    #[case] extension: &str,
) -> Result<()> {
    let name = format!("config.{extension}");
    let path = format!("pg/{name}");
    let document = match extension {
        "json" => r#"{"port": 5550}"#.to_owned(),
        _ => format.valid_document(5550),
    };
    write_config(&empty, &path, &document)?;
    let cfg = load(&empty).map_err(|report| eyre!("discovery failed: {report}"))?;
    ensure!(
        cfg == PgEnvCfg::default(),
        "discovery loaded {name}: {cfg:?}"
    );

    write_pg_toml(&empty, "port = 5543\n")?;
    let selector = empty.path().join(&path);
    let env = isolated_environment(empty.path()).with_var("PG_CONFIG_PATH", &selector);
    let report = match PgEnvCfg::load_with_env(Arc::new(env)).map_err(|err| format!("{err:?}")) {
        Ok(cfg) => {
            return Err(eyre!(
                "the disabled {name} was loaded as {cfg:?} instead of failing"
            ));
        }
        Err(report) => report,
    };
    ensure!(
        report.contains(&name),
        "the error should name the selected {name}: {report}"
    );
    let reason = format!("{} feature disabled", format.feature_name());
    ensure!(
        report.contains(&reason),
        "the error should report {reason}: {report}"
    );
    Ok(())
}
