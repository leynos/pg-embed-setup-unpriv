//! Tests for `PG_EXTENSIONS*` parsing and cache directory resolution.

use camino::Utf8PathBuf;
use ortho_config::MapEnv;
use rstest::rstest;

use crate::{
    PgEnvCfg,
    error::BootstrapErrorKind,
    extensions::{
        ExtensionName,
        ExtensionRequest,
        ManifestSource,
        resolve_extension_cache_dir_with_env,
    },
};

const DIGEST: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
const UPPER_DIGEST: &str = "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824";

fn cfg(extensions: Option<&str>, manifest: Option<&str>, digest: Option<&str>) -> PgEnvCfg {
    PgEnvCfg {
        extensions: extensions.map(str::to_owned),
        extensions_manifest: manifest.map(str::to_owned),
        extensions_manifest_sha256: digest.map(str::to_owned),
        ..PgEnvCfg::default()
    }
}

/// Unset, empty and whitespace-only `PG_EXTENSIONS` all leave the hook inert.
#[rstest]
#[case::unset(None)]
#[case::empty(Some(""))]
#[case::whitespace(Some("  , ,\t"))]
fn no_extensions_declared_yields_none(#[case] raw: Option<&str>) {
    let request = ExtensionRequest::from_config(&cfg(raw, None, None)).expect("no error");
    assert!(request.is_none(), "expected None for {raw:?}");
}

/// Names are trimmed, validated and deduplicated in declaration order.
#[test]
fn names_are_trimmed_and_deduplicated_in_order() {
    let request = ExtensionRequest::from_config(&cfg(
        Some(" vector, postgis ,vector,, hstore "),
        Some("/srv/manifest.json"),
        None,
    ))
    .expect("valid config")
    .expect("names declared");
    let names: Vec<&str> = request.names.iter().map(ExtensionName::as_str).collect();
    assert_eq!(names, ["vector", "postgis", "hstore"]);
}

/// Each malformed declaration is `ExtensionConfigInvalid`.
#[rstest]
#[case::uppercase_name(Some("Vector"), Some("/srv/m.json"), None, "invalid")]
#[case::space_in_name(Some("vec tor"), Some("/srv/m.json"), None, "invalid")]
#[case::missing_manifest(Some("vector"), None, None, "PG_EXTENSIONS_MANIFEST")]
#[case::blank_manifest(Some("vector"), Some("   "), None, "PG_EXTENSIONS_MANIFEST")]
#[case::https_without_digest(
    Some("vector"),
    Some("https://x.invalid/m.json"),
    None,
    "required to pin"
)]
#[case::bad_digest(
    Some("vector"),
    Some("https://x.invalid/m.json"),
    Some("abc"),
    "64 lower-case hex"
)]
#[case::upper_digest(
    Some("vector"),
    Some("/srv/m.json"),
    Some(UPPER_DIGEST),
    "64 lower-case hex"
)]
#[case::other_scheme(
    Some("vector"),
    Some("ftp://x.invalid/m.json"),
    Some(DIGEST),
    "loopback http:// URL"
)]
#[case::non_loopback_http(
    Some("vector"),
    Some("http://example.invalid/m.json"),
    Some(DIGEST),
    "loopback http:// URL"
)]
#[case::scheme_without_host(Some("vector"), Some("https://"), Some(DIGEST), "loopback http:// URL")]
#[case::unparsable_url(
    Some("vector"),
    Some("https://[bad"),
    Some(DIGEST),
    "loopback http:// URL"
)]
#[case::loopback_without_digest(
    Some("vector"),
    Some("http://127.0.0.1:8000/m.json"),
    None,
    "required to pin"
)]
fn malformed_declaration_is_config_invalid(
    #[case] extensions: Option<&str>,
    #[case] manifest: Option<&str>,
    #[case] digest: Option<&str>,
    #[case] needle: &str,
) {
    let err = ExtensionRequest::from_config(&cfg(extensions, manifest, digest))
        .expect_err("must be rejected");
    assert_eq!(err.kind(), BootstrapErrorKind::ExtensionConfigInvalid);
    assert!(err.to_string().contains(needle), "{err}");
}

/// An HTTPS manifest with a digest becomes a `Url` source.
#[test]
fn https_manifest_with_digest_is_url_source() {
    let request = ExtensionRequest::from_config(&cfg(
        Some("vector"),
        Some("https://example.invalid/manifest.json"),
        Some(DIGEST),
    ))
    .expect("valid")
    .expect("declared");
    match request.manifest {
        ManifestSource::Url { url, sha256 } => {
            assert_eq!(url, "https://example.invalid/manifest.json");
            assert_eq!(sha256.as_str(), DIGEST);
        }
        ManifestSource::Path { .. } => panic!("expected a URL source"),
    }
}

/// A loopback `http://` manifest is a URL source, as loopback archives are.
///
/// `is_permitted_url` is the one rule both the manifest and the archives it
/// names go through, so a local mirror can serve both. The digest stays
/// mandatory here: it is what pins the archives, and a loopback origin does
/// not make the manifest bytes any more trustworthy.
#[rstest]
#[case::ip_literal("http://127.0.0.1:8000/manifest.json")]
#[case::localhost("http://localhost:8000/manifest.json")]
#[case::ipv6_literal("http://[::1]:8000/manifest.json")]
fn loopback_http_manifest_with_digest_is_url_source(#[case] location: &str) {
    let request = ExtensionRequest::from_config(&cfg(Some("vector"), Some(location), Some(DIGEST)))
        .expect("valid")
        .expect("declared");
    match request.manifest {
        ManifestSource::Url { url, sha256 } => {
            assert_eq!(url, location);
            assert_eq!(sha256.as_str(), DIGEST);
        }
        ManifestSource::Path { .. } => panic!("expected a URL source"),
    }
}

/// A path manifest keeps an optional digest.
#[rstest]
#[case::without_digest(None)]
#[case::with_digest(Some(DIGEST))]
fn path_manifest_keeps_optional_digest(#[case] digest: Option<&str>) {
    let request = ExtensionRequest::from_config(&cfg(Some("vector"), Some("/srv/m.json"), digest))
        .expect("valid")
        .expect("declared");
    match request.manifest {
        ManifestSource::Path { path, sha256 } => {
            assert_eq!(path, Utf8PathBuf::from("/srv/m.json"));
            assert_eq!(
                sha256.map(|d| d.as_str().to_owned()),
                digest.map(str::to_owned)
            );
        }
        ManifestSource::Url { .. } => panic!("expected a path source"),
    }
}

/// An explicit `PG_EXTENSIONS_CACHE_DIR` in the config wins over resolution.
#[test]
fn explicit_cache_dir_is_used() {
    let request = ExtensionRequest::from_config(&PgEnvCfg {
        extensions_cache_dir: Some(Utf8PathBuf::from("/custom/ext-cache")),
        ..cfg(Some("vector"), Some("/srv/m.json"), None)
    })
    .expect("valid")
    .expect("declared");
    assert_eq!(request.cache_dir, Utf8PathBuf::from("/custom/ext-cache"));
}

/// Cache directory resolution mirrors the binary cache precedence.
#[rstest]
#[case::env_var(Some("/env/cache"), Some("/xdg"), "/env/cache")]
#[case::xdg(None, Some("/xdg"), "/xdg/pg-embedded/extensions")]
#[case::blank_env_uses_xdg(Some("  "), Some("/xdg"), "/xdg/pg-embedded/extensions")]
fn resolve_cache_dir_precedence(
    #[case] env: Option<&str>,
    #[case] xdg: Option<&str>,
    #[case] expected: &str,
) {
    let mut source = MapEnv::new();
    if let Some(value) = env {
        source.insert("PG_EXTENSIONS_CACHE_DIR", value);
    }
    if let Some(value) = xdg {
        source.insert("XDG_CACHE_HOME", value);
    }
    assert_eq!(
        resolve_extension_cache_dir_with_env(&source),
        Utf8PathBuf::from(expected)
    );
}

/// The home fallback is consulted when the source names no home, so a
/// process-backed source keeps the per-user cache under the account home.
#[test]
fn resolve_cache_dir_uses_the_source_home_fallback() {
    let source = crate::env_source_double::SourceWithHomeFallback::new("/home/source");
    assert_eq!(
        resolve_extension_cache_dir_with_env(&source),
        Utf8PathBuf::from("/home/source/.cache/pg-embedded/extensions")
    );
}

/// The extension resolver follows the same `HOME`, then `USERPROFILE` order,
/// ignoring a blank value.
#[rstest]
#[case::home(Some("/home/home"), Some("/home/profile"), "/home/home")]
#[case::empty_home_uses_userprofile(Some(""), Some("/home/profile"), "/home/profile")]
#[case::unset_home_uses_userprofile(None, Some("/home/profile"), "/home/profile")]
fn resolve_extension_cache_dir_follows_home_order(
    #[case] home: Option<&str>,
    #[case] userprofile: Option<&str>,
    #[case] expected_home: &str,
) {
    let mut env = MapEnv::new();
    if let Some(value) = home {
        env.insert("HOME", value);
    }
    if let Some(value) = userprofile {
        env.insert("USERPROFILE", value);
    }
    assert_eq!(
        resolve_extension_cache_dir_with_env(&env),
        Utf8PathBuf::from(expected_home)
            .join(".cache")
            .join("pg-embedded/extensions"),
    );
}

/// A closed injected source keeps the temporary directory, so it never reaches
/// the host home.
#[test]
fn resolve_cache_dir_keeps_a_closed_source_isolated() {
    let cache = resolve_extension_cache_dir_with_env(&MapEnv::new());
    assert!(
        cache.starts_with(std::env::temp_dir().to_string_lossy().as_ref()),
        "a closed source must fall back to the temporary directory: {cache}"
    );
}
