//! Stub runners and assertions for the root-playbook guard tests.
//!
//! Each run installs the named commands ahead of the real ones on `PATH` and
//! records the password and arguments every invocation receives. Failure
//! diagnostics redact the password.

use std::{
    fs,
    io::Write as _,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use super::playbook::{Context, PasswordVariable, Script, Secret};

/// Stub commands installed ahead of the real ones on `PATH`.
pub(crate) struct Stubs {
    /// Keeps the temporary directory alive for the stubs' lifetime.
    tempdir: tempfile::TempDir,
    /// The file a stub writes the inherited password to.
    capture: PathBuf,
    /// The file a stub appends its arguments to.
    calls: PathBuf,
}

impl Stubs {
    /// Creates a stub for each command name.
    pub(crate) fn new(commands: &[&str]) -> Self {
        let tempdir = tempfile::TempDir::new().expect("create the stub directory");
        let bin = tempdir.path().join("bin");
        fs::create_dir(&bin).expect("create the stub bin directory");
        let capture = tempdir.path().join("capture");
        let calls = tempdir.path().join("calls");
        for name in commands {
            write_stub(&bin.join(name));
        }
        Self {
            tempdir,
            capture,
            calls,
        }
    }

    /// Builds a Bash command for `script` with the stubs ahead on `PATH`.
    pub(crate) fn command(&self, script: Script<'_>) -> Command { self.command_with(&[], script) }

    /// Builds a traced Bash command for `script`.
    ///
    /// `PS4` expands both password variables, so a fence that leaves tracing
    /// enabled after the read prints the secret into the trace. The assignment
    /// runs inside the shell because Bash does not inherit `PS4` from the
    /// environment when it runs as root.
    pub(crate) fn traced_command(&self, script: Script<'_>) -> Command {
        let traced = format!(
            "PS4='+ ${{PG_PASSWORD-}} ${{PGPASSWORD-}} '\n{}",
            script.text(),
        );
        self.command_with(&["-x"], Script(&traced))
    }

    /// Builds the stub-first `PATH` for a child process.
    pub(crate) fn path(&self) -> std::ffi::OsString {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let paths = std::iter::once(self.tempdir.path().join("bin"))
            .chain(std::env::split_paths(&inherited));
        std::env::join_paths(paths).expect("join the stub and inherited PATH entries")
    }

    /// Applies the stub-first environment to `command`.
    pub(crate) fn apply_env(&self, command: &mut Command) {
        command.env("PATH", self.path());
        command.env("STUB_CAPTURE", &self.capture);
        command.env("STUB_CALLS", &self.calls);
    }

    /// Returns the password each stub invocation inherited, one per line.
    pub(crate) fn captured(&self) -> Option<String> { fs::read_to_string(&self.capture).ok() }

    /// Returns the arguments of every stub invocation.
    pub(crate) fn calls(&self) -> Option<String> { fs::read_to_string(&self.calls).ok() }

    /// Returns the stub directory for the pseudo-terminal harness.
    #[cfg(target_os = "linux")]
    pub(crate) fn directory(&self) -> &Path { self.tempdir.path() }

    /// Builds a Bash command with `options` before `-c`.
    fn command_with(&self, options: &[&str], script: Script<'_>) -> Command {
        let mut command = Command::new("bash");
        command.args(options).arg("-c").arg(script.text());
        self.apply_env(&mut command);
        // Only the documented read and export may give a command a password.
        command.env_remove("PG_PASSWORD");
        command.env_remove("PGPASSWORD");
        // A startup file must not change tracing or the prompt variable.
        command.env_remove("BASH_ENV");
        command.env_remove("ENV");
        command
    }
}

/// Writes the shared stub body and marks it executable.
fn write_stub(path: &Path) {
    let script = concat!(
        "#!/usr/bin/env bash\n",
        "printf '%s\\n' \"$*\" >> \"$STUB_CALLS\"\n",
        "printf 'PG_PASSWORD=%s\\tPGPASSWORD=%s\\n' \"${PG_PASSWORD-}\" \"${PGPASSWORD-}\" \\\n",
        "    >> \"$STUB_CAPTURE\"\n",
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

/// Replaces `secret` in `text` so failure diagnostics never print it.
pub(crate) fn redact(text: &str, secret: Secret<'_>) -> String {
    text.replace(secret.value(), "[REDACTED]")
}

/// Asserts that neither captured stream printed `secret`.
pub(crate) fn assert_hides(output: &Output, secret: Secret<'_>, context: Context<'_>) {
    let (stdout, stderr) = streams(output);
    assert!(
        !stdout.contains(secret.value()) && !stderr.contains(secret.value()),
        "{}: the password was printed:\n{}\n{}",
        context.text(),
        redact(&stdout, secret),
        redact(&stderr, secret),
    );
}

/// Splits a stub capture line into the `PG_PASSWORD` and `PGPASSWORD` values.
fn split_capture(line: &str) -> Option<(&str, &str)> {
    let (first, second) = line.split_once('\t')?;
    Some((
        first.strip_prefix("PG_PASSWORD=")?,
        second.strip_prefix("PGPASSWORD=")?,
    ))
}

/// Asserts every stub invocation received `secret` through `variable` only.
///
/// The two variables are captured separately so a fence that exported the
/// wrong one cannot satisfy the test by coincidence.
pub(crate) fn assert_captured(
    stubs: &Stubs,
    secret: Secret<'_>,
    variable: PasswordVariable,
    context: Context<'_>,
) {
    let captured = stubs.captured();
    let lines: Vec<&str> = captured.as_deref().unwrap_or_default().lines().collect();
    assert!(
        !lines.is_empty(),
        "{}: no stub invocation was captured",
        context.text(),
    );
    for line in lines {
        let Some((setup_value, psql_value)) = split_capture(line) else {
            panic!(
                "{}: malformed capture line: {}",
                context.text(),
                redact(line, secret),
            );
        };
        let (expected, forbidden) = match variable {
            PasswordVariable::Setup => (setup_value, psql_value),
            PasswordVariable::Psql => (psql_value, setup_value),
        };
        assert!(
            expected == secret.value(),
            "{}: a command did not receive the password through {}: {}",
            context.text(),
            variable.expected(),
            redact(line, secret),
        );
        assert!(
            forbidden.is_empty(),
            "{}: a command received a value through {}: {}",
            context.text(),
            variable.forbidden(),
            redact(line, secret),
        );
    }
}

#[cfg(test)]
mod tests {
    //! Trace-safety regressions for the documented fences.

    use super::{Stubs, assert_hides, run_command};
    use crate::playbook::{Context, GuardedExample, SECRET, Script, psql_example, setup_examples};

    /// Runs a documented handoff with tracing left on and expects a leak.
    fn assert_unsilenced_handoff_is_detected(guarded: &GuardedExample) {
        let password = guarded.password().text();
        let unsilenced = password.replace("set +x", "set -x");
        assert_ne!(unsilenced, password, "the fence must disable tracing");
        let script = format!("{unsilenced}\n{}", guarded.command().text());
        let stubs = Stubs::new(&["cargo", "psql"]);
        let stdin = format!("{}\n", SECRET.value());
        let output = run_command(stubs.traced_command(Script(&script)), Some(&stdin));
        assert_hides(&output, SECRET, Context("the traced handoff"));
    }

    /// Removing `set +x` from the setup handoff is detected under any user.
    #[test]
    #[should_panic(expected = "the password was printed")]
    fn removed_set_plus_x_from_setup_is_detected() {
        let guarded = setup_examples()
            .into_iter()
            .next()
            .expect("the full-bootstrap pair");
        assert_unsilenced_handoff_is_detected(&guarded);
    }

    /// Removing `set +x` from the psql handoff is detected under any user.
    #[test]
    #[should_panic(expected = "the password was printed")]
    fn removed_set_plus_x_from_psql_is_detected() {
        assert_unsilenced_handoff_is_detected(&psql_example());
    }
}
