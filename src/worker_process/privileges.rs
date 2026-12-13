//! Drops elevated privileges for worker subprocesses where supported.
//!
//! The helper enforces that payload files are owned by the target unprivileged
//! account before execing the worker binary with the downgraded identity.

use std::{path::Path, process::Command};

#[cfg(all(
    unix,
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "dragonfly",
    ),
))]
use color_eyre::eyre::{Context, eyre};
use tracing::info;
#[cfg(all(
    unix,
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "dragonfly",
    ),
))]
use tracing::info_span;

use crate::{error::BootstrapResult, observability::LOG_TARGET};

macro_rules! cfg_privilege_drop {
    ($($item:item)*) => {
        $(
            #[cfg(all(
                unix,
                any(
                    target_os = "linux",
                    target_os = "android",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "dragonfly",
                ),
            ))]
            $item
        )*
    };
}

cfg_privilege_drop! {
    use nix::unistd::{Gid, Uid, User, chown};
    use std::os::unix::process::CommandExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
}

/// Applies privilege-dropping configuration to a worker command.
///
/// On supported Unix platforms, resolves the "nobody" account, reassigns the
/// worker payload to that user, and arranges to demote credentials immediately
/// before `exec`. Unsupported platforms treat the helper as a no-op so tests and
/// non-Unix builds continue to function.
///
/// The demotion happens only when the caller is privileged. An unprivileged
/// caller has no credentials to shed, and `setuid`/`setgid` would fail in the
/// pre-exec hook, so its worker runs as the current user. This matters now that
/// every lifecycle runs in the worker: an unprivileged test cluster would
/// otherwise fail to start its worker at all.
///
/// # Errors
///
/// Returns an error if resolving the "nobody" account fails or if updating the
/// payload ownership is unsuccessful.
///
/// # Examples
///
/// ```ignore
/// use std::path::Path;
/// use std::process::Command;
///
/// use pg_embedded_setup_unpriv::worker_process::privileges;
///
/// # fn demo() -> pg_embedded_setup_unpriv::BootstrapResult<()> {
/// let payload = Path::new("/tmp/worker_payload.json");
/// let mut command = Command::new("/usr/local/bin/worker");
/// privileges::apply(payload, &mut command)?;
/// # Ok(())
/// # }
/// ```
pub(crate) fn apply(payload_path: &Path, command: &mut Command) -> BootstrapResult<()> {
    apply_impl(payload_path, command)
}

cfg_privilege_drop! {
    fn apply_impl(payload_path: &Path, command: &mut Command) -> BootstrapResult<()> {
        apply_unix(payload_path, command)
    }

    // Tracks nesting so privilege drop stays disabled while any guard is held.
    static SKIP_PRIVILEGE_DROP: AtomicUsize = AtomicUsize::new(0);

    /// Returns whether this process holds the credentials that demotion sheds.
    ///
    /// An unprivileged caller has nothing to drop, and `setuid`/`setgid` would
    /// fail in the pre-exec hook, so its worker must run as the current user.
    fn caller_is_privileged() -> bool { nix::unistd::geteuid().is_root() }

    fn apply_unix(payload_path: &Path, command: &mut Command) -> BootstrapResult<()> {
        let is_privileged = caller_is_privileged();

        let span = info_span!(
            target: LOG_TARGET,
            "privilege_drop",
            payload = %payload_path.display(),
            is_privileged
        );
        let _entered = span.enter();

        // The test toggle is honoured first so a test that disables privilege
        // drop observes its own log line whether or not it runs as root.
        if skip_privilege_drop(payload_path) {
            return Ok(());
        }
        if !is_privileged {
            info!(
                target: LOG_TARGET,
                payload = %payload_path.display(),
                "skipping privilege drop for an unprivileged caller"
            );
            return Ok(());
        }

        apply_privilege_drop(payload_path, command)
    }

    fn apply_privilege_drop(payload_path: &Path, command: &mut Command) -> BootstrapResult<()> {
        let (uid, gid) = resolve_nobody_ids()?;
        chown_payload(payload_path, uid, gid)?;
        configure_pre_exec(command, uid, gid);

        info!(
            target: LOG_TARGET,
            payload = %payload_path.display(),
            uid,
            gid,
            "configured worker command to drop privileges"
        );
        Ok(())
    }

    fn skip_privilege_drop(payload_path: &Path) -> bool {
        let should_skip = skip_privilege_drop_for_tests();
        if should_skip {
            info!(
                target: LOG_TARGET,
                payload = %payload_path.display(),
                "skipping privilege drop for tests"
            );
        }
        should_skip
    }

    fn resolve_nobody_ids() -> BootstrapResult<(u32, u32)> {
        let user = User::from_name("nobody")
            .context("failed to resolve user 'nobody'")?
            .ok_or_else(|| eyre!("user 'nobody' not found"))?;
        Ok((user.uid.as_raw(), user.gid.as_raw()))
    }

    fn chown_payload(payload_path: &Path, uid: u32, gid: u32) -> BootstrapResult<()> {
        chown(
            payload_path,
            Some(Uid::from_raw(uid)),
            Some(Gid::from_raw(gid)),
        )
        .context("failed to chown worker payload to nobody")?;
        Ok(())
    }

    fn configure_pre_exec(command: &mut Command, uid: u32, gid: u32) {
        unsafe {
            // SAFETY: This closure executes immediately before `exec` whilst the process
            // still owns elevated credentials. The synchronous UID/GID demotion mirrors the
            // previous inlined implementation in `TestCluster::spawn_worker` and keeps the
            // privilege adjustments ordered: groups, gid, then uid.
            command.pre_exec(move || {
                if libc::setgroups(0, std::ptr::null()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::setgid(gid) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::setuid(uid) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
}

#[cfg(not(all(
    unix,
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "dragonfly",
    ),
)))]
fn apply_noop(_payload_path: &Path, _command: &mut Command) -> BootstrapResult<()> {
    info!(
        target: LOG_TARGET,
        "privilege drop unsupported on this platform; worker command left unchanged"
    );
    Ok(())
}

#[cfg(not(all(
    unix,
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "dragonfly",
    ),
)))]
fn apply_impl(payload_path: &Path, command: &mut Command) -> BootstrapResult<()> {
    apply_noop(payload_path, command)
}

cfg_privilege_drop! {
    /// Guard that restores the privilege-drop toggle when dropped.
    ///
    /// Obtain the guard through [`disable_privilege_drop_for_tests`] when
    /// temporarily bypassing demotion during integration tests; dropping the guard
    /// re-enables the standard privilege enforcement automatically.
    #[cfg(any(test, doc, feature = "privileged-tests"))]
    #[derive(Debug)]
    pub(crate) struct PrivilegeDropGuard;

    #[cfg(any(test, doc, feature = "privileged-tests"))]
    impl Drop for PrivilegeDropGuard {
        fn drop(&mut self) {
            decrement_skip_privilege_drop();
        }
    }

    #[cfg(any(test, doc, feature = "privileged-tests"))]
    #[must_use]
    pub(crate) fn disable_privilege_drop_for_tests() -> PrivilegeDropGuard {
        SKIP_PRIVILEGE_DROP.fetch_add(1, Ordering::SeqCst);
        PrivilegeDropGuard
    }

    fn skip_privilege_drop_for_tests() -> bool {
        SKIP_PRIVILEGE_DROP.load(Ordering::SeqCst) > 0
    }

    /// Releases one guard's privilege-drop exemption from the shared counter.
    ///
    /// Concurrent updates retry against the latest observed value, so dropping
    /// one of two active guards leaves the other exemption in force. A guard
    /// must only be dropped when the counter is positive.
    #[cfg(any(test, doc, feature = "privileged-tests"))]
    fn decrement_skip_privilege_drop() {
        // A hand-rolled compare-exchange rather than `fetch_update`: the latter
        // is deprecated as of nightly-2026-10-23 and its replacement,
        // `try_update`, is only stable from Rust 1.95, above this crate's
        // declared MSRV. The loop gives the same guarantee — a decrement that
        // loses a race retries against the fresh value.
        decrement_counter(&SKIP_PRIVILEGE_DROP, || {});
    }

    /// Decrements a counter, running `after_load` once before the first exchange.
    ///
    /// For example, a counter at two becomes one after a successful call.
    /// The hook lets tests force competing calls to read the same initial value.
    #[cfg(any(test, doc, feature = "privileged-tests"))]
    fn decrement_counter(counter: &AtomicUsize, after_load: impl FnOnce()) {
        let mut current = counter.load(Ordering::SeqCst);
        after_load();
        loop {
            debug_assert!(
                current > 0,
                "PrivilegeDropGuard dropped with zero privilege-drop counter"
            );
            let next = current.saturating_sub(1);
            match counter.compare_exchange(
                current,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
    }
}

#[cfg(all(
    test,
    unix,
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "dragonfly",
    ),
))]
#[path = "privileges_tests.rs"]
mod tests;

#[cfg(all(
    test,
    unix,
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "dragonfly",
    ),
))]
#[path = "privileges_counter_tests.rs"]
mod counter_tests;
