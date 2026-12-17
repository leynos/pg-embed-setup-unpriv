//! Prepares filesystem state for the bootstrap flows.

use camino::{Utf8Path, Utf8PathBuf};
use ortho_config::EnvSource;
use postgresql_embedded::Settings;

#[cfg(all(unix, privileged_unix_platform))]
use self::settings_paths::resolve_settings_paths_for_uid;
#[cfg(test)]
use self::settings_paths::settings_paths_from_settings;
use self::settings_paths::{
    SettingsPaths,
    ensure_dir_with_mode,
    ensure_parent_exists,
    ensure_parents_for_paths,
    ensure_pgpass_permissions,
    log_sanitized_settings,
    prepare_xdg_dirs,
    resolve_settings_paths_for_current_user,
};
use super::{
    env::{TestBootstrapEnvironment, prepare_timezone_env_with},
    mode::{
        ExecutionPrivileges,
        root_privilege_drop_supported,
        unsupported_root_privilege_drop_error,
    },
};
use crate::{PgEnvCfg, error::BootstrapResult};

mod cluster_slot;
pub(crate) use cluster_slot::{
    ClaimGuard,
    claim_guard_at,
    claim_guard_for,
    derived_slot_parent,
    has_live_peers,
    has_live_slots_in,
};
mod layout;
pub(super) use self::layout::DataLayout;
use self::layout::claim_derived_slot;
mod orphan;
#[cfg(target_os = "linux")]
mod orphan_watch;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use orphan_watch::is_watching;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use orphan_watch::watch_slot_owner;
#[cfg(target_os = "linux")]
pub(crate) use orphan_watch::{release_watcher, watch_slot_owner_with, watcher_enabled};
mod password;
mod stale_password;
pub use password::{PasswordReuseOutcome, reuse_existing_password, stored_cluster_password};
mod settings_paths;

const PGPASS_MODE: u32 = 0o600;

/// Derives the default `install` and `data` directories under `root`.
///
/// The derived `data` path is the parent of one directory per cluster (ADR
/// 005): each bootstrap claims `data/<name>/` beneath it, so concurrent
/// processes sharing a root never share a data directory.
///
/// # Examples
/// ```
/// use camino::Utf8Path;
///
/// let (install, data) = pg_embedded_setup_unpriv::default_paths_under(Utf8Path::new("/srv/pg"));
/// assert_eq!(install.as_str(), "/srv/pg/install");
/// assert_eq!(data.as_str(), "/srv/pg/data");
/// ```
#[must_use]
pub fn default_paths_under(root: &Utf8Path) -> (Utf8PathBuf, Utf8PathBuf) {
    (root.join("install"), root.join("data"))
}

#[cfg(all(unix, privileged_unix_platform))]
mod root;
#[cfg(all(unix, privileged_unix_platform))]
use self::root::bootstrap_with_root;

/// Inputs for [`prepare_bootstrap`], grouped to keep the call readable.
pub(super) struct PrepareInputs<'a> {
    pub(super) privileges: ExecutionPrivileges,
    pub(super) settings: Settings,
    pub(super) cfg: &'a PgEnvCfg,
    pub(super) layout: DataLayout,
    pub(super) env: &'a dyn EnvSource,
}

pub(super) fn prepare_bootstrap(inputs: PrepareInputs<'_>) -> BootstrapResult<PreparedBootstrap> {
    let PrepareInputs {
        privileges,
        settings,
        cfg,
        layout,
        env,
    } = inputs;

    if privileges == ExecutionPrivileges::Root && !root_privilege_drop_supported() {
        return Err(unsupported_root_privilege_drop_error());
    }

    #[cfg(all(unix, privileged_unix_platform))]
    {
        match privileges {
            ExecutionPrivileges::Root => bootstrap_with_root(settings, cfg, layout, env),
            ExecutionPrivileges::Unprivileged => bootstrap_unprivileged(settings, cfg, layout, env),
        }
    }

    #[cfg(not(all(unix, privileged_unix_platform)))]
    {
        match privileges {
            ExecutionPrivileges::Root => {
                unreachable!("root privilege drop support is checked before platform dispatch")
            }
            ExecutionPrivileges::Unprivileged => bootstrap_unprivileged(settings, cfg, layout, env),
        }
    }
}

pub(super) struct PreparedBootstrap {
    pub(super) settings: Settings,
    pub(super) environment: TestBootstrapEnvironment,
}

/// Prepares a bootstrap as the invoking user.
///
/// Directory removal belongs to `CleanupMode`, so upstream's `temporary` flag
/// is cleared for every layout, matching the root path. Upstream removes the
/// data directory whenever its handle drops while the flag is set, which would
/// otherwise override `CleanupMode::None` and delete a cluster an operator
/// asked to keep.
fn bootstrap_unprivileged(
    mut settings: Settings,
    cfg: &PgEnvCfg,
    layout: DataLayout,
    env: &dyn EnvSource,
) -> BootstrapResult<PreparedBootstrap> {
    // The setup-only `run` initializes a cluster for a later process, so its
    // in-process handle must not take the data directory with it when it is
    // dropped. The same holds when a caller selects `CleanupMode::None`, and
    // the root path clears the flag for every layout because each worker
    // subprocess drops once its operation finishes. Clearing it everywhere
    // leaves `CleanupMode` as the single owner of directory removal.
    settings.temporary = false;
    let mut paths = resolve_settings_paths_for_current_user(&mut settings, cfg)?;
    claim_derived_slot(&mut settings, &mut paths, layout)?;
    reuse_existing_password(
        &mut settings,
        &paths.data_dir,
        &paths.password_file,
        cfg.password.is_some(),
    )?;
    log_sanitized_settings(&settings);

    ensure_parents_for_paths(&paths, ensure_parent_exists)?;

    ensure_dir_with_mode(&paths.install_dir, 0o755)?;
    ensure_dir_with_mode(&paths.data_dir, 0o700)?;
    stale_password::discard_orphaned_password_file(&paths.data_dir, &paths.password_file)?;
    ensure_pgpass_permissions(&paths.password_file)?;

    let timezone = prepare_timezone_env_with(env)?;
    let xdg = prepare_xdg_dirs(&paths.install_dir)?;
    let environment = TestBootstrapEnvironment::from_components(xdg, paths.password_file, timezone);
    Ok(PreparedBootstrap {
        settings,
        environment,
    })
}

#[cfg(test)]
mod property_tests;
#[cfg(test)]
mod tests;
#[cfg(all(unix, privileged_unix_platform))]
mod unix_user;
