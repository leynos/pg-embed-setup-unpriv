//! Helpers for the root-playbook password guard tests.
//!
//! The playbook asks the reader to supply a strong, unique password without
//! echoing it, refuses an unset or empty value, and never embeds a known
//! password in a copy-pastable recipe. These helpers extract the documented
//! fences and run them against stub commands, so each guard test asserts the
//! same contract. Nothing here prints a secret.

use std::{
    fs,
    io::Write as _,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
#[cfg(target_os = "linux")]
use std::{io::Read as _, thread, time::Duration};

/// The playbook these helpers read.
pub(crate) const PLAYBOOK: &str = include_str!("../../docs/testing-playbook-root.md");

/// A password used by the guard tests.
#[derive(Clone, Copy)]
pub(crate) struct Secret<'a>(&'a str);

impl<'a> Secret<'a> {
    /// The value handed to the shell.
    pub(crate) const fn value(self) -> &'a str { self.0 }
}

/// A documented Bash fence.
#[derive(Clone, Copy)]
pub(crate) struct Script<'a>(pub(crate) &'a str);

impl<'a> Script<'a> {
    /// The fence text handed to Bash.
    pub(crate) const fn text(self) -> &'a str { self.0 }
}

/// A diagnostic label for an assertion.
#[derive(Clone, Copy)]
pub(crate) struct Context<'a>(pub(crate) &'a str);

impl<'a> Context<'a> {
    /// The label itself.
    pub(crate) const fn text(self) -> &'a str { self.0 }
}

/// A marker that identifies a documented fence.
#[derive(Clone, Copy)]
struct Marker(&'static str);

impl Marker {
    const fn text(self) -> &'static str { self.0 }
}

/// The guard marker shared by both setup fences.
const GUARD_MARKER: Marker = Marker("[ -z \"${PG_PASSWORD:+set}\" ]");
/// The guard marker of the `psql` fence.
const PSQL_GUARD_MARKER: Marker = Marker("[ -z \"${PGPASSWORD:+set}\" ]");
/// The diagnostic the setup guard must print.
pub(crate) const MISSING_MESSAGE: &str = "PG_PASSWORD is unset or empty";
/// The diagnostic the `psql` guard must print.
pub(crate) const MISSING_PSQL_MESSAGE: &str = "PGPASSWORD is unset or empty";
/// The command that keeps a cluster alive.
pub(crate) const EXAMPLE_MARKER: &str = "--example root_playbook_cluster";
/// The setup-only command.
pub(crate) const SETUP_MARKER: &str = "--bin pg_embedded_setup_unpriv";
/// The password the documented blocks must hand to their commands.
pub(crate) const SECRET: Secret<'static> = Secret("root-playbook-secret");
/// A password with the characters a careless read or echo would alter.
pub(crate) const TRICKY_SECRET: Secret<'static> = Secret("  spaced secret \\ with backslashes  ");

/// Returns every fenced Bash block that contains `marker`.
fn fences_containing(marker: Marker) -> Vec<Script<'static>> {
    PLAYBOOK
        .split("```bash\n")
        .skip(1)
        .filter_map(|chunk| chunk.split("```").next())
        .filter(|block| block.contains(marker.text()))
        .map(Script)
        .collect()
}

/// Extracts the two guarded setup fences.
pub(crate) fn setup_fences() -> Vec<Script<'static>> {
    let fences = fences_containing(GUARD_MARKER);
    assert_eq!(
        fences.len(),
        2,
        "expected the full-bootstrap and incremental setup fences, found {}",
        fences.len(),
    );
    for fence in &fences {
        let commands = usize::from(fence.text().contains(EXAMPLE_MARKER))
            + usize::from(fence.text().contains(SETUP_MARKER));
        assert_eq!(
            commands, 1,
            "each setup fence must guard exactly one documented command",
        );
    }
    fences
}

/// Extracts the guarded `psql` fence.
pub(crate) fn psql_fence() -> Script<'static> {
    let fences = fences_containing(PSQL_GUARD_MARKER);
    assert_eq!(
        fences.len(),
        1,
        "expected one guarded psql fence, found {}",
        fences.len(),
    );
    fences
        .first()
        .copied()
        .expect("the playbook contains a guarded psql fence")
}

/// The documented command a setup fence guards.
pub(crate) fn guarded_command(fence: Script<'_>) -> &'static str {
    if fence.text().contains(EXAMPLE_MARKER) {
        EXAMPLE_MARKER
    } else {
        SETUP_MARKER
    }
}

/// Stub commands installed ahead of the real ones on `PATH`.
pub(crate) struct Stubs {
    /// Keeps the temporary directory alive for the stubs' lifetime.
    _directory: tempfile::TempDir,
    /// The directory holding the stub executables.
    bin: PathBuf,
    /// The file a stub writes the inherited password to.
    capture: PathBuf,
    /// The file a stub appends its arguments to.
    calls: PathBuf,
}

impl Stubs {
    /// Creates a stub for each command name.
    pub(crate) fn new(commands: &[&str]) -> Self {
        let directory = tempfile::TempDir::new().expect("create the stub directory");
        let bin = directory.path().join("bin");
        fs::create_dir(&bin).expect("create the stub bin directory");
        let capture = directory.path().join("capture");
        let calls = directory.path().join("calls");
        for name in commands {
            write_stub(&bin.join(name));
        }
        Self {
            _directory: directory,
            bin,
            capture,
            calls,
        }
    }

    /// Builds a Bash command for `script` with the stubs ahead on `PATH`.
    pub(crate) fn command(&self, script: Script<'_>) -> Command { self.command_with(&[], script) }

    /// Builds a traced Bash command for `script`.
    pub(crate) fn traced_command(&self, script: Script<'_>) -> Command {
        self.command_with(&["-x"], script)
    }

    /// Builds the stub-first `PATH` for a child process.
    pub(crate) fn path(&self) -> std::ffi::OsString {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let paths = std::iter::once(self.bin.clone()).chain(std::env::split_paths(&inherited));
        std::env::join_paths(paths).expect("join the stub and inherited PATH entries")
    }

    /// Returns the password the last stub invocation inherited.
    pub(crate) fn captured(&self) -> Option<String> { fs::read_to_string(&self.capture).ok() }

    /// Returns the arguments of every stub invocation.
    pub(crate) fn calls(&self) -> Option<String> { fs::read_to_string(&self.calls).ok() }

    /// Builds a Bash command with `options` before `-c`.
    fn command_with(&self, options: &[&str], script: Script<'_>) -> Command {
        let mut command = Command::new("bash");
        command.args(options).arg("-c").arg(script.text());
        command.env("PATH", self.path());
        command.env("STUB_CAPTURE", &self.capture);
        command.env("STUB_CALLS", &self.calls);
        // Only the documented read and export may give a command a password.
        command.env_remove("PG_PASSWORD");
        command.env_remove("PGPASSWORD");
        command
    }
}

/// Writes the shared stub body and marks it executable.
fn write_stub(path: &Path) {
    let script = concat!(
        "#!/usr/bin/env bash\n",
        "printf '%s\\n' \"$*\" >> \"$STUB_CALLS\"\n",
        "printf '%s' \"${PG_PASSWORD-}${PGPASSWORD-}\" > \"$STUB_CAPTURE\"\n",
    );
    fs::write(path, script).expect("write the stub");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("make the stub executable");
}

/// Runs `command`, feeding `input` to standard input when supplied.
pub(crate) fn run_command(mut command: Command, input: Option<&str>) -> Output {
    match input {
        Some(text) => {
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = command.spawn().expect("spawn bash");
            child
                .stdin
                .take()
                .expect("bash stdin is piped")
                .write_all(text.as_bytes())
                .expect("write bash stdin");
            child.wait_with_output().expect("collect bash output")
        }
        None => command
            .stdin(Stdio::null())
            .output()
            .expect("run bash without input"),
    }
}

/// Runs `script` with the stubs ahead on `PATH`.
pub(crate) fn run(script: Script<'_>, input: Option<&str>, stubs: &Stubs) -> Output {
    run_command(stubs.command(script), input)
}

/// Splits an output's captured streams into lossy text.
pub(crate) fn streams(output: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Asserts that neither captured stream printed `secret`.
pub(crate) fn assert_hides(output: &Output, secret: Secret<'_>, context: Context<'_>) {
    let (stdout, stderr) = streams(output);
    assert!(
        !stdout.contains(secret.value()) && !stderr.contains(secret.value()),
        "{}: the password was printed:\n{stdout}\n{stderr}",
        context.text(),
    );
}

/// Resolves an absolute Bash path for `script -c`.
///
/// util-linux `script` runs its command with `execl(shell, shell, "-c", ...)`,
/// which does not search `PATH`, so the child needs an absolute interpreter
/// path. The inherited `SHELL` may name a shell without `read -s`, such as
/// dash, so resolve Bash from `PATH` instead.
#[cfg(target_os = "linux")]
fn bash_path() -> PathBuf {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&inherited)
        .map(|directory| directory.join("bash"))
        .find(|candidate| is_executable(candidate))
        .unwrap_or_else(|| PathBuf::from("/bin/bash"))
}

/// Returns whether `path` names an executable regular file.
#[cfg(target_os = "linux")]
fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// The marker the pseudo-terminal block prints once the shell is running.
#[cfg(target_os = "linux")]
const READY: &[u8] = b"READY\r\n";

/// Runs `script` on a pseudo-terminal and types `typed` into the read.
///
/// `script(1)` supplies the terminal whose line discipline echoes input unless
/// `-s` turns echo off. The composed block prints `READY` before the
/// documented fence; waiting for that and pausing keeps typed input from
/// echoing during shell start-up.
#[cfg(target_os = "linux")]
pub(crate) fn run_in_pty(script: Script<'_>, typed: Secret<'_>, stubs: &Stubs) -> Output {
    let mut child = Command::new("script")
        .args(["-q", "-e", "-c", script.text(), "/dev/null"])
        .env("SHELL", bash_path())
        .env("PATH", stubs.path())
        .env("STUB_CAPTURE", &stubs.capture)
        .env("STUB_CALLS", &stubs.calls)
        .env_remove("PG_PASSWORD")
        .env_remove("PGPASSWORD")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("invoke script(1)");

    let mut stdin = child.stdin.take().expect("script stdin is piped");
    let mut stdout = child.stdout.take().expect("script stdout is piped");
    let mut captured = Vec::new();
    let mut chunk = [0_u8; 128];
    while !captured.windows(READY.len()).any(|window| window == READY) {
        let read = stdout.read(&mut chunk).expect("read the pseudo-terminal");
        assert!(read > 0, "the documented block never signalled READY");
        captured.extend_from_slice(chunk.get(..read).expect("read is within the chunk"));
    }
    thread::sleep(Duration::from_millis(200));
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
