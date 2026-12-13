//! Regression coverage for the root playbook password guards.
//!
//! `docs/testing-playbook-root.md` marks every fenced example with a stable
//! identifier and asks the reader to supply a strong, unique password without
//! echoing it. These tests load the shipped fences through that marker
//! protocol, validate that every fence is marked, unique, terminated, and
//! parses as Bash, and run the password fences with stub commands. A later
//! edit cannot silently drop a guard, accept an empty password, run the helper
//! anyway, or print the secret in an ordinary, traced, or interactive shell.
//!
//! The fences are Bash, so the tests run only on Unix hosts, and this suite
//! follows the style guide's privileged-recipe exception: fences are marked
//! and parsed, and password handoffs run with stubs.

#![cfg(unix)]

use std::process::Command;

#[path = "support/root_playbook.rs"]
mod playbook;
#[path = "support/root_playbook_props.rs"]
mod playbook_props;
#[cfg(target_os = "linux")]
#[path = "support/root_playbook_pty.rs"]
mod playbook_pty;
#[path = "support/root_playbook_run.rs"]
mod playbook_run;

use playbook::{
    Context,
    MISSING_MESSAGE,
    MISSING_PSQL_MESSAGE,
    PLAYBOOK,
    SECRET,
    Script,
    Secret,
    TRICKY_SECRET,
    documented_examples,
    guarded_command,
    parse_examples,
    psql_example,
    setup_examples,
};
#[cfg(target_os = "linux")]
use playbook_pty::{run_in_pty, run_interactive_pty};
use playbook_run::{Stubs, assert_captured, assert_hides, redact, run, run_command, streams};

#[derive(Clone, Copy)]
struct Handoff<'a> {
    traced: bool,
    context: Context<'a>,
}

/// Runs a combined password and command fence and asserts a secret handoff.
fn assert_secret_handoff(
    guarded: &playbook::GuardedExample,
    secret: Secret<'_>,
    stubs: &Stubs,
    handoff: Handoff<'_>,
) {
    let combined = guarded.combined();
    let stdin = format!("{}\n", secret.value());
    let output = if handoff.traced {
        run_command(stubs.traced_command(Script(&combined)), Some(&stdin))
    } else {
        run(Script(&combined), Some(&stdin), stubs)
    };
    let (_, stderr) = streams(&output);

    assert!(
        output.status.success(),
        "{}: the guard rejected the password:\n{}",
        handoff.context.text(),
        redact(&stderr, secret),
    );
    assert_hides(&output, secret, handoff.context);
    assert_captured(stubs, secret, guarded.password_variable(), handoff.context);
}

/// Proves every fence is marked, unique, terminated, and parses as Bash.
#[test]
fn every_documented_fence_is_marked_and_parses() {
    let examples = documented_examples();
    assert!(
        examples.len() >= 3,
        "expected the playbook's marked examples, found {}",
        examples.len(),
    );
    for documented in &examples {
        let shell = match documented.language() {
            "bash" => "bash",
            "sh" => "sh",
            "zsh" => "zsh",
            "rust" => continue,
            language => panic!("unexpected fence language: {language}"),
        };
        let output = match Command::new(shell)
            .args(["-n", "-c", documented.script().text()])
            .output()
        {
            Ok(output) => output,
            Err(err) => panic!("cannot run {shell} -n: {err}"),
        };
        assert!(
            output.status.success(),
            "{} does not parse:\n{}",
            documented.id(),
            String::from_utf8_lossy(&output.stderr),
        );
    }
}

/// Proves tilde fences are recognised and carry their identifiers.
#[test]
fn tilde_fences_are_parsed() {
    const DOC: &str = concat!(
        "<!-- tested-example: synthetic -->\n",
        "~~~bash\n",
        "printf 'ok\\n'\n",
        "~~~\n",
    );
    let examples = parse_examples(DOC);
    assert_eq!(examples.len(), 1);
    let documented = examples.first().expect("one parsed example");
    assert_eq!(documented.id(), "synthetic");
    assert_eq!(documented.language(), "bash");
    assert_eq!(documented.script().text(), "printf 'ok\\n'\n");
}

/// Proves an unmarked tilde fence is rejected.
#[test]
#[should_panic(expected = "unmarked fence")]
fn unmarked_tilde_fence_is_rejected() {
    const DOC: &str = "~~~bash\nprintf 'ok\\n'\n~~~\n";
    parse_examples(DOC);
}

/// Proves a malformed marker is rejected instead of being ignored.
#[test]
#[should_panic(expected = "malformed tested-example marker")]
fn malformed_marker_is_rejected() {
    const DOC: &str = concat!(
        "<!-- tested-example: broken --->\n",
        "<!-- tested-example: valid -->\n",
        "~~~bash\n",
        "printf 'ok\\n'\n",
        "~~~\n",
    );
    parse_examples(DOC);
}

/// Proves an unset or empty password aborts each setup fence.
#[rstest::rstest]
#[case::unset(None)]
#[case::empty(Some(""))]
fn missing_or_empty_password_aborts_each_setup_fence(#[case] password: Option<&str>) {
    for guarded in setup_examples() {
        let stubs = Stubs::new(&["cargo"]);
        let stdin = password.map(|text| format!("{text}\n"));
        let combined = guarded.combined();
        let output = run(Script(&combined), stdin.as_deref(), &stubs);
        let (_, stderr) = streams(&output);

        assert!(
            !output.status.success(),
            "{password:?}: the guard accepted the password",
        );
        assert!(
            stderr.contains(MISSING_MESSAGE),
            "{password:?}: the guard reported unexpected diagnostics:\n{stderr}",
        );
        assert!(
            stubs.calls().is_none(),
            "{password:?}: the guarded command ran despite the failed guard",
        );
    }
}

/// Proves the command guard aborts without relying on the password read.
#[test]
fn command_guards_abort_without_the_password_read() {
    let mut cases: Vec<_> = setup_examples()
        .into_iter()
        .map(|guarded| (guarded, "PG_PASSWORD", MISSING_MESSAGE))
        .collect();
    cases.push((psql_example(), "PGPASSWORD", MISSING_PSQL_MESSAGE));

    for (guarded, variable, message) in cases {
        for value in [None, Some("")] {
            let stubs = Stubs::new(&["cargo", "psql"]);
            let mut command = stubs.command(guarded.command());
            match value {
                Some(password) => {
                    command.env(variable, password);
                }
                None => {
                    command.env_remove(variable);
                }
            }
            let output = run_command(command, None);
            let (_, stderr) = streams(&output);

            assert!(
                !output.status.success(),
                "{variable}: the guard accepted {value:?}",
            );
            assert!(
                stderr.contains(message),
                "{variable}: the guard reported unexpected diagnostics:\n{stderr}",
            );
            assert!(stubs.calls().is_none(), "{variable}: the command ran");
        }
    }
}

/// Proves a supplied password reaches each setup command unchanged.
#[test]
fn a_supplied_password_reaches_each_setup_command_unchanged() {
    for guarded in setup_examples() {
        let stubs = Stubs::new(&["cargo"]);
        assert_secret_handoff(
            &guarded,
            SECRET,
            &stubs,
            Handoff {
                traced: false,
                context: Context("the setup fence"),
            },
        );
        let calls = stubs.calls().expect("the guarded command ran");
        assert!(
            calls.contains(guarded_command(guarded.command())),
            "the fence ran the wrong command:\n{}",
            redact(&calls, SECRET),
        );
    }
}

/// Proves every documented handoff keeps the password secret and unchanged.
///
/// The cases cover plain and traced shells and a password with surrounding
/// whitespace and backslashes. Tracing the whole block makes a removed or
/// reordered `set +x` fail here rather than on a reader's terminal.
#[rstest::rstest]
#[case::plain(SECRET, false)]
#[case::traced(SECRET, true)]
#[case::tricky(TRICKY_SECRET, false)]
fn password_handoffs_are_secret_safe(#[case] secret: Secret<'static>, #[case] traced: bool) {
    let mut pairs = setup_examples();
    pairs.push(psql_example());
    for guarded in pairs {
        let stubs = Stubs::new(&["cargo", "psql"]);
        assert_secret_handoff(
            &guarded,
            secret,
            &stubs,
            Handoff {
                traced,
                context: Context("the documented handoff"),
            },
        );
    }
}

/// Proves an unset or empty password aborts the `psql` fence.
#[test]
fn missing_or_empty_psql_password_aborts() {
    let guarded = psql_example();
    let combined = guarded.combined();
    for (case, input) in [("unset", None), ("empty", Some("\n"))] {
        let stubs = Stubs::new(&["psql"]);
        let output = run(Script(&combined), input, &stubs);
        let (_, stderr) = streams(&output);

        assert!(!output.status.success(), "{case}: the guard succeeded");
        assert!(
            stderr.contains(MISSING_PSQL_MESSAGE),
            "{case}: the guard reported unexpected diagnostics:\n{stderr}",
        );
        assert!(stubs.calls().is_none(), "{case}: psql ran");
    }
}

/// Proves the `psql` fence hands every command the entered password.
#[test]
fn a_supplied_psql_password_reaches_every_command() {
    let guarded = psql_example();
    let stubs = Stubs::new(&["psql"]);
    assert_secret_handoff(
        &guarded,
        SECRET,
        &stubs,
        Handoff {
            traced: false,
            context: Context("the psql fence"),
        },
    );

    let calls = stubs.calls().expect("psql ran");
    assert!(
        calls.lines().count() >= 2,
        "the fence should show both documented psql uses:\n{}",
        redact(&calls, SECRET),
    );
    assert!(
        calls.lines().all(|line| line.contains("-d postgres")),
        "every documented psql call must name the postgres database:\n{}",
        redact(&calls, SECRET),
    );
}

/// Returns whether `token` assigns a concrete value to a password variable.
///
/// A leading `$` marks a variable expansion, which the documented recipes
/// allow; a quoted expansion is still an expansion. Empty values are rejected
/// by the documented guards rather than here.
fn assigns_literal_password(token: &str) -> bool {
    ["PG_PASSWORD=", "PGPASSWORD="].into_iter().any(|prefix| {
        token.strip_prefix(prefix).is_some_and(|value| {
            let unquoted = value.trim_start_matches(['"', '\'']);
            !unquoted.is_empty() && !unquoted.starts_with('$')
        })
    })
}

/// Proves the playbook assigns no literal password to either variable.
#[test]
fn the_playbook_embeds_no_known_password() {
    let literal_assignments: Vec<&str> = PLAYBOOK
        .lines()
        .filter(|line| line.split_whitespace().any(assigns_literal_password))
        .collect();

    assert!(
        literal_assignments.is_empty(),
        "the playbook assigns a literal password:\n{}",
        literal_assignments.join("\n"),
    );
    assert!(
        !PLAYBOOK.contains("postgres_pass"),
        "the known password literal is still present",
    );
}

/// Proves an interactive shell paste reaches the command without echo.
#[cfg(target_os = "linux")]
#[test]
fn an_interactive_paste_is_not_echoed() {
    let guarded = setup_examples()
        .into_iter()
        .next()
        .expect("the full-bootstrap pair");
    let stubs = Stubs::new(&["cargo"]);
    let output = run_interactive_pty(guarded.password(), guarded.command(), SECRET, &stubs);
    let (_, stderr) = streams(&output);

    assert!(
        output.status.success(),
        "the interactive shell rejected the password:\n{}",
        redact(&stderr, SECRET),
    );
    assert_hides(&output, SECRET, Context("the interactive paste"));
    assert_captured(
        &stubs,
        SECRET,
        guarded.password_variable(),
        Context("the interactive paste"),
    );
}

/// Proves the echo wait detects a read that never disables terminal echo.
///
/// Without this control, the interactive test could pass while the harness
/// silently stopped checking the documented `-s`.
#[cfg(target_os = "linux")]
#[test]
#[should_panic(expected = "never disabled terminal echo")]
fn a_read_without_silent_mode_is_detected() {
    let guarded = setup_examples()
        .into_iter()
        .next()
        .expect("the full-bootstrap pair");
    let silent = "IFS= read -rs PG_PASSWORD";
    let password = guarded
        .password()
        .text()
        .replace(silent, "IFS= read -r PG_PASSWORD");
    assert_ne!(
        password,
        guarded.password().text(),
        "the full-bootstrap fence must use a silent read",
    );
    let stubs = Stubs::new(&["cargo"]);
    let script = format!(
        "printf 'READY\\n'\n{password}\n{}",
        guarded.command().text(),
    );
    let output = run_in_pty(Script(&script), SECRET, &stubs);
    panic!("the non-silent read was not detected: {}", output.status);
}
