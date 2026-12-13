//! Behavioural tests for the worker subprocess runner.
//!
//! These drive [`run`] against stand-in worker binaries (shell scripts)
//! while privilege dropping is disabled, so the orchestration, timeout, and
//! exit-handling branches are covered without root or a real worker.

use std::{os::unix::fs::PermissionsExt as _, time::Duration};

use camino::Utf8Path;
use color_eyre::eyre::{ensure, eyre};
use postgresql_embedded::Settings;
use serial_test::serial;

use super::*;
use crate::{cluster::WorkerOperation, error::BootstrapError};

fn write_script(dir: &Utf8Path, body: &str) -> BootstrapResult<camino::Utf8PathBuf> {
    let script = dir.join("fake_worker");
    std::fs::write(script.as_std_path(), body)
        .map_err(|err| BootstrapError::from(eyre!("write worker script: {err}")))?;
    let mut perms = std::fs::metadata(script.as_std_path())
        .map_err(|err| BootstrapError::from(eyre!("stat worker script: {err}")))?
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(script.as_std_path(), perms)
        .map_err(|err| BootstrapError::from(eyre!("chmod worker script: {err}")))?;
    Ok(script)
}

fn run_with_script(body: &str, timeout: Duration) -> BootstrapResult<()> {
    run_with_script_and_env(body, timeout, &[])
}

/// Runs a fake worker with the given environment overrides in its payload.
fn run_with_script_and_env(
    body: &str,
    timeout: Duration,
    env_vars: &[(String, Option<String>)],
) -> BootstrapResult<()> {
    let temp =
        tempfile::tempdir().map_err(|err| BootstrapError::from(eyre!("create temp dir: {err}")))?;
    let dir = Utf8Path::from_path(temp.path())
        .ok_or_else(|| BootstrapError::from(eyre!("temp dir path is not UTF-8")))?;
    let worker = write_script(dir, body)?;
    let settings = Settings::default();
    // Disable privilege dropping so the payload is not chowned to `nobody`,
    // which would require root.
    let _guard = disable_privilege_drop_for_tests();
    let args = WorkerRequestArgs {
        worker: &worker,
        settings: &settings,
        env_vars,
        operation: WorkerOperation::Setup,
        timeout,
    };
    run(&WorkerRequest::new(args))
}

// The privilege-drop toggle (`SKIP_PRIVILEGE_DROP`) is process-global, so every
// test that flips it shares the `privilege_drop_toggle` serial key to avoid
// racing the counter assertions in `worker_process::privileges`'s own tests.

#[test]
#[serial(privilege_drop_toggle)]
fn run_succeeds_when_worker_exits_zero() -> BootstrapResult<()> {
    run_with_script("#!/bin/sh\nexit 0\n", Duration::from_secs(30))
}

#[test]
#[serial(privilege_drop_toggle)]
fn run_surfaces_failure_output_when_worker_exits_nonzero() -> color_eyre::Result<()> {
    let err = run_with_script(
        "#!/bin/sh\necho boom-on-stderr 1>&2\nexit 3\n",
        Duration::from_secs(30),
    )
    .err()
    .ok_or_else(|| eyre!("non-zero exit should error"))?;
    ensure!(
        err.to_string().contains("boom-on-stderr"),
        "expected captured stderr in error, got: {err}"
    );
    Ok(())
}

#[test]
#[serial(privilege_drop_toggle)]
fn run_marks_a_transient_exit_as_a_typed_cause() -> color_eyre::Result<()> {
    // Exit 75 is the worker's transient-failure code. The parent must keep the
    // marker as a typed cause so the shared-cluster retry can recognise it;
    // a message-only wrap would hide the type and the retry would not fire.
    let code = crate::worker::TRANSIENT_EXIT_CODE;
    let err = run_with_script(
        &format!("#!/bin/sh\necho transient 1>&2\nexit {code}\n"),
        Duration::from_secs(30),
    )
    .err()
    .ok_or_else(|| eyre!("a transient exit should error"))?;
    ensure!(
        crate::test_support::bootstrap_retry::is_transient(&err),
        "a worker exit {code} must classify as transient, got: {err:?}"
    );
    Ok(())
}

#[test]
#[serial(privilege_drop_toggle)]
fn run_times_out_when_worker_runs_too_long() -> color_eyre::Result<()> {
    // The worker sleeps briefly; the timeout fires well before it exits.
    let err = run_with_script("#!/bin/sh\nsleep 2\n", Duration::from_millis(150))
        .err()
        .ok_or_else(|| eyre!("slow worker should time out"))?;
    ensure!(
        err.to_string().contains("timed out"),
        "expected timeout error, got: {err}"
    );
    // A parent-enforced timeout must classify as transient so the shared
    // cluster retries it.
    ensure!(
        crate::test_support::bootstrap_retry::is_transient(&err),
        "a worker timeout must be transient, got: {err:?}"
    );
    Ok(())
}

#[test]
#[serial(privilege_drop_toggle)]
fn run_classifies_a_plain_nonzero_exit_as_hard() -> color_eyre::Result<()> {
    // Exit 3 is neither success nor the transient code, so the failure must not
    // be retried.
    let err = run_with_script("#!/bin/sh\nexit 3\n", Duration::from_secs(30))
        .err()
        .ok_or_else(|| eyre!("a non-zero exit should error"))?;
    ensure!(
        !crate::test_support::bootstrap_retry::is_transient(&err),
        "exit 3 must be a hard failure, got: {err:?}"
    );
    Ok(())
}

#[test]
#[serial(privilege_drop_toggle)]
fn run_collects_output_larger_than_a_pipe_buffer() -> color_eyre::Result<()> {
    // A worker that fills an output pipe before exiting would block until the
    // parent drains it, and the parent only drains after the worker exits.
    // With file capture there is no pipe to fill.
    let err = run_with_script(
        concat!(
            "#!/bin/sh\n",
            "yes o | head -c 1048576\n",
            "yes e | head -c 1048576 1>&2\n",
            "exit 3\n",
        ),
        Duration::from_secs(30),
    )
    .err()
    .ok_or_else(|| eyre!("non-zero exit should error"))?;
    let message = err.to_string();
    ensure!(
        !message.contains("timed out"),
        "a worker writing past the pipe capacity must not time out: {message}"
    );
    ensure!(
        message.contains("truncated"),
        "large captured output must be truncated in the error: {message}"
    );
    Ok(())
}

#[test]
#[serial(privilege_drop_toggle)]
fn run_returns_while_a_grandchild_still_holds_the_captured_output() -> color_eyre::Result<()> {
    // A `Start` worker leaves the postmaster running, and on Windows that
    // grandchild inherits the worker's captured handles. Capturing into pipes
    // would block the parent until the grandchild exits; capturing into files
    // must not. The background `sleep` stands in for the postmaster.
    let started = std::time::Instant::now();
    run_with_script(
        "#!/bin/sh\necho started\nsleep 5 &\nexit 0\n",
        Duration::from_secs(30),
    )?;
    ensure!(
        started.elapsed() < Duration::from_secs(3),
        "reaping the worker waited for its grandchild: {:?}",
        started.elapsed()
    );
    Ok(())
}

#[test]
#[serial(privilege_drop_toggle)]
fn run_errors_when_worker_binary_is_missing() -> color_eyre::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir =
        Utf8Path::from_path(temp.path()).ok_or_else(|| eyre!("temp dir path is not UTF-8"))?;
    let worker = dir.join("does-not-exist");
    let settings = Settings::default();
    let env_vars: Vec<(String, Option<String>)> = Vec::new();
    let _guard = disable_privilege_drop_for_tests();
    let args = WorkerRequestArgs {
        worker: &worker,
        settings: &settings,
        env_vars: &env_vars,
        operation: WorkerOperation::Setup,
        timeout: Duration::from_secs(5),
    };
    let err = run(&WorkerRequest::new(args))
        .err()
        .ok_or_else(|| eyre!("missing binary should error"))?;
    ensure!(
        err.to_string().contains("spawn worker command"),
        "expected spawn error, got: {err}"
    );
    Ok(())
}

#[test]
#[serial(privilege_drop_toggle)]
fn run_forwards_environment_overrides_to_the_worker_payload() -> color_eyre::Result<()> {
    // The worker receives its environment in the payload JSON (`$2`), not as
    // process environment. A fake worker checks the payload carries both keys
    // *with their values* and writes the verdict to a marker file, so the test
    // fails if either override is dropped or its value is lost before
    // serialization.
    let temp = tempfile::tempdir()?;
    let marker = temp.path().join("payload-seen");
    let marker_str = marker.to_string_lossy().into_owned();
    let body = format!(
        concat!(
            "#!/bin/sh\n",
            "if grep -q '\"PGPASSFILE\",\"/tmp/pgpass\"' \"$2\" && ",
            "grep -q '\"TZ\",\"UTC\"' \"$2\"; then\n",
            "  echo ok > '{marker}'\n",
            "else\n",
            "  echo wrong > '{marker}'\n",
            "fi\n",
            "exit 0\n",
        ),
        marker = marker_str,
    );
    let env_vars = vec![
        ("PGPASSFILE".to_owned(), Some("/tmp/pgpass".to_owned())),
        ("TZ".to_owned(), Some("UTC".to_owned())),
    ];
    run_with_script_and_env(&body, Duration::from_secs(30), &env_vars)?;
    let seen = std::fs::read_to_string(&marker).map_err(|err| eyre!("read marker: {err}"))?;
    ensure!(
        seen.trim() == "ok",
        "payload did not carry both overrides: {seen:?}"
    );
    Ok(())
}

#[test]
#[serial(privilege_drop_toggle)]
fn run_kills_a_timed_out_worker_descendant() -> color_eyre::Result<()> {
    // A timed-out worker is killed as a process-group leader, so its
    // descendants (a stand-in for `initdb` or `pg_ctl`) die with it. A plain
    // `child.kill()` would leave the descendant running; this test fails then.
    let temp = tempfile::tempdir()?;
    let pidfile = temp.path().join("descendant.pid");
    let pidfile_str = pidfile.to_string_lossy().into_owned();
    // The background `sleep` inherits the worker's process group; the worker
    // records its PID and then blocks past the timeout.
    let body = format!(
        concat!(
            "#!/bin/sh\n",
            "sleep 30 &\n",
            "echo $! > '{pidfile}'\n",
            "wait\n",
        ),
        pidfile = pidfile_str,
    );
    let err = run_with_script(&body, Duration::from_millis(300))
        .err()
        .ok_or_else(|| eyre!("slow worker should time out"))?;
    ensure!(
        err.to_string().contains("timed out"),
        "expected timeout error, got: {err}"
    );

    let pid: u32 = std::fs::read_to_string(&pidfile)
        .map_err(|read_err| eyre!("read descendant pid: {read_err}"))?
        .trim()
        .parse()
        .map_err(|parse_err| eyre!("parse descendant pid: {parse_err}"))?;
    ensure!(
        descendant_is_gone(pid),
        "descendant {pid} survived the timeout"
    );
    Ok(())
}

/// Whether `pid` is no longer running, polling briefly for the kill to take
/// effect.
///
/// A successful `kill(pid, 0)` proves the process exists, not that it runs: a
/// killed-but-not-yet-reaped descendant is a zombie, and signalling it still
/// succeeds. Treat the `Z` state as gone, so a zombie does not mask a
/// successful kill, and reserve "still running" for a live state.
#[cfg(unix)]
fn descendant_is_gone(pid: u32) -> bool {
    use nix::{errno::Errno, sys::signal::kill, unistd::Pid};

    let target = Pid::from_raw(i32::try_from(pid).unwrap_or(i32::MAX));
    for _ in 0..40 {
        match kill(target, None) {
            Err(Errno::ESRCH) => return true,
            Ok(()) if process_is_zombie(pid) => return true,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Whether `/proc/<pid>/stat` reports the `Z` (zombie) state on Linux.
#[cfg(target_os = "linux")]
fn process_is_zombie(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| stat.rsplit(')').next().map(str::to_owned))
        .and_then(|rest| rest.split_whitespace().next().map(str::to_owned))
        .is_some_and(|state| state == "Z")
}

/// On non-Linux Unix there is no `/proc`, so the `ESRCH` check is the sole
/// signal and a zombie is treated as still present.
#[cfg(all(unix, not(target_os = "linux")))]
fn process_is_zombie(_pid: u32) -> bool { false }
