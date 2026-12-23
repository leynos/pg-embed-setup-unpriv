//! Post-setup hook shared by every lifecycle: cache the pristine binaries,
//! then install declared extensions before the server starts.
//!
//! Running the hook after `Setup` and before `Start` means the files are in
//! place when `CREATE EXTENSION` runs, and populating the binary cache first
//! keeps that cache free of extension files.

use camino::Utf8PathBuf;
use color_eyre::eyre::eyre;

use super::{
    cache_integration,
    cache_validation::{self, InstallOrigin},
    installation,
    setup_lock::InstallLock,
};
#[cfg(feature = "async-api")]
use crate::extensions::install_extensions_async;
#[cfg(feature = "async-api")]
use crate::runtime_check::{check_extension_libraries_async, check_staged_executables_async};
use crate::{
    TestBootstrapSettings,
    cache::BinaryCacheConfig,
    error::{BootstrapError, BootstrapErrorKind, BootstrapResult},
    extensions::{ExtensionRequest, install_extensions, metrics},
    runtime_check::{check_extension_libraries, check_staged_executables},
};

/// Binary-cache state carried from the pre-setup lookup into the hook.
#[derive(Debug, Clone, Copy)]
pub(super) struct PostSetup<'a> {
    /// Cache the lifecycle consulted before `Setup`.
    pub(super) cache_config: &'a BinaryCacheConfig,
    /// Whether `Setup` reused cached binaries.
    pub(super) cache_hit: bool,
    /// Whether `Setup` found a tree or had to extract one.
    pub(super) origin: InstallOrigin,
    /// Whether the start still holds the install tree's setup lock.
    pub(super) install_lock: InstallLock<'a>,
}

/// Runs the post-setup steps: resolve the versioned directory, populate the
/// binary cache on a miss, then install declared extensions.
pub(super) fn run_post_setup(
    bootstrap: &mut TestBootstrapSettings,
    post: PostSetup<'_>,
) -> BootstrapResult<()> {
    installation::refresh_worker_installation_dir(bootstrap);
    if bootstrap.extensions.is_none() {
        check_staged_executables(bootstrap)?;
        populate_cache_on_miss(post, bootstrap);
        return Ok(());
    }
    let result = (|| {
        check_staged_executables(bootstrap)?;
        populate_cache_on_miss(post, bootstrap);
        let Some((request, install_dir)) = extension_target(bootstrap)? else {
            return Ok(());
        };
        let _hook_lock = post.install_lock.for_hook()?;
        bootstrap.installed_extensions = install_extensions(&request, &install_dir)?;
        check_extension_libraries(bootstrap)
    })();
    record_hook_outcome(result)
}

/// Async twin of [`run_post_setup`]; the install runs on the blocking pool.
#[cfg(feature = "async-api")]
pub(super) async fn run_post_setup_async(
    bootstrap: &mut TestBootstrapSettings,
    post: PostSetup<'_>,
) -> BootstrapResult<()> {
    installation::refresh_worker_installation_dir(bootstrap);
    if bootstrap.extensions.is_none() {
        check_staged_executables_async(bootstrap).await?;
        populate_cache_on_miss(post, bootstrap);
        return Ok(());
    }
    let result = async {
        check_staged_executables_async(bootstrap).await?;
        populate_cache_on_miss(post, bootstrap);
        let Some((request, install_dir)) = extension_target(bootstrap)? else {
            return Ok(());
        };
        let _hook_lock = post.install_lock.for_hook_async().await?;
        bootstrap.installed_extensions = install_extensions_async(request, install_dir).await?;
        check_extension_libraries_async(bootstrap).await
    }
    .await;
    record_hook_outcome(result)
}

/// Records the hook's terminal outcome and returns its result unchanged.
///
/// Kept outside the install path so a hook that never reaches it, because no
/// extensions were declared, records nothing.
fn record_hook_outcome(result: BootstrapResult<()>) -> BootstrapResult<()> {
    metrics::record_hook(&result);
    result
}

/// Populates the binary cache after a successful setup on a cache miss.
pub(super) fn populate_cache_on_miss(post: PostSetup<'_>, bootstrap: &TestBootstrapSettings) {
    if !post.cache_hit {
        if post.origin == InstallOrigin::Extracted {
            cache_validation::accept_extracted_tree(&bootstrap.settings);
        }
        cache_integration::try_populate_binary_cache(post.cache_config, &bootstrap.settings);
    }
}

/// Returns the declared request and the versioned install root, or `None`
/// when no extensions were declared.
fn extension_target(
    bootstrap: &TestBootstrapSettings,
) -> BootstrapResult<Option<(ExtensionRequest, Utf8PathBuf)>> {
    let Some(request) = bootstrap.extensions.as_ref() else {
        return Ok(None);
    };
    let resolved = installation::resolve_installed_dir(&bootstrap.settings).ok_or_else(|| {
        install_failed(format!(
            "no PostgreSQL installation with a bin/ directory found under {}",
            bootstrap.settings.installation_dir.display()
        ))
    })?;
    let install_dir = Utf8PathBuf::from_path_buf(resolved).map_err(|path| {
        install_failed(format!(
            "installation directory {} is not valid UTF-8",
            path.display()
        ))
    })?;
    Ok(Some((request.clone(), install_dir)))
}

fn install_failed(message: String) -> BootstrapError {
    BootstrapError::new(BootstrapErrorKind::ExtensionInstallFailed, eyre!(message))
}
