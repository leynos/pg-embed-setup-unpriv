//! End-to-end coverage for the root-playbook cluster example.
//!
//! The example is the playbook's live-cluster entry point. This test runs the
//! built example against an isolated cluster, checks the printed connection
//! details and password secrecy, authenticates while the server runs, stops it
//! with a newline, and checks the data directory survives for reuse. A second
//! run closes stdin without Enter and checks the documented error exit.

#![cfg(all(unix, feature = "diesel-support"))]

use std::{
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio},
};

use color_eyre::eyre::{Report, Result, eyre};
use diesel::{Connection, PgConnection, RunQueryDsl, sql_query};
use tracing::warn;

#[path = "support/cap_fs_bootstrap.rs"]
mod cap_fs;
#[path = "support/cluster_skip.rs"]
mod cluster_skip;
#[path = "support/env.rs"]
mod env;
#[path = "support/sandbox.rs"]
mod sandbox;
#[path = "support/skip.rs"]
mod skip;

use cluster_skip::cluster_skip_message;
use sandbox::TestSandbox;

/// The synthetic superuser password supplied to the isolated cluster.
const SECRET: &str = "root-playbook-example-secret";

/// The error the example prints when stdin closes before Enter.
const STDIN_CLOSED: &str = "stdin closed before Enter was pressed";

/// A scenario that cannot run here, or a genuine failure.
enum Failure {
    /// The environment cannot start an embedded cluster.
    Skipped(String),
    /// The behaviour under test is wrong.
    Failed(Report),
}

/// Runs the example twice against one retained sandbox.
///
/// A soft skip keeps developer runs green on a host without an embedded
/// cluster, but a CI lane that sets `PG_EMBED_REQUIRE_LIVE` treats a skip as a
/// hard failure, so a passing lane proves the live authentication ran rather
/// than returning success after an environment skip.
#[test]
fn the_example_reports_details_and_keeps_its_cluster() -> Result<()> {
    let sandbox = TestSandbox::new("root-playbook-example-e2e")?;
    sandbox.reset()?;
    match scenario(&sandbox) {
        Ok(()) => Ok(()),
        Err(Failure::Skipped(reason)) if live_required() => {
            Err(eyre!("the live run was required but skipped: {reason}"))
        }
        Err(Failure::Skipped(reason)) => {
            warn!("SKIP: {reason}");
            Ok(())
        }
        Err(Failure::Failed(report)) => Err(report),
    }
}

/// Returns whether this run must not soft-skip an unavailable cluster.
fn live_required() -> bool { std::env::var_os("PG_EMBED_REQUIRE_LIVE").is_some() }

/// Starts the example, authenticates, stops it, then checks reuse and the
/// closed-stdin path.
fn scenario(sandbox: &TestSandbox) -> std::result::Result<(), Failure> {
    let mut first = Run::start(sandbox)?;
    let metadata = first.read_metadata()?;
    authenticate(&metadata).map_err(Failure::Failed)?;
    reject_wrong_password(&metadata)?;

    first
        .child
        .stdin
        .take()
        .expect("example stdin is piped")
        .write_all(b"\n")
        .map_err(|err| Failure::Failed(eyre!("write the stop newline: {err}")))?;
    let (first_status, first_transcript, first_stderr) = first.finish()?;
    ensure_success(first_status, &first_stderr)?;
    ensure_no_secret(&first_transcript, &first_stderr)?;
    ensure_data_dir_exists(sandbox)?;
    ensure_install_dir_exists(sandbox)?;

    let mut second = Run::start(sandbox)?;
    let second_metadata = second.read_metadata()?;
    // The reused cluster must still accept the password, not merely start.
    authenticate(&second_metadata).map_err(Failure::Failed)?;
    drop(second.child.stdin.take());
    let (second_status, second_transcript, second_stderr) = second.finish()?;
    ensure_no_secret(&second_transcript, &second_stderr)?;
    if second_status.success() {
        return Err(Failure::Failed(eyre!(
            "the example succeeded after stdin closed without Enter"
        )));
    }
    if !second_stderr.contains(STDIN_CLOSED) {
        return Err(Failure::Failed(eyre!(
            "the example did not report the closed stdin:\n{}",
            redact_stderr(&second_stderr),
        )));
    }
    ensure_data_dir_exists(sandbox)?;
    Ok(())
}

/// Redacts the synthetic password before a failing stderr reaches the logs.
fn redact_stderr(stderr: &str) -> String { stderr.replace(SECRET, "[REDACTED]") }

/// The connection details printed before the example waits for Enter.
#[derive(Default)]
struct Metadata {
    /// The printed host.
    host: String,
    /// The printed port.
    port: String,
    /// The printed superuser name.
    user: String,
}

impl Metadata {
    /// Returns whether the example printed every connection detail.
    fn is_complete(&self) -> bool {
        [&self.host, &self.port, &self.user]
            .iter()
            .all(|value| !value.is_empty())
    }

    /// Records one printed `key=value` detail.
    fn record(&mut self, line: &str) {
        match line.trim_end().split_once('=') {
            Some(("host", value)) => self.host = value.to_owned(),
            Some(("port", value)) => self.port = value.to_owned(),
            Some(("user", value)) => self.user = value.to_owned(),
            _ => {}
        }
    }
}

/// A running example process and its captured output.
struct Run {
    /// The example process.
    child: Child,
    /// Standard output, read line by line for the metadata.
    stdout: BufReader<ChildStdout>,
    /// Standard error, read once the process exits.
    stderr: ChildStderr,
    /// Every line read while looking for the metadata.
    transcript: String,
}

impl Run {
    /// Starts the example against `sandbox`.
    fn start(sandbox: &TestSandbox) -> std::result::Result<Self, Failure> {
        sandbox.with_env(sandbox.env_without_timezone(), || Self::spawn(sandbox))
    }

    /// Spawns the example with its connection details overridden.
    fn spawn(sandbox: &TestSandbox) -> std::result::Result<Self, Failure> {
        let mut child = Command::new(example_binary())
            .env("PG_RUNTIME_DIR", sandbox.install_dir())
            .env("PG_DATA_DIR", sandbox.data_dir())
            .env("PG_SUPERUSER", "postgres")
            .env("PG_PASSWORD", SECRET)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| Failure::Failed(eyre!("start the example: {err}")))?;
        let stdout = BufReader::new(child.stdout.take().expect("example stdout is piped"));
        let stderr = child.stderr.take().expect("example stderr is piped");
        Ok(Self {
            child,
            stdout,
            stderr,
            transcript: String::new(),
        })
    }

    /// Reads stdout until the example prints all three connection details.
    fn read_metadata(&mut self) -> std::result::Result<Metadata, Failure> {
        let mut metadata = Metadata::default();
        loop {
            let mut line = String::new();
            let read = self
                .stdout
                .read_line(&mut line)
                .map_err(|err| Failure::Failed(eyre!("read the example output: {err}")))?;
            if read == 0 {
                return self.classify_early_exit();
            }
            self.transcript.push_str(&line);
            metadata.record(&line);
            if metadata.is_complete() {
                return Ok(metadata);
            }
        }
    }

    /// Classifies a process that exited before printing the details.
    fn classify_early_exit(&mut self) -> std::result::Result<Metadata, Failure> {
        let status = self
            .child
            .wait()
            .map_err(|err| Failure::Failed(eyre!("wait for the example: {err}")))?;
        let mut stderr = String::new();
        self.stderr
            .read_to_string(&mut stderr)
            .map_err(|err| Failure::Failed(eyre!("read the example error: {err}")))?;
        // The skip reason and failure report both reach the logs, so neither
        // may carry the synthetic password an early exit could have printed.
        let safe_stderr = redact_stderr(&stderr);
        if let Some(reason) = cluster_skip_message(&safe_stderr, None) {
            return Err(Failure::Skipped(reason));
        }
        Err(Failure::Failed(eyre!(
            "the example exited ({status:?}) before printing its details:\n{safe_stderr}"
        )))
    }

    /// Reads the remaining output and waits for the process.
    fn finish(mut self) -> std::result::Result<(ExitStatus, String, String), Failure> {
        let mut rest = String::new();
        self.stdout
            .read_to_string(&mut rest)
            .map_err(|err| Failure::Failed(eyre!("read the example output: {err}")))?;
        let mut stderr = String::new();
        self.stderr
            .read_to_string(&mut stderr)
            .map_err(|err| Failure::Failed(eyre!("read the example error: {err}")))?;
        let status = self
            .child
            .wait()
            .map_err(|err| Failure::Failed(eyre!("wait for the example: {err}")))?;
        Ok((status, format!("{}{rest}", self.transcript), stderr))
    }
}

/// Returns the libpq URL for `password` at the printed details.
fn connection_url(metadata: &Metadata, password: &str) -> String {
    format!(
        "postgres://{}:{}@{}:{}/postgres",
        metadata.user, password, metadata.host, metadata.port,
    )
}

/// Opens a real connection with the printed details and `SECRET`.
fn authenticate(metadata: &Metadata) -> Result<()> {
    let mut connection = PgConnection::establish(&connection_url(metadata, SECRET))
        .map_err(|err| eyre!("the example cluster rejected the password: {err}"))?;
    sql_query("SELECT 1").execute(&mut connection)?;
    Ok(())
}

/// Asserts the cluster rejects a wrong password, so authentication is real.
fn reject_wrong_password(metadata: &Metadata) -> std::result::Result<(), Failure> {
    const WRONG: &str = "definitely-not-the-cluster-password";
    match PgConnection::establish(&connection_url(metadata, WRONG)) {
        Ok(_) => Err(Failure::Failed(eyre!(
            "the cluster accepted a wrong password"
        ))),
        Err(_) => Ok(()),
    }
}

/// Returns the example binary, building it when nextest did not.
///
/// `cargo nextest run --all-targets` runs tests but does not build examples, so
/// a test run alone leaves no example binary. When one already exists beside
/// the test executable, the ancestor search finds it. Otherwise the fallback
/// builds the example and returns the exact path Cargo reports, so a
/// release-profile test still finds the debug binary the fallback produced.
fn example_binary() -> PathBuf {
    if let Some(binary) = find_example_binary() {
        return binary;
    }
    build_example()
}

/// Finds the example binary in an ancestor's `examples` directory.
fn find_example_binary() -> Option<PathBuf> {
    let executable = std::env::current_exe().expect("current test executable");
    executable.ancestors().find_map(|ancestor| {
        let candidate = ancestor.join("examples").join("root_playbook_cluster");
        candidate.is_file().then_some(candidate)
    })
}

/// Builds the example and returns the executable path Cargo reports.
fn build_example() -> PathBuf {
    let output = Command::new(env!("CARGO"))
        .args([
            "build",
            "--example",
            "root_playbook_cluster",
            "--message-format=json",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stderr(Stdio::inherit())
        .output()
        .expect("run cargo build --example root_playbook_cluster");
    assert!(
        output.status.success(),
        "cargo build --example root_playbook_cluster failed ({:?})",
        output.status,
    );
    example_executable(&String::from_utf8_lossy(&output.stdout))
        .expect("cargo reported the example executable")
}

/// Returns the `root_playbook_cluster` executable from Cargo's JSON messages.
fn example_executable(messages: &str) -> Option<PathBuf> {
    messages.lines().find_map(|line| {
        let message: serde_json::Value = serde_json::from_str(line).ok()?;
        if !is_example_artifact(&message) {
            return None;
        }
        message
            .get("executable")
            .and_then(serde_json::Value::as_str)
            .map(std::path::PathBuf::from)
    })
}

/// Returns whether `message` is the compiled `root_playbook_cluster` example.
fn is_example_artifact(message: &serde_json::Value) -> bool {
    let Some(target) = message.get("target") else {
        return false;
    };
    message.get("reason").and_then(serde_json::Value::as_str) == Some("compiler-artifact")
        && target.get("name").and_then(serde_json::Value::as_str) == Some("root_playbook_cluster")
        && target.get("kind").is_some_and(is_example_kind)
}

/// Returns whether a target `kind` list marks the artifact as an example.
fn is_example_kind(kinds: &serde_json::Value) -> bool {
    kinds
        .as_array()
        .is_some_and(|items| items.iter().any(|kind| kind == "example"))
}

/// Asserts the example exited successfully.
fn ensure_success(status: ExitStatus, stderr: &str) -> std::result::Result<(), Failure> {
    if status.success() {
        Ok(())
    } else {
        Err(Failure::Failed(eyre!(
            "the example failed ({status:?}):\n{}",
            redact_stderr(stderr),
        )))
    }
}

/// Asserts neither stream printed the superuser password.
fn ensure_no_secret(stdout: &str, stderr: &str) -> std::result::Result<(), Failure> {
    if stdout.contains(SECRET) || stderr.contains(SECRET) {
        return Err(Failure::Failed(eyre!(
            "the example printed the superuser password"
        )));
    }
    Ok(())
}

/// Asserts the data directory survived the stop.
fn ensure_data_dir_exists(sandbox: &TestSandbox) -> std::result::Result<(), Failure> {
    ensure_preserved(
        sandbox.data_dir().join("PG_VERSION").is_file(),
        sandbox.data_dir(),
    )
}

/// Asserts the installation directory survived the stop, as `None` promises.
fn ensure_install_dir_exists(sandbox: &TestSandbox) -> std::result::Result<(), Failure> {
    ensure_preserved(sandbox.install_dir().is_dir(), sandbox.install_dir())
}

/// Asserts a preserved path is present, naming it on failure.
fn ensure_preserved(present: bool, path: &camino::Utf8Path) -> std::result::Result<(), Failure> {
    if present {
        Ok(())
    } else {
        Err(Failure::Failed(eyre!(
            "CleanupMode::None did not preserve {path}"
        )))
    }
}
