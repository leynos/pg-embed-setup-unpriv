//! Reads the shell lines `make -n` prints: which commands a logical line runs, and which of them
//! compile or run code, so the contract can ask each one to assign `RUSTFLAGS`.

/// Cargo subcommands that inspect or install and compile nothing, so a recipe running
/// one needs no `RUSTFLAGS`. Every other Cargo subcommand, and Whitaker, compiles or runs
/// code, and a development or held-out recipe must assign the flags it takes there.
const INSPECTION_SUBCOMMANDS: &[&str] = &[
    "fmt", "metadata", "fetch", "doc", "install", "binstall", "audit", "deny", "machete",
    "version", "help",
];

/// Returns whether a command runs a tool that compiles or runs code: Whitaker, or Cargo with a
/// subcommand outside the inspection list. A version probe (`--version`, `-V`) runs nothing.
///
/// ```text
/// compiles("cargo +nightly clippy --all-targets") -> true
/// compiles("whitaker --all")                      -> true
/// compiles("/home/u/.cargo/bin/cargo test")       -> true (Cargo exports its own path)
/// compiles("cargo nextest --version")             -> false
/// compiles("cargo fmt --all --check")             -> false
/// ```
pub fn compiles(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    if words.iter().any(|word| matches!(*word, "--version" | "-V")) {
        return false;
    }
    let cargo_subcommand = words
        .iter()
        .position(|word| names_program(word, "cargo"))
        .and_then(|at| words.get(at + 1..))
        .and_then(|rest| {
            rest.iter()
                .find(|word| !word.starts_with('+') && !word.starts_with('-'))
        })
        .is_some_and(|sub| !INSPECTION_SUBCOMMANDS.contains(sub));
    cargo_subcommand || words.iter().any(|word| names_program(word, "whitaker"))
}

/// Returns whether a word names a program: its final path component, with or without `.exe`,
/// matches (`cargo`, `/usr/bin/cargo`, `C:\\tools\\cargo.exe`).
pub fn names_program(word: &str, program: &str) -> bool {
    word.rsplit(['/', '\\'])
        .next()
        .is_some_and(|name| name == program || name.strip_suffix(".exe") == Some(program))
}

/// Splits one logical line of `make -n` output into the shell commands it runs: at `;`, `&&`,
/// `||` and a newline, outside quotes, so a probe, a `cargo metadata` and the real command that
/// share a line are judged one by one.
///
/// ```text
/// shell_commands("a && b; c \"x;y\"") -> ["a ", " b", " c \"x;y\""]
/// ```
pub fn shell_commands(line: &str) -> Vec<String> {
    let mut commands = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (_, '\\') => {
                current.push(c);
                current.extend(chars.next());
            }
            (Some(open), _) => {
                current.push(c);
                if c == open {
                    quote = None;
                }
            }
            (None, '\'' | '"') => {
                current.push(c);
                quote = Some(c);
            }
            (None, ';') => commands.push(std::mem::take(&mut current)),
            (None, '&' | '|') if chars.peek() == Some(&c) => {
                chars.next();
                commands.push(std::mem::take(&mut current));
            }
            _ => current.push(c),
        }
    }
    commands.push(current);
    commands
}

/// Returns a command without the shell keywords that lead it: `then`, `else`, `do` and the like.
pub fn without_leading_keywords(command: &str) -> &str {
    let mut rest = command.trim();
    while let Some((word, after)) = rest.split_once(char::is_whitespace) {
        if matches!(
            word,
            "if" | "then" | "else" | "elif" | "do" | "while" | "until" | "!" | "{" | "("
        ) {
            rest = after.trim_start();
        } else {
            break;
        }
    }
    rest
}

/// Returns the leading `NAME=value` assignments of a command line, where a value is double quoted,
/// single quoted or a bare word, up to the first word that is not an assignment.
///
/// ```text
/// leading_assignments("A=\"x y\" B=z cargo test") == [("A", "x y"), ("B", "z")]
/// leading_assignments("cargo test")               == []
/// ```
pub fn leading_assignments(command: &str) -> Vec<(String, String)> {
    let mut rest = command.trim_start();
    let mut found = Vec::new();
    while let Some((name, after)) = rest.split_once('=') {
        let is_name = name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !is_name {
            break;
        }
        let (value, remainder) = split_value(after);
        found.push((name.to_owned(), value.to_owned()));
        rest = remainder.trim_start();
    }
    found
}

/// Splits the text after an `=` into a quoted or bare value and the rest.
fn split_value(after: &str) -> (&str, &str) {
    let quoted = |quote: char| {
        after
            .strip_prefix(quote)
            .map(|body| body.split_once(quote).unwrap_or((body, "")))
    };
    quoted('"')
        .or_else(|| quoted('\''))
        .unwrap_or_else(|| after.split_once(char::is_whitespace).unwrap_or((after, "")))
}

/// Returns the command line after its leading `NAME=value` assignments.
fn after_assignments(command: &str) -> &str {
    let mut rest = command.trim_start();
    while let Some((name, after)) = rest.split_once('=') {
        let is_name = name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !is_name {
            break;
        }
        rest = split_value(after).1.trim_start();
    }
    rest
}

/// Returns the program a shell command executes: its first word after any leading assignments and
/// any `env` wrapper with its `-i` and `-u NAME` options and its own assignments. A word that only
/// appears as an argument (`echo whitaker --all`) is not the program, so it does not count as
/// running it.
///
/// ```text
/// executed_program("A=1 cargo clippy")                   == Some("cargo")
/// executed_program("env -u X Y=\"a b\" whitaker --all")  == Some("whitaker")
/// executed_program("echo whitaker --all")                == Some("echo")
/// ```
pub fn executed_program(command: &str) -> Option<&str> {
    let rest = after_wrapper(command);
    let (word, _) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if word.is_empty() { None } else { Some(word) }
}

/// Returns the arguments a shell command passes to the program it executes, after leading
/// assignments and any `env` wrapper. Quotes are removed, and a quoted word remains one argument,
/// so a flag inside an environment value cannot be mistaken for a program argument.
///
/// ```text
/// executed_arguments("A=1 whitaker --all -- --all-targets") == ["--all", "--", "--all-targets"]
/// executed_arguments("env -u X Y=\"a b\" whitaker --all")   == ["--all"]
/// executed_arguments("whitaker --note \"a #b\" --all")      == ["--note", "a #b", "--all"]
/// ```
pub fn executed_arguments(command: &str) -> Vec<String> {
    let mut words = split_words(after_wrapper(command));
    if !words.is_empty() {
        words.remove(0);
    }
    words
}

/// Returns the command text from its program word, after leading assignments and any `env`
/// wrapper with its options and assignments.
fn after_wrapper(command: &str) -> &str {
    let mut rest = after_assignments(command.trim());
    loop {
        let (word, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if word.is_empty() || !names_program(word, "env") {
            return rest;
        }
        rest = skip_env_arguments(after.trim_start());
    }
}

/// Splits shell words on unquoted whitespace, removing quotes and treating a backslash as an
/// escape. The recipes this contract reads are single-line POSIX shell, so this does not expand
/// variables or implement the full shell grammar.
fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (_, '\\') => push_escaped(&mut chars, &mut current),
            (Some(open), ch) if ch == open => quote = None,
            (None, '\'' | '"') => quote = Some(c),
            (Some(_), ch) => current.push(ch),
            (None, ch) => push_unquoted(ch, &mut current, &mut words),
        }
    }
    push_word(&mut current, &mut words);
    words
}

/// Appends the character an unquoted backslash escapes, when one follows.
fn push_escaped(chars: &mut std::str::Chars<'_>, current: &mut String) {
    if let Some(escaped) = chars.next() {
        current.push(escaped);
    }
}

/// Handles one unquoted character: whitespace ends the current word, and anything else extends it.
fn push_unquoted(ch: char, current: &mut String, words: &mut Vec<String>) {
    if ch.is_whitespace() {
        push_word(current, words);
    } else {
        current.push(ch);
    }
}

/// Moves a non-empty current word into the finished list.
fn push_word(current: &mut String, words: &mut Vec<String>) {
    if !current.is_empty() {
        words.push(std::mem::take(current));
    }
}

/// Skips the options and assignments an `env` wrapper takes before the program it runs.
fn skip_env_arguments(mut rest: &str) -> &str {
    loop {
        if let Some(after) = rest.strip_prefix("-i ") {
            rest = after.trim_start();
        } else if let Some(after) = rest.strip_prefix("-u ") {
            rest = after
                .trim_start()
                .split_once(char::is_whitespace)
                .map_or("", |(_, tail)| tail)
                .trim_start();
        } else {
            let stripped = after_assignments(rest);
            if stripped.len() == rest.len() {
                return rest;
            }
            rest = stripped;
        }
    }
}

/// Returns the command without a trailing shell comment: from the first unquoted `#` that starts a
/// word (after whitespace, tab included) to the end of the line. A `#` inside quotes, or inside a
/// word such as `a#b`, is not a comment.
///
/// ```text
/// without_comment("whitaker --all # --all-targets")  == "whitaker --all "
/// without_comment("whitaker --all\t# --all-targets") == "whitaker --all\t"
/// without_comment("whitaker --note \"a #b\" --all")  == "whitaker --note \"a #b\" --all"
/// ```
pub fn without_comment(command: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut after_space = true;
    for (index, c) in command.char_indices() {
        if quote.is_none() && opens_comment(c, after_space) {
            return command.get(..index).unwrap_or(command);
        }
        quote = next_quote_state(quote, c);
        after_space = c.is_whitespace();
    }
    command
}

/// Whether `c` starts a shell comment: a `#` at the start of a word.
fn opens_comment(c: char, after_space: bool) -> bool { c == '#' && after_space }

/// The quote state after reading `c`: a matching character closes an open
/// quote, and a quote character opens one when none is open.
fn next_quote_state(quote: Option<char>, c: char) -> Option<char> {
    match quote {
        Some(open) if c == open => None,
        Some(open) => Some(open),
        None if c == '\'' || c == '"' => Some(c),
        None => None,
    }
}
