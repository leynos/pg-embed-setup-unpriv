//! Loads fenced examples from the user-facing Markdown for executable tests.
//!
//! Every fence in `README.md`, `docs/users-guide.md`, and the current
//! migration guide must be preceded by a `tested-example` marker carrying a
//! stable identifier. The tests that share this module read the published
//! text rather than a copied fixture, so an example cannot drift from the
//! behaviour it claims without a test failing.
//!
//! The approach follows `leynos/netsuke`. One difference is deliberate: a
//! marker and its fence may be indented, because this guide keeps some
//! examples inside numbered steps. The indentation is removed from the body.

use std::collections::HashSet;

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Context, ContextCompat, Result, bail, ensure};

/// The documents whose every fence must carry a marker.
pub const DOCUMENTS: &[&str] = &[
    "README.md",
    "docs/users-guide.md",
    "docs/v0-9-0-migration-guide.md",
];

const MARKER_PREFIX: &str = "<!-- tested-example:";
const MARKER_SUFFIX: &str = "-->";

/// One marked fenced example loaded from a user-facing document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentedExample {
    /// Stable identifier declared by the `tested-example` marker.
    pub id: String,
    /// Repository-relative path of the document that holds the example.
    pub source: String,
    /// The fence's info string, such as `rust,no_run`.
    pub info: String,
    /// Exact text inside the fence, less the fence's own indentation, with a
    /// trailing newline.
    pub body: String,
}

impl DocumentedExample {
    /// The fence language: the info string up to its first comma.
    #[must_use]
    pub fn language(&self) -> &str { self.info.split(',').next().unwrap_or_default().trim() }

    /// Whether the info string carries `attribute`, such as `no_run`.
    #[must_use]
    pub fn has_attribute(&self, attribute: &str) -> bool {
        self.info
            .split(',')
            .skip(1)
            .any(|item| item.trim() == attribute)
    }
}

/// Load every marked example and reject unmarked or duplicate fences.
///
/// # Errors
///
/// Returns an error when a document cannot be read, a marker is malformed, a
/// fence is unmarked or unterminated, or an identifier is duplicated.
pub fn load_documented_examples() -> Result<Vec<DocumentedExample>> {
    let root = Dir::open_ambient_dir(env!("CARGO_MANIFEST_DIR"), ambient_authority())
        .context("open the repository root")?;
    let mut examples = Vec::new();
    for path in DOCUMENTS {
        let contents = root
            .read_to_string(path)
            .with_context(|| format!("read {path}"))?;
        let document = Document {
            source: path,
            contents: &contents,
        };
        examples.extend(parse_document(document)?);
    }
    let mut ids = HashSet::new();
    for example in &examples {
        ensure!(
            ids.insert(example.id.as_str()),
            "duplicate tested-example identifier '{}'",
            example.id
        );
    }
    Ok(examples)
}

/// Load the documented example identified by `id`.
///
/// # Errors
///
/// Returns an error when the documents are invalid or `id` is absent.
pub fn documented_example(id: &str) -> Result<DocumentedExample> {
    load_documented_examples()?
        .into_iter()
        .find(|example| example.id == id)
        .with_context(|| format!("documented example '{id}' should exist"))
}

/// A Markdown document to parse: its name, for messages, and its text.
#[derive(Clone, Copy, Debug)]
pub struct Document<'a> {
    /// The path the examples are reported under.
    pub source: &'a str,
    /// The Markdown text.
    pub contents: &'a str,
}

/// Parse one document, rejecting any fence that has no marker.
///
/// # Errors
///
/// Returns an error when a marker is malformed or has no fence, a fence is
/// unmarked, unterminated or declares no language, or an identifier repeats.
pub fn parse_document(document: Document<'_>) -> Result<Vec<DocumentedExample>> {
    let source = document.source;
    let mut lines = document.contents.lines().enumerate();
    let mut examples = Vec::new();
    let mut ids = HashSet::new();

    let mut list = ListColumns::default();
    while let Some((index, line)) = lines.next() {
        let content_column = list.observe(IndentedLine::from(line));
        let Some(id) = parse_marker(line)
            .with_context(|| format!("{source}:{} malformed tested-example marker", index + 1))?
        else {
            ensure!(
                FenceOpening::parse(line).is_none(),
                "{source}:{} fence is missing a tested-example marker",
                index + 1
            );
            continue;
        };
        ensure!(
            !id.is_empty(),
            "{source}:{} tested-example identifier must not be empty",
            index + 1
        );
        ensure!(
            ids.insert(id.to_owned()),
            "duplicate tested-example identifier '{id}'"
        );
        let marker = Marker {
            source,
            index,
            id,
            content_column,
        };
        examples.push(read_marked_example(marker, &mut lines)?);
    }
    Ok(examples)
}

/// Content columns of the list items surrounding a marked example.
/// Blank lines separate blocks without ending the list. Only prose is
/// observed so list-like text inside a code block never changes the stack.
#[derive(Default)]
struct ListColumns(Vec<usize>);

impl ListColumns {
    fn observe(&mut self, line: IndentedLine<'_>) -> usize {
        if !line.text.is_empty() {
            self.0.retain(|column| *column <= line.indent);
            if let Some(width) = line.list_marker_width() {
                self.0.push(line.indent + width);
            }
        }
        self.0.last().copied().unwrap_or_default()
    }
}

/// Retain the space indentation separately from the Markdown content.
#[derive(Clone, Copy)]
struct IndentedLine<'a> {
    indent: usize,
    text: &'a str,
}

impl<'a> From<&'a str> for IndentedLine<'a> {
    fn from(raw: &'a str) -> Self {
        let text = raw.trim_start_matches(' ');
        Self {
            indent: raw.len() - text.len(),
            text,
        }
    }
}

impl IndentedLine<'_> {
    /// Width of a space-padded bullet or ordered marker in the guides.
    fn list_marker_width(self) -> Option<usize> {
        let text = self.text;
        let digits = text.trim_start_matches(|c: char| c.is_ascii_digit());
        let suffix = match text.len() - digits.len() {
            0 => text.strip_prefix(['-', '*', '+'])?,
            1..=9 => digits.strip_prefix(['.', ')'])?,
            _ => return None,
        };
        let padding = suffix.len() - suffix.trim_start_matches(' ').len();
        let width = match padding {
            0 => return None,
            1..=4 => padding,
            _ => 1,
        };
        Some(text.len() - suffix.len() + width)
    }
}

/// A marker line: where it was found and the identifier it carries.
#[derive(Clone, Copy)]
struct Marker<'a> {
    source: &'a str,
    index: usize,
    id: &'a str,
    content_column: usize,
}

fn read_marked_example<'a>(
    marker: Marker<'_>,
    lines: &mut impl Iterator<Item = (usize, &'a str)>,
) -> Result<DocumentedExample> {
    let Marker {
        source,
        index: marker_index,
        id,
        content_column,
    } = marker;
    let (fence_index, fence) = lines
        .find(|(_, line)| !line.trim().is_empty())
        .with_context(|| format!("{source}:{} marker has no fence", marker_index + 1))?;
    let opening = FenceOpening::parse(fence).with_context(|| {
        format!(
            "{source}:{} expected an opening fence after marker",
            fence_index + 1
        )
    })?;
    ensure!(
        !opening.info.is_empty(),
        "{source}:{} fence should declare a language",
        fence_index + 1
    );
    let mut body = String::new();
    for (_, line) in lines {
        if opening.is_closed_by(IndentedLine::from(line), content_column) {
            return Ok(DocumentedExample {
                id: id.to_owned(),
                source: source.to_owned(),
                info: opening.info.to_owned(),
                body,
            });
        }
        body.push_str(opening.strip_indent(line));
        body.push('\n');
    }
    bail!("{source}:{} fence is not terminated", fence_index + 1)
}

/// Read the identifier from a marker line, which may be indented.
fn parse_marker(raw: &str) -> Result<Option<&str>> {
    let line = raw.trim();
    if !line.starts_with("<!-- tested-example") {
        return Ok(None);
    }
    let id = line
        .strip_prefix(MARKER_PREFIX)
        .and_then(|value| value.strip_suffix(MARKER_SUFFIX))
        .context("expected a colon and closing comment delimiter")?
        .trim();
    ensure!(!id.contains("-->"), "unexpected text after marker");
    Ok(Some(id))
}

/// The opening line of a fenced code block.
///
/// A fence is a run of at least three backticks or tildes after optional
/// indentation. It closes only on a line of the same character at least as
/// long, so a longer fence can quote a shorter one.
#[derive(Clone, Copy)]
struct FenceOpening<'a> {
    indent: &'a str,
    delimiter: char,
    run_length: usize,
    info: &'a str,
}

impl<'a> FenceOpening<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let unindented = line.trim_start();
        let indent = line.strip_suffix(unindented)?;
        let delimiter = unindented
            .chars()
            .next()
            .filter(|ch| matches!(ch, '`' | '~'))?;
        let info = unindented.trim_start_matches(delimiter);
        // Both delimiters are one byte, so the byte difference is the run.
        let run_length = unindented.len() - info.len();
        (run_length >= 3).then_some(Self {
            indent,
            delimiter,
            run_length,
            info: info.trim(),
        })
    }

    fn is_closed_by(self, line: IndentedLine<'_>, content_column: usize) -> bool {
        // Up to three spaces may precede the delimiter. A fourth belongs
        // to the example, even when the line consists only of backticks.
        if !(content_column..=content_column + 3).contains(&line.indent) {
            return false;
        }
        let candidate = line.text.trim_end_matches([' ', '\t']);
        candidate.len() >= self.run_length && candidate.chars().all(|ch| ch == self.delimiter)
    }

    /// Remove the fence's indentation from a body line.
    fn strip_indent(self, line: &str) -> &str {
        line.strip_prefix(self.indent)
            .unwrap_or_else(|| line.trim_start())
    }
}
