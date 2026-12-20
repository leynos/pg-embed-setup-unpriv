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
#[path = "support/root_playbook_e2e_bin.rs"]
mod playbook_e2e_bin;
#[path = "support/root_playbook_e2e_psql.rs"]
mod playbook_e2e_psql;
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
    psql_accepts_and_rejects(sandbox, &metadata)?;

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
    psql_accepts_and_rejects(sandbox, &second_metadata)?;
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
        let vars = sandbox.env_without_timezone();
        // `with_env` asserts the runtime directory sits under the sandbox; the
        // same variables are applied to the child `Command` explicitly so a
        // spawn sees the staged worker path and the time-zone removals.
        sandbox.with_env(vars.clone(), |_env| Self::spawn(&vars))
    }

    /// Spawns the example with the sandbox environment and `SECRET`.
    fn spawn(
        vars: &[(std::ffi::OsString, Option<std::ffi::OsString>)],
    ) -> std::result::Result<Self, Failure> {
        let binary =
            playbook_e2e_bin::example_binary().map_err(|error| Failure::Failed(eyre!(error)))?;
        let mut command = Command::new(binary);
        for (key, assignment) in vars {
            match assignment {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
        // Apply the secret after the sandbox defaults so it cannot be replaced.
        let mut child = command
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

impl Drop for Run {
    /// Stops an example abandoned by an early assertion so its cluster is not
    /// shutting down while the sandbox removes the directories.
    ///
    /// `finish` already waits, so a `try_wait` that reports the child exited
    /// (or could not be queried) returns at once; only a still-running child
    /// is given a bounded grace period before it is killed.
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _killed = self.child.kill();
        let _reaped = self.child.wait();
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

/// Asserts the cluster rejects a wrong password with an authentication error.
///
/// Only a PostgreSQL authentication rejection counts: a transport or other
/// connection error would otherwise let a broken cluster satisfy the check.
fn reject_wrong_password(metadata: &Metadata) -> std::result::Result<(), Failure> {
    const WRONG: &str = "definitely-not-the-cluster-password";
    match PgConnection::establish(&connection_url(metadata, WRONG)) {
        Ok(_) => Err(Failure::Failed(eyre!(
            "the cluster accepted a wrong password"
        ))),
        Err(diesel::ConnectionError::BadConnection(message))
            if message.contains("password authentication failed") =>
        {
            Ok(())
        }
        Err(other) => Err(Failure::Failed(eyre!(
            "a wrong password failed for the wrong reason: {other}"
        ))),
    }
}

/// Drives the installed `psql` with the correct and a wrong password.
///
/// This exercises the client the playbook documents, not only the Diesel
/// driver, and it runs in the root lane through the worker-backed cluster.
fn psql_accepts_and_rejects(
    sandbox: &TestSandbox,
    metadata: &Metadata,
) -> std::result::Result<(), Failure> {
    let target = playbook_e2e_psql::Target {
        host: &metadata.host,
        port: &metadata.port,
        user: &metadata.user,
    };
    playbook_e2e_psql::accepts_and_rejects(sandbox.install_dir(), &target, SECRET)
        .map_err(|failure| Failure::Failed(eyre!("{failure}")))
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
