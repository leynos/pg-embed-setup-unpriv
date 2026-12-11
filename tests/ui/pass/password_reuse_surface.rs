//! Compile-time fixture for the password-reuse public surface.
//!
//! `tests/ui.rs` includes this as a module of the `ui` integration test on
//! every platform, so the crate-root exports `stored_cluster_password`,
//! `reuse_existing_password` and `PasswordReuseOutcome`, and the three
//! password-reuse `BootstrapErrorKind` variants, stay reachable and
//! exhaustively matchable from a consumer crate.

use camino::Utf8Path;
use pg_embedded_setup_unpriv::{
    BootstrapErrorKind,
    PasswordReuseOutcome,
    PgEnvCfg,
    reuse_existing_password,
    stored_cluster_password,
};

/// Names every outcome without a wildcard.
///
/// Adding a variant therefore breaks this fixture rather than silently
/// changing what a consumer's exhaustive match does.
const fn describe_outcome(outcome: PasswordReuseOutcome) -> &'static str {
    match outcome {
        PasswordReuseOutcome::Reused => "reused",
        PasswordReuseOutcome::ExplicitPassword => "explicit",
        PasswordReuseOutcome::NoCluster => "no cluster",
    }
}

/// Names the three password-reuse error kinds a consumer branches on.
///
/// The wildcard is deliberate: the enum carries unrelated variants, and this
/// fixture is about the ones this feature added.
const fn describe_kind(kind: BootstrapErrorKind) -> &'static str {
    match kind {
        BootstrapErrorKind::ClusterPasswordMissing => "missing",
        BootstrapErrorKind::ClusterPasswordUnreadable => "unreadable",
        BootstrapErrorKind::ClusterPasswordEmpty => "empty",
        _ => "other",
    }
}

/// Exercises the public signatures against a directory that holds no cluster.
///
/// # Errors
///
/// Returns an error when the settings cannot be built, when the query or the
/// command fails against a path that should simply report no cluster, or when
/// an accessor or description differs from the documented value.
pub fn verify_surface() -> Result<(), Box<dyn std::error::Error>> {
    let base = Utf8Path::new("target/nonexistent-password-reuse-ui-fixture");
    let data_dir = base.join("data");
    let password_file = base.join(".pgpass");

    // No PG_VERSION marker, so the query reports no cluster and never opens
    // the password file.
    if stored_cluster_password(&data_dir, &password_file)?.is_some() {
        return Err("a directory without PG_VERSION reported a stored password".into());
    }

    let cfg = PgEnvCfg::default();
    let mut settings = cfg.to_settings()?;
    let outcome = reuse_existing_password(&mut settings, &data_dir, &password_file, false)?;
    if outcome != PasswordReuseOutcome::NoCluster {
        return Err(format!("expected NoCluster, found {outcome:?}").into());
    }
    if describe_outcome(outcome) != "no cluster" {
        return Err("the NoCluster description changed".into());
    }

    // An explicit password takes the other branch without touching the file.
    let explicit = reuse_existing_password(&mut settings, &data_dir, &password_file, true)?;
    if explicit != PasswordReuseOutcome::ExplicitPassword {
        return Err(format!("expected ExplicitPassword, found {explicit:?}").into());
    }
    if describe_outcome(PasswordReuseOutcome::Reused) != "reused" {
        return Err("the Reused description changed".into());
    }

    for (kind, expected) in [
        (BootstrapErrorKind::ClusterPasswordMissing, "missing"),
        (BootstrapErrorKind::ClusterPasswordUnreadable, "unreadable"),
        (BootstrapErrorKind::ClusterPasswordEmpty, "empty"),
    ] {
        if describe_kind(kind) != expected {
            return Err(format!("the {kind:?} description changed").into());
        }
    }
    Ok(())
}
