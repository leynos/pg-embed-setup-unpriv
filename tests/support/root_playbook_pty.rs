//! Pseudo-terminal helpers for the documented silent password read.
//!
//! `script(1)` supplies a terminal whose line discipline echoes typed input
//! unless the documented `read -s` disables echo. These helpers wait for the
//! terminal to report that echo is off before typing, so the secrecy assertion
//! cannot pass or fail on a scheduling race. A negative test replaces the
//! silent read and proves that the wait detects a read which never disables
//! echo. A second helper drives an interactive Bash shell, so a pasted fence
//! is exercised the way a reader runs it.

use std::{
    fs,
    io::{Read as _, Write as _},
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::{
    playbook::{Script, Secret},
    playbook_run::Stubs,
};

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
    let wrapper = write_wrapper(stubs, "shell", "exec bash \"$@\"");
    let mut child = spawn_script(stubs, &wrapper, script.text());
    let mut stdin = child.stdin.take().expect("script stdin is piped");
    let mut stdout = child.stdout.take().expect("script stdout is piped");
    let captured = read_until_ready(&mut stdout);

    wait_for_silent_read_or_stop(&mut child, stubs);
    writeln!(stdin, "{}", typed.value()).expect("type the password");
    drop(stdin);
    finish(child, stdout, captured)
}

/// Runs the password fence and command fence in an interactive Bash shell.
///
/// The wrapper execs `bash -i`, so the fences arrive through the terminal as
/// a paste would. The password fence is sent first and its silent read must
/// disable echo before the password is typed; the command fence then runs as a
/// separate paste. A combined paste would feed the next line to the read, so
/// the two fences are sent separately, matching the published steps.
///
/// # Panics
///
/// Panics when the shell never signals `READY`, or when the password fence
/// never disables terminal echo before [`ECHO_DEADLINE`].
pub(crate) fn run_interactive_pty(
    password: Script<'_>,
    command: Script<'_>,
    typed: Secret<'_>,
    stubs: &Stubs,
) -> Output {
    let wrapper = write_wrapper(
        stubs,
        "interactive-shell",
        "exec bash --noprofile --norc -i",
    );
    let mut child = spawn_script(stubs, &wrapper, ":");
    let mut stdin = child.stdin.take().expect("script stdin is piped");
    let mut stdout = child.stdout.take().expect("script stdout is piped");

    writeln!(stdin, "printf 'READY\\n'").expect("write the ready line");
    write!(stdin, "{}", password.text()).expect("write the password fence");
    stdin.flush().expect("flush the password fence");
    let captured = read_until_ready(&mut stdout);

    wait_for_silent_read_or_stop(&mut child, stubs);
    writeln!(stdin, "{}", typed.value()).expect("type the password");
    write!(stdin, "{}", command.text()).expect("write the command fence");
    writeln!(stdin, "exit").expect("leave the interactive shell");
    drop(stdin);
    finish(child, stdout, captured)
}

/// Spawns `script(1)` around `wrapper`, which runs `script`.
fn spawn_script(stubs: &Stubs, wrapper: &Path, script: &str) -> Child {
    let mut command = Command::new("script");
    command
        .args(["-q", "-e", "-c", script, "/dev/null"])
        .env("SHELL", wrapper)
        .env("PTY_TTY_FILE", tty_path(stubs))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    stubs.apply_env(&mut command);
    command.env_remove("PG_PASSWORD");
    command.env_remove("PGPASSWORD");
    command.spawn().expect("invoke script(1)")
}

/// Reads the pseudo-terminal until the composed block signals `READY`.
fn read_until_ready(stdout: &mut ChildStdout) -> Vec<u8> {
    let mut captured = Vec::new();
    let mut chunk = [0_u8; 128];
    while !captured.windows(READY.len()).any(|window| window == READY) {
        let read = stdout.read(&mut chunk).expect("read the pseudo-terminal");
        assert!(read > 0, "the documented block never signalled READY");
        captured.extend_from_slice(chunk.get(..read).expect("read is within the chunk"));
    }
    captured
}

/// Waits for the silent read, stopping the child when echo never turns off.
fn wait_for_silent_read_or_stop(child: &mut Child, stubs: &Stubs) {
    if !wait_for_silent_read(stubs, Instant::now() + ECHO_DEADLINE) {
        child.kill().expect("stop the pseudo-terminal child");
        child.wait().expect("reap the pseudo-terminal child");
        panic!("the documented read never disabled terminal echo");
    }
}

/// Reads the remaining output and reaps the child.
fn finish(mut child: Child, mut stdout: ChildStdout, mut captured: Vec<u8>) -> Output {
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

/// Writes a wrapper that records its pseudo-terminal and execs `exec_line`.
///
/// util-linux `script` runs its command with `execl`, which does not search
/// `PATH`, so `SHELL` must be an absolute path. The wrapper records the
/// terminal so the test can observe the line discipline rather than relying on
/// a fixed delay.
fn write_wrapper(stubs: &Stubs, name: &str, exec_line: &str) -> PathBuf {
    let path = stubs.directory().join(name);
    let script = format!("#!/usr/bin/env bash\ntty > \"$PTY_TTY_FILE\"\n{exec_line}\n");
    fs::write(&path, script).expect("write the pty shell wrapper");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
        .expect("make the pty shell wrapper executable");
    path
}

/// Returns the file the wrapper writes its pseudo-terminal path to.
fn tty_path(stubs: &Stubs) -> PathBuf { stubs.directory().join("tty") }

/// Waits until the pseudo-terminal enters the silent canonical read.
fn wait_for_silent_read(stubs: &Stubs, deadline: Instant) -> bool {
    loop {
        if read_is_silent(stubs) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Returns whether the recorded terminal is in the silent canonical read.
///
/// Readline also disables echo while it prepares the prompt, but it clears
/// ICANON as well. The documented `read -s` keeps canonical mode, so both
/// `-echo` and `icanon` must be present before the password is typed.
fn read_is_silent(stubs: &Stubs) -> bool {
    let Some(tty) = recorded_tty(stubs) else {
        return false;
    };
    let Ok(output) = Command::new("stty")
        .args(["-F", tty.as_str(), "-a"])
        .output()
    else {
        return false;
    };
    let rendered = String::from_utf8_lossy(&output.stdout);
    let flags: Vec<&str> = rendered.split_whitespace().collect();
    flags.contains(&"-echo") && flags.contains(&"icanon")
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
