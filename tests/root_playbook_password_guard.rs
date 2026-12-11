//! Regression coverage for the root playbook password guards.
//!
//! `docs/testing-playbook-root.md` asks the reader to supply a strong, unique
//! password without echoing it, refuses an unset or empty value, and never
//! embeds a known password in a copy-pastable recipe. These tests extract the
//! documented fences and run them with stub commands, so a later edit cannot
//! silently drop a guard, accept an empty password, run the helper anyway, or
//! print the secret in an ordinary or traced shell.
//!
//! The fences are Bash, so the tests run only on Unix hosts.

#![cfg(unix)]

#[path = "support/root_playbook.rs"]
mod playbook;

use playbook::{
    Context,
    MISSING_MESSAGE,
    MISSING_PSQL_MESSAGE,
    PLAYBOOK,
    SECRET,
    Stubs,
    TRICKY_SECRET,
    assert_hides,
    guarded_command,
    psql_fence,
    run,
    run_command,
    setup_fences,
    streams,
};
#[cfg(target_os = "linux")]
use playbook::{EXAMPLE_MARKER, Script, run_in_pty};

/// Proves an unset or empty password aborts each setup fence.
#[rstest::rstest]
#[case::unset(None)]
#[case::empty(Some(""))]
fn missing_or_empty_password_aborts_each_setup_fence(#[case] password: Option<&str>) {
    for fence in setup_fences() {
        let stubs = Stubs::new(&["cargo"]);
        let stdin = password.map(|text| format!("{text}\n"));
        let output = run(fence, stdin.as_deref(), &stubs);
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

/// Proves a supplied password reaches each setup command unchanged.
#[test]
fn a_supplied_password_reaches_each_setup_command_unchanged() {
    for fence in setup_fences() {
        let stubs = Stubs::new(&["cargo"]);
        let input = format!("{}\n", SECRET.value());
        let output = run(fence, Some(&input), &stubs);
        let (_, stderr) = streams(&output);

        assert!(
            output.status.success(),
            "the guard rejected the password:\n{stderr}",
        );
        assert_hides(&output, SECRET, Context("the setup fence"));
        assert_eq!(
            stubs.captured().as_deref(),
            Some(SECRET.value()),
            "the command did not receive the password unchanged",
        );
        let calls = stubs.calls().expect("the guarded command ran");
        assert!(
            calls.contains(guarded_command(fence)),
            "the fence ran the wrong command:\n{calls}",
        );
    }
}

/// Proves surrounding whitespace and backslashes survive the documented read.
#[test]
fn whitespace_and_backslashes_survive_the_documented_read() {
    for fence in setup_fences() {
        let stubs = Stubs::new(&["cargo"]);
        let input = format!("{}\n", TRICKY_SECRET.value());
        let output = run(fence, Some(&input), &stubs);
        let (_, stderr) = streams(&output);

        assert!(
            output.status.success(),
            "the guard rejected the password:\n{stderr}",
        );
        assert_eq!(
            stubs.captured().as_deref(),
            Some(TRICKY_SECRET.value()),
            "the documented read altered the password",
        );
        assert_hides(&output, TRICKY_SECRET, Context("the setup fence"));
    }
}

/// Proves the setup fences disable tracing before the password is read.
///
/// The fences open with `set +x`, so a caller who enabled `set -x` cannot
/// leak the expanded export. Tracing the whole block makes a removed or
/// reordered `set +x` fail here rather than on a reader's terminal.
#[test]
fn shell_tracing_cannot_print_the_password() {
    for fence in setup_fences() {
        let stubs = Stubs::new(&["cargo"]);
        let input = format!("{}\n", SECRET.value());
        let output = run_command(stubs.traced_command(fence), Some(&input));
        let (_, stderr) = streams(&output);

        assert!(
            output.status.success(),
            "the traced block rejected the password:\n{stderr}",
        );
        assert_hides(&output, SECRET, Context("the traced setup fence"));
        assert_eq!(stubs.captured().as_deref(), Some(SECRET.value()));
    }
}

/// Proves an unset or empty password aborts the `psql` fence.
#[test]
fn missing_or_empty_psql_password_aborts() {
    for (case, input) in [("unset", None), ("empty", Some("\n"))] {
        let stubs = Stubs::new(&["psql"]);
        let output = run(psql_fence(), input, &stubs);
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
    let stubs = Stubs::new(&["psql"]);
    let input = format!("{}\n", SECRET.value());
    let output = run(psql_fence(), Some(&input), &stubs);
    let (_, stderr) = streams(&output);

    assert!(
        output.status.success(),
        "the guard rejected the password:\n{stderr}",
    );
    assert_hides(&output, SECRET, Context("the psql fence"));
    assert_eq!(stubs.captured().as_deref(), Some(SECRET.value()));

    let calls = stubs.calls().expect("psql ran");
    assert!(
        calls.lines().count() >= 2,
        "the fence should show both documented psql uses:\n{calls}",
    );
    assert!(
        calls.lines().all(|line| line.contains("-d postgres")),
        "every documented psql call must name the postgres database:\n{calls}",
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

/// Proves an interactive paste reaches the command without being echoed.
#[cfg(target_os = "linux")]
#[test]
fn an_interactive_paste_is_not_echoed() {
    let fence = setup_fences()
        .into_iter()
        .find(|fence| fence.text().contains(EXAMPLE_MARKER))
        .expect("the full-bootstrap fence");
    let stubs = Stubs::new(&["cargo"]);
    let script = format!("printf 'READY\\n'\n{}", fence.text());
    let output = run_in_pty(Script(&script), SECRET, &stubs);
    let (_, stderr) = streams(&output);

    assert!(
        output.status.success(),
        "the documented block rejected the typed password:\n{stderr}",
    );
    assert_hides(&output, SECRET, Context("the interactive paste"));
    assert_eq!(
        stubs.captured().as_deref(),
        Some(SECRET.value()),
        "the typed password did not reach the command",
    );
}
