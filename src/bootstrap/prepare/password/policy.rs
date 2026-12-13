//! Password-reuse policy, kept free of the filesystem.
//!
//! The policy decides that an explicit password wins, that a data directory
//! holding a cluster must yield a usable password, and that a failed probe or
//! read stops the bootstrap. It reaches the outside world only through
//! [`PasswordStore`], so this module names no filesystem, path, tracing or
//! `postgresql_embedded` type. The production adapter is
//! `super::filesystem::FilesystemPasswordStore`; tests supply their own store.

use std::fmt;

use super::PasswordQueryFailure;

/// What password reuse decided to do with the settings' password.
///
/// `Debug` is implemented manually so a stored password is never rendered in a
/// diagnostic or a failing assertion.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum PasswordDecision {
    /// Adopt the stored password.
    Reuse(String),
    /// Keep the caller's explicit password.
    ExplicitPassword,
    /// The data directory holds no cluster; keep the settings' password.
    NoCluster,
}

impl fmt::Debug for PasswordDecision {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reuse(_) => formatter.write_str("Reuse(<redacted>)"),
            Self::ExplicitPassword => formatter.write_str("ExplicitPassword"),
            Self::NoCluster => formatter.write_str("NoCluster"),
        }
    }
}

/// The outside world as password reuse needs it.
///
/// The production adapter resolves the `PG_VERSION` marker and the password
/// file, and translates every I/O result into a [`PasswordQueryFailure`]. A
/// test store can therefore drive the whole decision table without touching
/// the filesystem.
pub(super) trait PasswordStore {
    /// Returns whether the data directory holds an initialized cluster.
    ///
    /// # Errors
    ///
    /// Returns a `probe_failed` failure when the marker cannot be examined
    /// for any reason other than "not found".
    fn has_cluster(&self) -> Result<bool, PasswordQueryFailure>;

    /// Returns the password stored for the cluster.
    ///
    /// # Errors
    ///
    /// Returns a `missing_file`, `unreadable_file` or `empty_file` failure
    /// when the cluster exists but its password cannot be used.
    fn stored_password(&self) -> Result<String, PasswordQueryFailure>;
}

/// Reads the stored password, or reports that there is no cluster.
///
/// This is the query half of the policy: it reads through the store and
/// changes nothing. `Ok(None)` means the data directory holds no cluster. A
/// cluster whose password is missing, unreadable or empty is an error,
/// because a server started against it could not be logged in to.
pub(super) fn query_stored_password<S: PasswordStore>(
    store: &S,
) -> Result<Option<String>, PasswordQueryFailure> {
    if !store.has_cluster()? {
        return Ok(None);
    }
    store.stored_password().map(Some)
}

/// Decides whether a stored password is adopted or the caller's choice wins.
///
/// An explicit password short-circuits the store entirely, so a cluster whose
/// stored file is unusable stays reachable with `PG_PASSWORD`. Otherwise a
/// cluster must yield a usable password and no cluster leaves the settings'
/// password alone.
pub(super) fn decide_password<S: PasswordStore>(
    store: &S,
    is_password_explicit: bool,
) -> Result<PasswordDecision, PasswordQueryFailure> {
    if is_password_explicit {
        return Ok(PasswordDecision::ExplicitPassword);
    }
    query_stored_password(store)
        .map(|stored| stored.map_or(PasswordDecision::NoCluster, PasswordDecision::Reuse))
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
