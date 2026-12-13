//! The watcher stops a server only after its owner's slot lock is released,
//! and only a process that is provably this slot's `postgres`.
//!
//! The owner is stood in for by a lock this test holds and then drops, which is
//! what the kernel does when a real owner dies. The "server" is a copy of
//! `sleep` named `postgres`, run in the data directory, so `/proc/<pid>/comm` and
//! `/proc/<pid>/cwd` read as a postmaster's do. It is `sleep` and not a shell
//! because a non-interactive bash ignores `SIGQUIT`, the signal a postmaster is
//! stopped with, so a shell stand-in would survive a watcher that worked.

use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};

use color_eyre::eyre::{Result, ensure, eyre};
use fs4::FileExt;

use super::spawn_watcher;

/// A slot stand-in: a data directory, its lock file held by the "owner", and a
/// directory holding the renamed shell.
struct Slot {
    _root: tempfile::TempDir,
    data_dir: PathBuf,
    lock: PathBuf,
    owner: Option<File>,
}

impl Slot {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let data_dir = root.path().join("cluster");
        std::fs::create_dir(&data_dir)?;
        let lock = root.path().join("cluster.lock");
        let owner = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock)?;
        FileExt::lock(&owner)?;
        Ok(Self {
            _root: root,
            data_dir,
            lock,
            owner: Some(owner),
        })
    }

    /// Releases the lock, as the kernel does when the owner dies.
    fn owner_dies(&mut self) { self.owner = None; }

    fn name_pid_file(&self, pid: u32) -> Result<()> {
        std::fs::write(self.data_dir.join("postmaster.pid"), format!("{pid}\n"))?;
        Ok(())
    }
}

/// A long-lived child, killed and reaped on drop.
struct Stand(Child);

impl Drop for Stand {
    fn drop(&mut self) {
        let _killed = self.0.kill();
        let _reaped = self.0.wait();
    }
}

/// Finds `sleep` on `PATH`, so a host that keeps it elsewhere than `/usr/bin`
/// (NixOS, Guix, a minimal container) still runs these tests.
fn sleep_on_path() -> Result<PathBuf> {
    let paths = std::env::var_os("PATH").ok_or_else(|| eyre!("PATH is not set"))?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join("sleep"))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| eyre!("no `sleep` binary on PATH"))
}

/// Starts `<name>` (a copy of `sleep`) in `cwd`.
///
/// A shell would do, but a non-interactive bash ignores `SIGQUIT`, which is the
/// signal a postmaster is stopped with; `sleep` takes it as a server does.
fn stand_in(name: &str, cwd: &Path, holder: &Path) -> Result<Stand> {
    let binary = holder.join(name);
    if !binary.exists() {
        std::fs::copy(sleep_on_path()?, &binary)?;
    }
    let child = Command::new(&binary).arg("600").current_dir(cwd).spawn()?;
    let stand = Stand(child);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let comm =
            std::fs::read_to_string(format!("/proc/{}/comm", stand.0.id())).unwrap_or_default();
        if comm.trim() == name {
            return Ok(stand);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err(eyre!("the stand-in never exec'd as {name}"))
}

fn wait_exit(child: &mut Child, within: Duration) -> Result<Option<std::process::ExitStatus>> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(None)
}

const WAIT: Duration = Duration::from_secs(20);

/// Returns whether the kernel lists `pid` as blocked waiting for a file lock.
///
/// `/proc/locks` marks a waiter with `->` after the entry's index and names the
/// waiting process after the lock's mode (`READ` or `WRITE`).
fn is_blocked_on_a_lock(pid: u32) -> Result<bool> {
    let locks = std::fs::read_to_string("/proc/locks")?;
    Ok(locks
        .lines()
        .filter(|line| line.contains("->"))
        .filter_map(|line| {
            line.split_whitespace()
                .skip_while(|word| !matches!(*word, "READ" | "WRITE"))
                .nth(1)
        })
        .any(|word| word.parse() == Ok(pid)))
}

/// Waits until the kernel shows `pid` queued behind the owner's lock, so a test
/// that the watcher does nothing while the lock is held does not rest on a fixed
/// sleep.
fn wait_until_blocked_on_a_lock(pid: u32) -> Result<()> {
    let deadline = Instant::now() + WAIT;
    while !is_blocked_on_a_lock(pid)? {
        ensure!(
            Instant::now() < deadline,
            "the watcher never queued on the lock"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

/// How long a process that must survive is watched after the watcher has
/// ended: a signal takes a moment to end its target, so an immediate look
/// would pass a watcher that had just sent one.
const SETTLE: Duration = Duration::from_millis(500);

/// While the owner holds the slot lock the watcher does nothing, even to a
/// server that is provably this slot's; once the lock is released it sends the
/// signal.
#[test]
fn a_matching_server_is_signalled_only_after_the_owner_dies() -> Result<()> {
    let mut slot = Slot::new()?;
    let holder = tempfile::tempdir()?;
    let mut server = stand_in("postgres", &slot.data_dir, holder.path())?;
    slot.name_pid_file(server.0.id())?;
    let mut watcher = spawn_watcher(&slot.lock, &slot.data_dir)?;

    assert_watcher_waits_for_the_owner(&mut server, &mut watcher)?;

    slot.owner_dies();

    assert_server_ends_by_sigquit(&mut server, &mut watcher)
}

/// Requires the watcher to be queued on the owner's lock with both processes still alive.
fn assert_watcher_waits_for_the_owner(server: &mut Stand, watcher: &mut Child) -> Result<()> {
    wait_until_blocked_on_a_lock(watcher.id())?;
    ensure!(
        server.0.try_wait()?.is_none() && watcher.try_wait()?.is_none(),
        "the watcher must wait for the owner's lock"
    );
    Ok(())
}

/// Requires the watcher to end after acting and the server to end by `SIGQUIT`.
fn assert_server_ends_by_sigquit(server: &mut Stand, watcher: &mut Child) -> Result<()> {
    ensure!(
        wait_exit(watcher, WAIT)?.is_some(),
        "the watcher ends once it has acted"
    );
    let status = wait_exit(&mut server.0, WAIT)?
        .ok_or_else(|| eyre!("the matching server was not signalled"))?;
    ensure!(
        std::os::unix::process::ExitStatusExt::signal(&status) == Some(libc::SIGQUIT),
        "the server must end by SIGQUIT, as pg_ctl stop -m immediate does: {status:?}"
    );
    Ok(())
}

/// A live process the pid file names survives when it is not this slot's
/// `postgres`: one not called `postgres`, or a `postgres` serving another
/// directory, as a recycled PID would be.
#[rstest::rstest]
#[case::not_named_postgres("bystander", false)]
#[case::postgres_elsewhere("postgres", true)]
fn a_live_process_that_is_not_this_slots_postgres_survives(
    #[case] name: &str,
    #[case] elsewhere: bool,
) -> Result<()> {
    let mut slot = Slot::new()?;
    let holder = tempfile::tempdir()?;
    let other_dir = tempfile::tempdir()?;
    let cwd = if elsewhere {
        other_dir.path()
    } else {
        &slot.data_dir
    };
    let mut process = stand_in(name, cwd, holder.path())?;
    slot.name_pid_file(process.0.id())?;
    let mut watcher = spawn_watcher(&slot.lock, &slot.data_dir)?;

    slot.owner_dies();

    ensure!(wait_exit(&mut watcher, WAIT)?.is_some(), "the watcher ends");
    ensure!(
        wait_exit(&mut process.0, SETTLE)?.is_none(),
        "{name} (elsewhere: {elsewhere}) must not be signalled"
    );
    Ok(())
}

/// With no `postmaster.pid`, the normal teardown case, or a garbage one, the
/// watcher ends without acting.
#[rstest::rstest]
#[case::absent(None)]
#[case::garbage(Some("not a pid\n"))]
fn a_missing_or_garbage_pid_file_ends_quietly(#[case] contents: Option<&str>) -> Result<()> {
    let mut slot = Slot::new()?;
    if let Some(text) = contents {
        std::fs::write(slot.data_dir.join("postmaster.pid"), text)?;
    }
    let mut watcher = spawn_watcher(&slot.lock, &slot.data_dir)?;
    slot.owner_dies();
    let status = wait_exit(&mut watcher, WAIT)?.ok_or_else(|| eyre!("watcher did not end"))?;
    ensure!(status.success(), "the watcher ends cleanly: {status:?}");
    Ok(())
}

/// A cluster stopped normally ends its watcher, which then cannot act on
/// the server it was guarding: a later owner death signals nothing.
#[test]
fn a_released_watcher_no_longer_acts_on_owner_death() -> Result<()> {
    use super::{release_watcher, watch_slot_owner};

    let mut slot = Slot::new()?;
    let holder = tempfile::tempdir()?;
    let mut server = stand_in("postgres", &slot.data_dir, holder.path())?;
    slot.name_pid_file(server.0.id())?;
    ensure!(watch_slot_owner(&slot.data_dir), "a slot gets a watcher");

    ensure!(release_watcher(&slot.data_dir), "the watcher is released");
    ensure!(
        !release_watcher(&slot.data_dir),
        "a second release finds nothing"
    );
    slot.owner_dies();

    ensure!(
        wait_exit(&mut server.0, SETTLE)?.is_none(),
        "a released watcher must not signal the server"
    );
    Ok(())
}

/// The watcher inherits nothing from this process but its three standard
/// streams, which are `/dev/null`, and the slot's lock file it waits on.
///
/// A descriptor leaked into a detached process outlives its owner for as long
/// as the watcher waits, so a pipe or file the owner holds would be kept open
/// by it. The check waits until `flock` opens the held slot lock, then reads
/// `/proc/<pid>/fd`. Waiting for the lock rather than the process name ensures
/// that the dynamic loader has finished opening its temporary descriptors.
#[test]
fn the_watcher_inherits_only_dev_null_and_the_lock_file() -> Result<()> {
    let slot = Slot::new()?;
    // A pipe without close-on-exec, as a test harness gives its test process:
    // a plain `pipe(2)` leaves both ends inheritable, so a watcher that did not
    // close them would hold the pipe open.
    let (_read_end, _write_end) = nix::unistd::pipe()?;
    let mut watcher = Stand(spawn_watcher(&slot.lock, &slot.data_dir)?);
    let pid = watcher.0.id();
    let lock = std::fs::canonicalize(&slot.lock)?;
    wait_for_watcher_lock(pid, &lock)?;
    let mut leaked = Vec::new();
    for entry in std::fs::read_dir(format!("/proc/{pid}/fd"))? {
        let target = std::fs::read_link(entry?.path())?;
        if target != Path::new("/dev/null") && target != lock {
            leaked.push(target);
        }
    }
    watcher.0.kill()?;
    watcher.0.wait()?;
    ensure!(
        leaked.is_empty(),
        "descriptors leaked into the watcher: {leaked:?}"
    );
    Ok(())
}

/// Waits until the watcher has opened the held lock after its dynamic loader.
fn wait_for_watcher_lock(pid: u32, lock: &Path) -> Result<()> {
    let deadline = Instant::now() + WAIT;
    loop {
        let descriptors = std::fs::read_dir(format!("/proc/{pid}/fd"))?;
        for entry_result in descriptors {
            let entry = entry_result?;
            if std::fs::read_link(entry.path()).is_ok_and(|target| target == lock) {
                return Ok(());
            }
        }
        ensure!(
            Instant::now() < deadline,
            "the watcher never opened the lock"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A program that cannot be executed is a spawn error, not a watcher that
/// never ran: marking descriptors close-on-exec must leave the pipe `std` uses
/// to report an `exec` failure intact, or `spawn` would return a `Child` for a
/// process that never started.
#[test]
fn a_program_that_cannot_exec_is_a_spawn_error() -> Result<()> {
    let slot = Slot::new()?;
    let outcome = super::spawn_with("pg-embed-no-such-program", &slot.lock, &slot.data_dir);
    let Err(err) = outcome else {
        return Err(eyre!("a missing program must not spawn"));
    };
    ensure!(
        err.kind() == std::io::ErrorKind::NotFound,
        "expected NotFound, got {err:?}"
    );
    Ok(())
}

/// Only `off` turns the watcher off, whatever else the variable holds.
#[rstest::rstest]
#[case::off(Some("off"), true)]
#[case::unset(None, false)]
#[case::on(Some("on"), false)]
#[case::empty(Some(""), false)]
fn only_the_value_off_disables_the_watcher(#[case] value: Option<&str>, #[case] disabled: bool) {
    let lookup = |key: &str| {
        (key == super::OPT_OUT_VAR)
            .then(|| value.map(std::ffi::OsString::from))
            .flatten()
    };
    assert_eq!(super::is_disabled(lookup), disabled);
}

/// Registering a second watcher for a directory ends the first instead of
/// dropping its handle, which would leave it waiting for the process to exit.
#[test]
fn a_replaced_watcher_is_ended() -> Result<()> {
    let slot = Slot::new()?;
    let first = spawn_watcher(&slot.lock, &slot.data_dir)?;
    let first_pid = first.id();
    super::registry::register(&slot.data_dir, first);
    let second = spawn_watcher(&slot.lock, &slot.data_dir)?;
    super::registry::register(&slot.data_dir, second);

    let gone = !Path::new(&format!("/proc/{first_pid}")).exists();
    release_watcher_for_test(&slot.data_dir);
    ensure!(
        gone,
        "the replaced watcher (pid {first_pid}) must be killed and reaped"
    );
    Ok(())
}

#[path = "orphan_watch_metrics_tests.rs"]
mod metrics;

/// Ends any watcher left registered for `data_dir`, so a failed assertion does
/// not leave one waiting for the test process to exit.
fn release_watcher_for_test(data_dir: &Path) { let _released = super::release_watcher(data_dir); }

/// `PG_EMBED_ORPHAN_WATCHER=off` disables the watcher; an unset or other value
/// leaves it enabled.
#[test]
fn watcher_enabled_honours_the_opt_out_variable() {
    use ortho_config::MapEnv;

    let off = MapEnv::new().with_var(super::OPT_OUT_VAR, "off");
    assert!(
        !super::watcher_enabled(&off),
        "off must disable the watcher"
    );

    let unset = MapEnv::new();
    assert!(
        super::watcher_enabled(&unset),
        "unset must leave it enabled"
    );

    let other = MapEnv::new().with_var(super::OPT_OUT_VAR, "on");
    assert!(
        super::watcher_enabled(&other),
        "a value other than off must leave it enabled"
    );
}
