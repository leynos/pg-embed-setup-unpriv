//! Configuration for the shared binary cache.
//!
//! Resolves the cache directory from environment variables with XDG-compliant
//! fallback paths.

use std::{ffi::OsString, path::PathBuf};

use camino::Utf8PathBuf;
use ortho_config::{EnvSource, ProcessEnv};

/// Subdirectory path within the XDG cache home.
const CACHE_SUBDIR: &str = "pg-embedded/binaries";

/// Configuration for the shared binary cache.
#[derive(Debug, Clone)]
pub struct BinaryCacheConfig {
    /// Root directory for cached `PostgreSQL` binaries.
    pub cache_dir: Utf8PathBuf,
}

impl BinaryCacheConfig {
    /// Creates a new cache configuration using the process environment.
    #[must_use]
    pub fn new() -> Self {
        Self {
            cache_dir: resolve_cache_dir(),
        }
    }

    /// Creates a cache configuration using the supplied environment source.
    ///
    /// Use this instead of [`new`](Self::new) when configuration inputs are
    /// injected, so no host variable silently selects the cache directory.
    ///
    /// # Examples
    ///
    /// ```
    /// use ortho_config::MapEnv;
    /// use pg_embedded_setup_unpriv::cache::BinaryCacheConfig;
    ///
    /// let env = MapEnv::new().with_var("PG_BINARY_CACHE_DIR", "/tmp/binaries");
    /// let config = BinaryCacheConfig::from_env(&env);
    /// assert_eq!(config.cache_dir.as_str(), "/tmp/binaries");
    /// ```
    #[must_use]
    pub fn from_env(env: &dyn EnvSource) -> Self {
        Self {
            cache_dir: resolve_cache_dir_with_env(env),
        }
    }

    /// Creates a cache configuration with a custom directory.
    #[must_use]
    pub const fn with_dir(cache_dir: Utf8PathBuf) -> Self { Self { cache_dir } }
}

impl Default for BinaryCacheConfig {
    fn default() -> Self { Self::new() }
}

/// Resolves the binary cache directory from environment and XDG conventions.
///
/// The resolution order is:
///
/// 1. `PG_BINARY_CACHE_DIR` environment variable if set and valid UTF-8
/// 2. `$XDG_CACHE_HOME/pg-embedded/binaries` if `XDG_CACHE_HOME` is set
/// 3. `~/.cache/pg-embedded/binaries` as fallback
/// 4. `std::env::temp_dir()/pg-embedded/binaries` as last resort (platform-dependent)
///
/// # Examples
///
/// ```
/// use pg_embedded_setup_unpriv::cache::resolve_cache_dir;
///
/// let cache_dir = resolve_cache_dir();
/// assert!(!cache_dir.as_str().is_empty());
/// ```
#[must_use]
pub fn resolve_cache_dir() -> Utf8PathBuf { resolve_cache_dir_with(&ProcessEnv, dirs::home_dir) }

/// Resolves the binary cache directory from an injected environment.
///
/// Behaves like [`resolve_cache_dir`] but reads `PG_BINARY_CACHE_DIR`,
/// `XDG_CACHE_HOME`, `HOME` and `USERPROFILE` from `env`. A source that names
/// no home is asked for its fallback: [`ProcessEnv`](ortho_config::ProcessEnv)
/// answers with the account home, while an injected source such as
/// [`MapEnv`](ortho_config::MapEnv) keeps its default `None`, so a test stays
/// closed to the host. The platform temporary directory remains the last
/// resort.
///
/// # Examples
///
/// ```
/// use ortho_config::MapEnv;
/// use pg_embedded_setup_unpriv::cache::resolve_cache_dir_with_env;
///
/// let env = MapEnv::new().with_var("XDG_CACHE_HOME", "/tmp/cache-home");
/// let cache = resolve_cache_dir_with_env(&env);
/// assert_eq!(cache.as_str(), "/tmp/cache-home/pg-embedded/binaries");
/// ```
#[must_use]
pub fn resolve_cache_dir_with_env(env: &dyn EnvSource) -> Utf8PathBuf {
    resolve_cache_dir_with(env, || {
        env.get("HOME")
            .filter(|value| !value.is_empty())
            .or_else(|| env.get("USERPROFILE").filter(|value| !value.is_empty()))
            .map(PathBuf::from)
            .or_else(|| env.home_fallback())
    })
}

fn resolve_cache_dir_with(
    env: &dyn EnvSource,
    home: impl FnOnce() -> Option<PathBuf>,
) -> Utf8PathBuf {
    // Check explicit environment variable first
    if let Some(dir) = resolve_from_env(env) {
        return dir;
    }

    // Try XDG cache home
    if let Some(dir) = resolve_from_xdg_cache(env) {
        return dir;
    }

    // Fall back to home directory
    if let Some(dir) = resolve_from_home(home()) {
        return dir;
    }

    // Last resort: temp directory (portable across platforms)
    let temp_path = std::env::temp_dir().join("pg-embedded").join("binaries");
    Utf8PathBuf::from_path_buf(temp_path).unwrap_or_else(|path| {
        // If temp_dir is not valid UTF-8, use a hardcoded fallback
        Utf8PathBuf::from(path.to_string_lossy().into_owned())
    })
}

/// Reads a non-empty, UTF-8 environment value, trimming surrounding space.
fn non_empty_utf8(env: &dyn EnvSource, key: &str) -> Option<String> {
    let raw: OsString = env.get(key)?;
    let text = raw.into_string().ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Attempts to resolve cache directory from `PG_BINARY_CACHE_DIR` environment variable.
fn resolve_from_env(env: &dyn EnvSource) -> Option<Utf8PathBuf> {
    non_empty_utf8(env, "PG_BINARY_CACHE_DIR").map(Utf8PathBuf::from)
}

/// Attempts to resolve cache directory from `XDG_CACHE_HOME`.
fn resolve_from_xdg_cache(env: &dyn EnvSource) -> Option<Utf8PathBuf> {
    non_empty_utf8(env, "XDG_CACHE_HOME")
        .map(|trimmed| Utf8PathBuf::from(trimmed).join(CACHE_SUBDIR))
}

/// Attempts to resolve cache directory from a home directory.
fn resolve_from_home(home: Option<PathBuf>) -> Option<Utf8PathBuf> {
    let path = Utf8PathBuf::from_path_buf(home?).ok()?;
    Some(path.join(".cache").join(CACHE_SUBDIR))
}

#[cfg(test)]
mod tests {
    //! Tests for cache configuration parsing.
    use ortho_config::MapEnv;
    use rstest::rstest;

    use super::*;

    /// Consolidated test for `resolve_cache_dir` with various environment configurations.
    #[rstest]
    #[case::explicit_env_var(Some("/custom/cache/path"), None, platform_path("/custom/cache/path"))]
    #[case::xdg_fallback(
        None,
        Some("/home/testuser/.cache"),
        platform_cache_path("/home/testuser/.cache")
    )]
    #[case::empty_env_var_uses_xdg(
        Some(""),
        Some("/home/testuser/.cache"),
        platform_cache_path("/home/testuser/.cache")
    )]
    #[case::whitespace_only_uses_xdg(
        Some("   "),
        Some("/home/testuser/.cache"),
        platform_cache_path("/home/testuser/.cache")
    )]
    fn resolve_cache_dir_respects_env_priority(
        #[case] pg_cache_dir: Option<&str>,
        #[case] xdg_cache_home: Option<&str>,
        #[case] expected: Utf8PathBuf,
    ) {
        let mut env = MapEnv::new();
        if let Some(value) = pg_cache_dir {
            env.insert("PG_BINARY_CACHE_DIR", value);
        }
        if let Some(value) = xdg_cache_home {
            env.insert("XDG_CACHE_HOME", value);
        }

        let result = resolve_cache_dir_with_env(&env);
        assert_eq!(result, expected);
    }

    fn platform_path(path: &str) -> Utf8PathBuf { Utf8PathBuf::from(path) }

    fn platform_cache_path(cache_home: &str) -> Utf8PathBuf {
        platform_path(cache_home).join(CACHE_SUBDIR)
    }

    #[test]
    fn binary_cache_config_from_env_uses_resolved_dir() {
        let env = MapEnv::new().with_var("HOME", "/home/injected");
        let config = BinaryCacheConfig::from_env(&env);
        assert_eq!(
            config.cache_dir,
            Utf8PathBuf::from("/home/injected/.cache/pg-embedded/binaries"),
        );
    }

    /// The home resolution order is `HOME`, then `USERPROFILE`, ignoring an
    /// empty value so a blank home cannot produce a relative path.
    #[rstest]
    #[case::home(Some("/home/home"), Some("/home/profile"), "/home/home")]
    #[case::empty_home_uses_userprofile(Some(""), Some("/home/profile"), "/home/profile")]
    #[case::unset_home_uses_userprofile(None, Some("/home/profile"), "/home/profile")]
    fn resolve_cache_dir_follows_home_order(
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
            resolve_cache_dir_with_env(&env),
            Utf8PathBuf::from(expected_home)
                .join(".cache")
                .join(CACHE_SUBDIR),
        );
    }

    /// The home fallback is consulted when the source names no home, so a
    /// process-backed source keeps the per-user cache under the account home.
    #[test]
    fn resolve_cache_dir_uses_the_source_home_fallback() {
        let source = crate::env_source_double::SourceWithHomeFallback::new("/home/source");
        assert_eq!(
            resolve_cache_dir_with_env(&source),
            Utf8PathBuf::from("/home/source/.cache/pg-embedded/binaries")
        );
    }

    /// A closed injected source keeps the temporary directory, so it never
    /// reaches the host home.
    #[test]
    fn resolve_cache_dir_keeps_a_closed_source_isolated() {
        let cache = resolve_cache_dir_with_env(&MapEnv::new());
        assert!(
            cache.starts_with(std::env::temp_dir().to_string_lossy().as_ref()),
            "a closed source must fall back to the temporary directory: {cache}"
        );
    }

    #[test]
    fn binary_cache_config_with_dir_uses_provided_path() {
        let custom_path = Utf8PathBuf::from("/custom/path");
        let config = BinaryCacheConfig::with_dir(custom_path.clone());
        assert_eq!(config.cache_dir, custom_path);
    }
}
