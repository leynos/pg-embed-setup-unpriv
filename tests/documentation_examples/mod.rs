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

use std::{collections::HashSet, ops::Range};

use cap_std::{ambient_authority, fs::Dir};
use color_eyre::eyre::{Context, ContextCompat, Result, bail, ensure};
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};

/// The documents whose every fence must carry a marker.
pub const DOCUMENTS: &[&str] = &[
    "README.md",
    "docs/users-guide.md",
    "docs/v0-9-0-migration-guide.md",
    "docs/v0-10-0-migration-guide.md",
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
    let mut examples = Vec::new();
    let mut ids = HashSet::new();
    let mut marker = None;
    let mut events = Parser::new(document.contents).into_offset_iter();
    while let Some((event, span)) = events.next() {
        match event {
            Event::Html(html) if html.trim_start().starts_with("<!-- tested-example") => {
                document.reject_orphan(marker)?;
                let next = document.marker(span)?;
                ensure!(
                    ids.insert(next.id),
                    "duplicate tested-example identifier '{}'",
                    next.id
                );
                marker = Some(next);
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                let opening = document.opening(marker.take(), span, &info)?;
                let body = opening.read_body(&mut events)?;
                examples.push(DocumentedExample {
                    id: opening.id.to_owned(),
                    source: document.source.to_owned(),
                    info: info.into_string(),
                    body,
                });
            }
            _ => {}
        }
    }
    document.reject_orphan(marker)?;
    Ok(examples)
}

#[derive(Clone, Copy)]
struct Marker<'a> {
    id: &'a str,
    end: usize,
}

impl<'a> Document<'a> {
    fn marker(self, span: Range<usize>) -> Result<Marker<'a>> {
        let end = span.end;
        let id = self
            .contents
            .get(span)
            .map(str::trim)
            .and_then(|line| line.strip_prefix(MARKER_PREFIX))
            .and_then(|value| value.strip_suffix(MARKER_SUFFIX))
            .filter(|value| !value.contains(MARKER_SUFFIX))
            .with_context(|| {
                format!(
                    "{}: malformed tested-example marker at byte {end}",
                    self.source
                )
            })?
            .trim();
        ensure!(
            !id.is_empty(),
            "{}: tested-example identifier must not be empty",
            self.source
        );
        Ok(Marker { id, end })
    }

    fn reject_orphan(self, pending: Option<Marker<'_>>) -> Result<()> {
        let Some(marker) = pending else {
            return Ok(());
        };
        let tail = self
            .contents
            .get(marker.end..)
            .context("invalid marker span")?;
        ensure!(
            !tail.trim().is_empty(),
            "{}: marker has no fence",
            self.source
        );
        bail!(
            "{}: expected an opening fence after marker '{}'",
            self.source,
            marker.id
        )
    }

    fn opening(
        self,
        pending: Option<Marker<'a>>,
        span: Range<usize>,
        info: &str,
    ) -> Result<Opening<'a>> {
        let source = self.source;
        let marker = pending.with_context(|| {
            format!(
                "{source}:{} fence is missing a tested-example marker",
                span.start
            )
        })?;
        let gap = self
            .contents
            .get(marker.end..span.start)
            .context("invalid marker position")?;
        ensure!(
            gap.trim().is_empty(),
            "{source}: expected an opening fence after marker '{}'",
            marker.id
        );
        ensure!(
            !info.is_empty(),
            "{source}: fence should declare a language"
        );
        let raw = self
            .contents
            .get(span.clone())
            .context("invalid fenced block span")?;
        Ok(Opening {
            id: marker.id,
            source,
            span,
            raw,
        })
    }
}

/// CommonMark implicitly closes a block at end of input or list item. The
/// guides require an explicit closing delimiter outside the last text event.
struct Opening<'a> {
    id: &'a str,
    source: &'a str,
    span: Range<usize>,
    raw: &'a str,
}

impl Opening<'_> {
    fn read_body<'a>(
        &self,
        events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>,
    ) -> Result<String> {
        let mut body = String::new();
        let mut last_text_end = self.span.start;
        for (event, range) in events {
            match event {
                Event::Text(text) => {
                    body.push_str(&text);
                    last_text_end = range.end;
                }
                Event::End(TagEnd::CodeBlock) => break,
                _ => bail!("unexpected event in code example '{}'", self.id),
            }
        }
        let has_closer = self
            .raw
            .rsplit_once('\n')
            .is_some_and(|(_, last)| last.trim_end().ends_with(['~', '`']));
        ensure!(
            last_text_end < self.span.end && has_closer,
            "{}: fence is not terminated for '{}'",
            self.source,
            self.id
        );
        Ok(body)
    }
}
