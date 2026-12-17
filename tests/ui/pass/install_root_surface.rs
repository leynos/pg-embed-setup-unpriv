//! Compile-time fixture for the install-root public surface.
//!
//! `tests/ui.rs` includes this as a module of the `ui` integration test on
//! every platform, so the exported `default_paths_under`,
//! `MIN_MAX_CONNECTIONS` and the `PgEnvCfg` fields stay reachable from a
//! consumer crate.

use camino::Utf8Path;
use pg_embedded_setup_unpriv::{MIN_MAX_CONNECTIONS, PgEnvCfg, default_paths_under};

/// Exercises the install-root helpers and the `PgEnvCfg` conversion.
///
/// # Errors
///
/// Returns an error when the configuration cannot be built, or when a derived
/// path or setting differs from the documented value.
pub fn verify_surface() -> Result<(), Box<dyn std::error::Error>> {
    let root = Utf8Path::new("/srv/project/pg");
    let (install, data) = default_paths_under(root);
    if !install.starts_with(root) || !install.ends_with("install") {
        return Err(
            format!("install path {install} is not an install directory under {root}").into(),
        );
    }
    if !data.starts_with(root) || !data.ends_with("data") {
        return Err(format!("data path {data} is not a data directory under {root}").into());
    }

    let cfg = PgEnvCfg {
        embed_root: Some(Utf8Path::new("/srv/project/pg").to_path_buf()),
        max_connections: Some(MIN_MAX_CONNECTIONS),
        ..PgEnvCfg::default()
    };
    let settings = cfg.to_settings()?;
    let max_connections = settings
        .configuration
        .get("max_connections")
        .map(String::as_str);
    if max_connections != Some("4") {
        return Err(format!("max_connections is {max_connections:?}, expected Some(\"4\")").into());
    }
    Ok(())
}
