//! Pseudo-terminal helper for the documented silent password read.
//!
//! `script(1)` supplies a terminal whose line discipline echoes typed input
//! unless the documented `read -s` disables echo. This helper waits for the
//! terminal to report that echo is off before typing, so the secrecy assertion
//! cannot pass or fail on a scheduling race. A negative test replaces the
//! silent read and proves that the wait detects a read which never disables
//! echo.

use std::{
    fs,
    io::{Read as _, Write as _},
    os::unix::fs::PermissionsExt as _,
    path::PathBuf,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::playbook::{Script, Secret, Stubs};

/// How long to wait for the documented read to disable terminal echo.
const ECHO_DEADLINE: Duration = Duration::from_secs(5);

/// The marker the composed block prints once the shell is running.
const READY: &[u8] = b"READY\r\n";

/// Runs `script` on a pseudo-terminal and types `typed` into the read.
///
/// The composed block prints `READY` before the documented fence. After that
/// marker, the helper polls the terminal until the fence's silent read turns
/// echo off, then types the password while echo is still disabled. A read that
/// never disables echo fails the bounded wait rather than racing the input.
///
/// # Panics
///
/// Panics when the block never signals `READY`, or when the fence never
/// disables terminal echo before [`ECHO_DEADLINE`].
pub(crate) fn run_in_pty(script: Script<'_>, typed: Secret<'_>, stubs: &Stubs) -> Output {
    let wrapper = write_wrapper(stubs);
    let tty_file = tty_path(stubs);

    let mut command = Command::new("script");
    command
        .args(["-q", "-e", "-c", script.text(), "/dev/null"])
        .env("SHELL", &wrapper)
        .env("PTY_TTY_FILE", &tty_file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    stubs.apply_env(&mut command);
    command.env_remove("PG_PASSWORD");
    command.env_remove("PGPASSWORD");
    let mut child = command.spawn().expect("invoke script(1)");

    let mut stdin = child.stdin.take().expect("script stdin is piped");
    let mut stdout = child.stdout.take().expect("script stdout is piped");
    let mut captured = Vec::new();
    let mut chunk = [0_u8; 128];
    while !captured.windows(READY.len()).any(|window| window == READY) {
        let read = stdout.read(&mut chunk).expect("read the pseudo-terminal");
        assert!(read > 0, "the documented block never signalled READY");
        captured.extend_from_slice(chunk.get(..read).expect("read is within the chunk"));
    }

    if !wait_for_silent_read(stubs, Instant::now() + ECHO_DEADLINE) {
        child.kill().expect("stop the pseudo-terminal child");
        child.wait().expect("reap the pseudo-terminal child");
        panic!("the documented read never disabled terminal echo");
    }

    writeln!(stdin, "{}", typed.value()).expect("type the password");
    drop(stdin);
    stdout
        .read_to_end(&mut captured)
        .expect("read the pseudo-terminal");

    let mut stderr = Vec::new();
    child
        .stderr
        .take()
        .expect("script stderr is piped")
        .read_to_end(&mut stderr)
        .expect("read script stderr");
    let status = child.wait().expect("wait for script(1)");

    Output {
        status,
        stdout: captured,
        stderr,
    }
}

/// Writes the wrapper that records its pseudo-terminal and execs Bash.
///
/// util-linux `script` runs its command with `execl`, which does not search
/// `PATH`, so `SHELL` must be an absolute path. The wrapper records the
/// terminal so the test can observe the line discipline rather than relying on
/// a fixed delay.
fn write_wrapper(stubs: &Stubs) -> PathBuf {
    let path = stubs.directory().join("shell");
    let script = concat!(
        "#!/usr/bin/env bash\n",
        "tty > \"$PTY_TTY_FILE\"\n",
        "exec bash \"$@\"\n",
    );
    fs::write(&path, script).expect("write the pty shell wrapper");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
        .expect("make the pty shell wrapper executable");
    path
}

/// Returns the file the wrapper writes its pseudo-terminal path to.
fn tty_path(stubs: &Stubs) -> PathBuf { stubs.directory().join("tty") }

/// Waits until the pseudo-terminal reports that echo is disabled.
fn wait_for_silent_read(stubs: &Stubs, deadline: Instant) -> bool {
    loop {
        if echo_is_disabled(stubs) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Returns whether the recorded terminal currently has echo disabled.
fn echo_is_disabled(stubs: &Stubs) -> bool {
    let Some(tty) = recorded_tty(stubs) else {
        return false;
    };
    let Ok(output) = Command::new("stty")
        .args(["-F", tty.as_str(), "-a"])
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .any(|flag| flag == "-echo")
}

/// Returns the pseudo-terminal recorded by the wrapper, once it exists.
fn recorded_tty(stubs: &Stubs) -> Option<String> {
    let recorded = fs::read_to_string(tty_path(stubs)).ok()?;
    let path = recorded.trim();
    if path.is_empty() {
        None
    } else {
        Some(path.to_owned())
    }
}
