//! Helpers for the root-playbook password guard tests.
//!
//! The playbook marks every fenced example with a stable identifier. These
//! helpers load those examples from the published document, validate the
//! markers, and run the password fences against stub commands, so a later edit
//! cannot silently drop a guard, accept an empty password, run the helper
//! anyway, or print the secret in an ordinary or traced shell. Nothing here
//! prints a secret.

use std::{
    fs,
    io::Write as _,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

/// The playbook these helpers read.
pub(crate) const PLAYBOOK: &str = include_str!("../../docs/testing-playbook-root.md");

/// The identifier of the full-bootstrap password entry.
pub(crate) const FULL_BOOTSTRAP_PASSWORD: &str = "root-playbook-full-bootstrap-password";
/// The identifier of the full-bootstrap command fence.
pub(crate) const FULL_BOOTSTRAP: &str = "root-playbook-full-bootstrap";
/// The identifier of the incremental password entry.
pub(crate) const INCREMENTAL_PASSWORD: &str = "root-playbook-incremental-password";
/// The identifier of the incremental setup fence.
pub(crate) const INCREMENTAL_SETUP: &str = "root-playbook-incremental-setup";
/// The identifier of the `psql` password entry.
pub(crate) const PSQL_PASSWORD: &str = "root-playbook-psql-password";
/// The identifier of the `psql` command fence.
pub(crate) const PSQL: &str = "root-playbook-psql";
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

/// The prefix of a fence's tested-example marker.
const MARKER_PREFIX: &str = "<!-- tested-example: ";
/// The suffix of a fence's tested-example marker.
const MARKER_SUFFIX: &str = " -->";
/// The fence delimiters GitHub-flavoured Markdown supports.
const FENCE_DELIMITERS: [&str; 2] = ["```", "~~~"];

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

/// A documented example fence and its stable identifier.
pub(crate) struct Example {
    /// The identifier from the preceding marker.
    id: &'static str,
    /// The fence's language tag.
    language: &'static str,
    /// The fence body, including each line's newline.
    script: String,
}

impl Example {
    /// The stable identifier from the preceding marker.
    pub(crate) fn id(&self) -> &'static str { self.id }

    /// The fence's language tag.
    pub(crate) fn language(&self) -> &'static str { self.language }

    /// The fence body as a shell script.
    pub(crate) fn script(&self) -> Script<'_> { Script(&self.script) }
}

/// Returns a marker's identifier when `line` is a tested-example comment.
fn marker_id(line: &'static str) -> Option<&'static str> {
    let id = line
        .trim()
        .strip_prefix(MARKER_PREFIX)?
        .strip_suffix(MARKER_SUFFIX)?;
    assert!(!id.is_empty(), "empty tested-example identifier");
    assert!(
        id.chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-'),
        "invalid tested-example identifier: {id}",
    );
    Some(id)
}

/// Returns the delimiter and language when `line` opens a fenced block.
fn fence_opening(line: &str) -> Option<(&'static str, &str)> {
    let candidate = line.trim();
    FENCE_DELIMITERS.into_iter().find_map(|delimiter| {
        candidate
            .strip_prefix(delimiter)
            .map(|language| (delimiter, language))
    })
}

/// Reads a fence body up to its matching closing delimiter.
fn fence_body<'a>(lines: &mut impl Iterator<Item = &'a str>, id: &str, delimiter: &str) -> String {
    let mut body = String::new();
    loop {
        let Some(line) = lines.next() else {
            panic!("unterminated fence: {id}");
        };
        if line.trim() == delimiter {
            return body;
        }
        body.push_str(line);
        body.push('\n');
    }
}

/// Parses every marked fence from `text`.
///
/// Panics on an unmarked fence, an unterminated fence, a malformed or
/// duplicate identifier, or a marker that is not immediately followed by its
/// fence. Both backtick and tilde fences are recognised.
pub(crate) fn parse_examples(text: &'static str) -> Vec<Example> {
    let mut examples: Vec<Example> = Vec::new();
    let mut lines = text.lines();
    let mut pending: Option<&'static str> = None;
    while let Some(line) = lines.next() {
        if let Some(id) = marker_id(line) {
            assert!(
                pending.is_none(),
                "marker {id} follows marker {}",
                pending.unwrap_or_default(),
            );
            pending = Some(id);
            continue;
        }
        if let Some((delimiter, language)) = fence_opening(line) {
            assert!(
                !language.is_empty(),
                "unexpected closing fence before an opening fence",
            );
            let Some(id) = pending.take() else {
                panic!("unmarked fence: {language}");
            };
            assert!(
                !examples.iter().any(|documented| documented.id == id),
                "duplicate tested-example identifier: {id}",
            );
            let script = fence_body(&mut lines, id, delimiter);
            examples.push(Example {
                id,
                language,
                script,
            });
            continue;
        }
        if let Some(id) = pending {
            panic!("marker {id} is not immediately followed by a fence");
        }
    }
    assert!(pending.is_none(), "trailing tested-example marker");
    assert!(
        !examples.is_empty(),
        "the playbook contains no marked fences"
    );
    examples
}

/// Loads every marked fence from the published playbook.
pub(crate) fn documented_examples() -> Vec<Example> { parse_examples(PLAYBOOK) }

/// Returns the fence with `id`.
pub(crate) fn example(id: &str) -> Example {
    let Some(documented) = documented_examples()
        .into_iter()
        .find(|documented| documented.id == id)
    else {
        panic!("missing tested-example identifier: {id}");
    };
    documented
}

/// A password-entry fence paired with the guarded command fence it enables.
pub(crate) struct GuardedExample {
    /// The password-entry fence.
    password: Example,
    /// The guarded command fence.
    command: Example,
}

impl GuardedExample {
    /// The password-entry fence.
    pub(crate) fn password(&self) -> Script<'_> { self.password.script() }

    /// The guarded command fence.
    pub(crate) fn command(&self) -> Script<'_> { self.command.script() }

    /// Runs the two fences in one shell, as the reader does in sequence.
    pub(crate) fn combined(&self) -> String {
        format!("{}\n{}", self.password().text(), self.command().text())
    }
}

/// Returns the full-bootstrap and incremental setup fence pairs.
pub(crate) fn setup_examples() -> Vec<GuardedExample> {
    vec![
        guarded(FULL_BOOTSTRAP_PASSWORD, FULL_BOOTSTRAP),
        guarded(INCREMENTAL_PASSWORD, INCREMENTAL_SETUP),
    ]
}

/// Returns the `psql` fence pair.
pub(crate) fn psql_example() -> GuardedExample { guarded(PSQL_PASSWORD, PSQL) }

/// Pairs a password-entry fence with its guarded command fence.
fn guarded(password: &str, command: &str) -> GuardedExample {
    GuardedExample {
        password: example(password),
        command: example(command),
    }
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
    pub(crate) fn traced_command(&self, script: Script<'_>) -> Command {
        self.command_with(&["-x"], script)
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
        command
    }
}

/// Writes the shared stub body and marks it executable.
fn write_stub(path: &Path) {
    let script = concat!(
        "#!/usr/bin/env bash\n",
        "printf '%s\\n' \"$*\" >> \"$STUB_CALLS\"\n",
        "printf '%s\\n' \"${PG_PASSWORD-}${PGPASSWORD-}\" >> \"$STUB_CAPTURE\"\n",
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

/// Asserts that every stub invocation received `secret` unchanged.
pub(crate) fn assert_captured(stubs: &Stubs, secret: Secret<'_>, context: Context<'_>) {
    let captured = stubs.captured();
    let lines: Vec<&str> = captured.as_deref().unwrap_or_default().lines().collect();
    assert!(
        !lines.is_empty() && lines.iter().all(|line| *line == secret.value()),
        "{}: not every command received the password unchanged",
        context.text(),
    );
}
