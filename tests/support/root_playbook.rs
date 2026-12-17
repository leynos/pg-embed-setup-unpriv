//! Loader for the root-playbook password guard tests.
//!
//! The helpers load the marked fences from the published playbook and expose
//! the password-entry and command pairs the tests run against stub commands.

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

/// The start of any tested-example comment, valid or malformed.
const MARKER_CANDIDATE: &str = "<!-- tested-example";
/// The prefix of a fence's tested-example marker.
const MARKER_PREFIX: &str = "<!-- tested-example: ";
/// The suffix of a fence's tested-example marker.
const MARKER_SUFFIX: &str = " -->";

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
    id: String,
    /// The fence's language tag.
    language: String,
    /// The fence body, including each line's newline.
    script: String,
}

impl Example {
    /// The stable identifier from the preceding marker.
    pub(crate) fn id(&self) -> &str { &self.id }

    /// The fence's language tag.
    pub(crate) fn language(&self) -> &str { &self.language }

    /// The fence body as a shell script.
    pub(crate) fn script(&self) -> Script<'_> { Script(&self.script) }
}

/// Returns a marker's identifier, rejecting malformed marker-shaped comments.
fn marker_id(line: &str) -> Option<&str> {
    let candidate = line.trim();
    if !candidate.starts_with(MARKER_CANDIDATE) {
        return None;
    }
    let Some(with_prefix) = candidate.strip_prefix(MARKER_PREFIX) else {
        panic!("malformed tested-example marker: {candidate}");
    };
    let Some(id) = with_prefix.strip_suffix(MARKER_SUFFIX) else {
        panic!("malformed tested-example marker: {candidate}");
    };
    assert!(!id.is_empty(), "empty tested-example identifier");
    assert!(
        id.chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-'),
        "invalid tested-example identifier: {id}",
    );
    Some(id)
}

/// A fenced block's opening delimiter.
#[derive(Clone, Copy)]
struct Fence {
    /// The delimiter character, backtick or tilde.
    character: char,
    /// The number of delimiter characters in the opening run.
    length: usize,
}

impl Fence {
    /// Returns whether `line` closes a fence opened with this delimiter.
    fn closes(self, line: &str) -> bool {
        let candidate = line.trim();
        let run = candidate
            .chars()
            .take_while(|ch| *ch == self.character)
            .count();
        run >= self.length && candidate.chars().skip(run).all(char::is_whitespace)
    }
}

/// Returns the delimiter and language when `line` opens a fenced block.
fn fence_opening(line: &str) -> Option<(Fence, &str)> {
    let candidate = line.trim();
    let character = candidate.chars().next()?;
    if character != '`' && character != '~' {
        return None;
    }
    let length = candidate.chars().take_while(|ch| *ch == character).count();
    if length < 3 {
        return None;
    }
    let language = candidate.get(length..)?.trim();
    Some((Fence { character, length }, language))
}

/// Reads a fence body up to its matching closing delimiter.
fn fence_body<'a>(lines: &mut impl Iterator<Item = &'a str>, id: &str, fence: Fence) -> String {
    let mut body = String::new();
    loop {
        let Some(line) = lines.next() else {
            panic!("unterminated fence: {id}");
        };
        if fence.closes(line) {
            return body;
        }
        body.push_str(line);
        body.push('\n');
    }
}

/// Parses every marked fence from `text`.
///
/// Panics on an unmarked fence, an unterminated fence, a malformed, duplicate,
/// or invalid identifier, or a marker that is not immediately followed by its
/// fence. Both backtick and tilde fences are recognised.
pub(crate) fn parse_examples(text: &str) -> Vec<Example> {
    let mut examples: Vec<Example> = Vec::new();
    let mut lines = text.lines();
    let mut pending: Option<&str> = None;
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
        if let Some((fence, language)) = fence_opening(line) {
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
            let script = fence_body(&mut lines, id, fence);
            examples.push(Example {
                id: id.to_owned(),
                language: language.to_owned(),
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
        .find(|documented| documented.id() == id)
    else {
        panic!("missing tested-example identifier: {id}");
    };
    documented
}

/// The environment variable a documented handoff uses for the password.
#[derive(Clone, Copy)]
pub(crate) enum PasswordVariable {
    /// The setup fences export `PG_PASSWORD`.
    Setup,
    /// The `psql` fences export `PGPASSWORD`.
    Psql,
}

impl PasswordVariable {
    /// The variable that must carry the secret.
    pub(crate) const fn expected(self) -> &'static str {
        match self {
            Self::Setup => "PG_PASSWORD",
            Self::Psql => "PGPASSWORD",
        }
    }

    /// The variable that must stay empty for this handoff.
    pub(crate) const fn forbidden(self) -> &'static str {
        match self {
            Self::Setup => "PGPASSWORD",
            Self::Psql => "PG_PASSWORD",
        }
    }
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

    /// The variable the documented handoff must deliver the password through.
    ///
    /// The `psql` pair is identified by its marker, not by re-reading the
    /// fence, so a recipe edit that switched variables fails its test rather
    /// than moving the expectation with it.
    pub(crate) fn password_variable(&self) -> PasswordVariable {
        if self.password.id() == PSQL_PASSWORD {
            PasswordVariable::Psql
        } else {
            PasswordVariable::Setup
        }
    }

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

/// Returns whether `token` assigns a concrete value to a password variable.
///
/// A bare `$NAME` or `${NAME}` is a variable expansion, which the documented
/// recipes allow, and empty values are rejected by the documented guards
/// rather than here. Anything else is a literal: a plain word, an ANSI-C
/// `$'...'` string, or a `${NAME:-fallback}` / `${NAME-fallback}` whose
/// fallback is a literal password.
pub(crate) fn assigns_literal_password(token: &str) -> bool {
    ["PG_PASSWORD=", "PGPASSWORD="].into_iter().any(|prefix| {
        token.strip_prefix(prefix).is_some_and(|value| {
            let unquoted = value.trim_start_matches(['"', '\'']);
            if unquoted.is_empty() {
                return false;
            }
            if !unquoted.starts_with('$') {
                return true;
            }
            if unquoted.starts_with("$'") {
                return true;
            }
            fallback_is_literal(unquoted)
        })
    })
}

/// Returns whether a `${...}` expansion carries a literal default value.
fn fallback_is_literal(unquoted: &str) -> bool {
    let Some(inner) = unquoted
        .strip_prefix("${")
        .and_then(|rest| rest.split_once('}').map(|(inner, _)| inner))
    else {
        return false;
    };
    let Some(fallback) = inner
        .split_once(":-")
        .or_else(|| inner.split_once('-'))
        .map(|(_, fallback)| fallback)
    else {
        return false;
    };
    let unquoted_fallback = fallback.trim_start_matches(['"', '\'']);
    !unquoted_fallback.is_empty() && !unquoted_fallback.starts_with('$')
}

#[cfg(test)]
mod tests {
    //! Parser regressions for the tested-example markers.

    use std::process::Command;

    use super::parse_examples;

    /// Whitespace before a language tag does not hide a shell fence.
    #[test]
    fn whitespace_prefixed_bash_tag_is_normalised() {
        const DOC: &str = concat!(
            "<!-- tested-example: spaced -->\n",
            "``` bash\n",
            "if true; then\n",
            "```\n",
        );
        let examples = parse_examples(DOC);
        let documented = examples.first().expect("one parsed example");
        assert_eq!(documented.language(), "bash");
        let output = Command::new("bash")
            .args(["-n", "-c", documented.script().text()])
            .output()
            .expect("run bash -n");
        assert!(!output.status.success(), "the incomplete if must not parse");
    }

    /// A fence may open with more than three delimiter characters.
    #[test]
    fn longer_fences_accept_a_longer_closing_run() {
        const DOC: &str = concat!(
            "<!-- tested-example: long -->\n",
            "````bash\n",
            "printf 'ok\\n'\n",
            "`````\n",
        );
        let examples = parse_examples(DOC);
        let documented = examples.first().expect("one parsed example");
        assert_eq!(documented.language(), "bash");
        assert_eq!(documented.script().text(), "printf 'ok\\n'\n");
    }
}
