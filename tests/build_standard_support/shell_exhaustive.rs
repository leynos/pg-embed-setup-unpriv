//! Bounded exhaustive tests for the executed-argument reader.
//!
//! The Whitaker selection contract reads the words a shell command passes to
//! the program it executes, so a fixed list of recipes cannot say the reader
//! holds over the argument forms a recipe can take. The test below walks every
//! short sequence of selection words, including a quoted form, and derives both
//! the expected arguments and the expected complaints from the input alone.

use super::{exhaustive::sequences, selection_problems, shell::executed_arguments};

/// One argument form and the words it contributes to the executed command.
#[derive(Clone, Copy)]
struct Form {
    /// The text placed in the generated command.
    text: &'static str,
    /// The words the reader must return for that text.
    words: &'static [&'static str],
}

/// The forms the reader must handle: the selection flags, the Cargo separator,
/// the target and feature options, and a quoted word containing a space and a `#`.
const FORMS: [Form; 8] = [
    Form {
        text: "--all",
        words: &["--all"],
    },
    Form {
        text: "--lib",
        words: &["--lib"],
    },
    Form {
        text: "--lib=whitaker_suite",
        words: &["--lib=whitaker_suite"],
    },
    Form {
        text: "--fail-on-no-libraries",
        words: &["--fail-on-no-libraries"],
    },
    Form {
        text: "--",
        words: &["--"],
    },
    Form {
        text: "--all-targets",
        words: &["--all-targets"],
    },
    Form {
        text: "--all-features",
        words: &["--all-features"],
    },
    Form {
        text: "--note \"a #b\"",
        words: &["--note", "a #b"],
    },
];

/// Scenario: every Whitaker argument list of up to four forms drawn from
/// [`FORMS`], executed after a representative `env` wrapper and assignments.
///
/// Invariant: the reader returns exactly the words the chosen forms contribute,
/// and `selection_problems` complains exactly when the selection before the
/// first `--` lacks `--all` or `--fail-on-no-libraries`, names a library with
/// `--lib`, or the words after it lack either target option.
#[test]
fn the_reader_and_selection_agree_over_every_short_argument_list() {
    for forms in sequences(&FORMS, 4) {
        let command = command_line(&forms);
        let arguments = expected_words(&forms);
        assert_eq!(
            executed_arguments(&command),
            arguments,
            "command: {command:?}"
        );
        assert_eq!(
            complaint_kinds(&selection_problems(&command)),
            expected_complaints(&arguments),
            "command: {command:?}"
        );
    }
}

/// Returns a `make -n`-shaped Whitaker command that runs the given forms.
fn command_line(forms: &[Form]) -> String {
    let arguments = forms
        .iter()
        .map(|form| form.text)
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "env -u CARGO_BUILD_TARGET RUSTFLAGS= DYLINT_RUSTFLAGS=\"-D warnings\" whitaker \
         {arguments}"
    )
}

/// Returns the arguments the reader must see for the given forms.
fn expected_words(forms: &[Form]) -> Vec<String> {
    forms
        .iter()
        .flat_map(|form| form.words.iter().map(|word| (*word).to_owned()))
        .collect()
}

/// Reduces each selection complaint to the category the input predicts.
fn complaint_kinds(problems: &[String]) -> Vec<&'static str> {
    problems
        .iter()
        .map(|problem| {
            if problem.contains("load every staged library with `--all`") {
                "all"
            } else if problem.contains("keep `--fail-on-no-libraries`") {
                "guard"
            } else if problem.contains("must not name one library") {
                "lib"
            } else if problem.contains("keep --all-targets") {
                "targets"
            } else if problem.contains("keep --all-features") {
                "features"
            } else {
                "other"
            }
        })
        .collect()
}

/// Returns the complaints the arguments must produce, judged from the words alone.
fn expected_complaints(arguments: &[String]) -> Vec<&'static str> {
    let separator = arguments
        .iter()
        .position(|word| word == "--")
        .unwrap_or(arguments.len());
    let (selection, after) = arguments.split_at(separator);
    let mut complaints = Vec::new();
    if !selection.iter().any(|word| word == "--all") {
        complaints.push("all");
    }
    if !selection
        .iter()
        .any(|word| word == "--fail-on-no-libraries")
    {
        complaints.push("guard");
    }
    if selection
        .iter()
        .any(|word| word == "--lib" || word.starts_with("--lib="))
    {
        complaints.push("lib");
    }
    if !after.iter().any(|word| word == "--all-targets") {
        complaints.push("targets");
    }
    if !after.iter().any(|word| word == "--all-features") {
        complaints.push("features");
    }
    complaints
}
