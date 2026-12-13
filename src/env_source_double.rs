//! Test double for an [`ortho_config::EnvSource`] that resolves a home.
//!
//! [`ortho_config::MapEnv`] models a closed set of variables and keeps the
//! trait's default `None` home fallback, so it cannot exercise a resolver's
//! behaviour when the environment names no home. This double supplies one, the
//! way [`ortho_config::ProcessEnv`] answers with the account home, without
//! touching the real process environment.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use ortho_config::EnvSource;

/// A source with no variables that answers the home fallback with one path.
#[derive(Debug)]
pub(crate) struct SourceWithHomeFallback {
    home: PathBuf,
}

impl SourceWithHomeFallback {
    /// A source whose home fallback is `home`.
    pub(crate) fn new(home: impl AsRef<Path>) -> Self {
        Self {
            home: home.as_ref().to_path_buf(),
        }
    }
}

impl EnvSource for SourceWithHomeFallback {
    fn get(&self, _key: &str) -> Option<OsString> { None }

    fn home_fallback(&self) -> Option<PathBuf> { Some(self.home.clone()) }
}
