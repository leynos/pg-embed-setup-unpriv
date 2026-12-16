//! Failure contracts for the documented-example fence loader.
//!
//! The loader is what makes "every example is tested" enforceable, so its own
//! refusals are tested here: an unmarked, unterminated, unlabelled or
//! duplicated example must fail the load rather than slip past it.

pub mod documentation_examples;

use color_eyre::eyre::{Result, ensure, eyre};
use documentation_examples::{Document, load_documented_examples, parse_document};
use proptest::prelude::*;
use rstest::rstest;

/// Wrap fixture text as a document named `fixture.md`.
fn fixture(contents: &str) -> Document<'_> {
    Document {
        source: "fixture.md",
        contents,
    }
}

#[rstest]
#[case::unclosed_marker("<!-- tested-example: broken", "malformed tested-example marker")]
#[case::missing_colon("<!-- tested-example broken -->", "malformed tested-example marker")]
#[case::empty_identifier(
    "<!-- tested-example: -->\n```toml\nkey = 1\n```\n",
    "tested-example identifier must not be empty"
)]
#[case::unmarked_backtick_fence("```toml\nkey = 1\n```\n", "missing a tested-example marker")]
#[case::unmarked_tilde_fence("~~~toml\nkey = 1\n~~~\n", "missing a tested-example marker")]
#[case::unmarked_indented_fence(
    "1. Step\n\n   ```toml\n   key = 1\n   ```\n",
    "missing a tested-example marker"
)]
#[case::unterminated_fence(
    "<!-- tested-example: sample -->\n```toml\nkey = 1\n",
    "fence is not terminated"
)]
#[case::marker_without_fence("<!-- tested-example: sample -->\n", "marker has no fence")]
#[case::marker_before_prose(
    "<!-- tested-example: sample -->\nprose\n",
    "expected an opening fence after marker"
)]
#[case::fence_without_language(
    "<!-- tested-example: sample -->\n```\nkey = 1\n```\n",
    "fence should declare a language"
)]
#[case::duplicate_identifier(
    concat!(
        "<!-- tested-example: repeated -->\n```toml\nkey = 1\n```\n",
        "<!-- tested-example: repeated -->\n```toml\nkey = 1\n```\n"
    ),
    "duplicate tested-example identifier"
)]
fn malformed_documented_examples_are_rejected(
    #[case] contents: &str,
    #[case] expected_message: &str,
) -> Result<()> {
    let Err(error) = parse_document(fixture(contents)) else {
        return Err(eyre!("a malformed documented example should be rejected"));
    };
    ensure!(
        error.to_string().contains(expected_message),
        "expected '{expected_message}' in '{error}'"
    );
    Ok(())
}

/// An indented example inside a numbered step loads without its indentation.
#[test]
fn indented_examples_lose_their_indentation() -> Result<()> {
    let contents = concat!(
        "1. Step\n\n",
        "   <!-- tested-example: step -->\n\n",
        "   ```bash,no_run\n",
        "   if true; then\n",
        "     echo ok\n",
        "   fi\n",
        "   ```\n",
    );
    let examples = parse_document(fixture(contents))?;
    let [example] = examples.as_slice() else {
        return Err(eyre!("expected one example, got {examples:?}"));
    };
    ensure!(example.id == "step", "id: {}", example.id);
    ensure!(
        example.language() == "bash",
        "language: {}",
        example.language()
    );
    ensure!(example.has_attribute("no_run"), "info: {}", example.info);
    ensure!(
        example.body == "if true; then\n  echo ok\nfi\n",
        "body: {:?}",
        example.body
    );
    Ok(())
}

/// The opening and closing fence need not have identical indentation.
#[rstest]
#[case("1. ", 1)]
#[case("10. ", 0)]
#[case("- ", 3)]
fn list_closers_use_the_content_column(#[case] marker: &str, #[case] extra: usize) -> Result<()> {
    let indent = " ".repeat(marker.len());
    let padding = " ".repeat(extra);
    let doc = format!(
        "{marker}Step\n\n{indent}<!-- tested-example: list \
         -->\n\n{indent}~~~sh\n{indent}true\n{indent}{padding}~~~\n"
    );
    let examples = parse_document(fixture(&doc))?;
    let example = examples
        .first()
        .ok_or_else(|| eyre!("missing list example"))?;
    ensure!(
        example.body == "true\n",
        "unexpected body: {:?}",
        example.body
    );
    Ok(())
}

/// A longer fence may quote a shorter one without closing early.
#[test]
fn a_four_backtick_fence_keeps_its_inner_fence() -> Result<()> {
    let contents = concat!(
        "<!-- tested-example: nested -->\n",
        "````markdown\n",
        "```sh\n",
        "make test\n",
        "```\n",
        "````\n",
    );
    let examples = parse_document(fixture(contents))?;
    let [example] = examples.as_slice() else {
        return Err(eyre!("expected one example, got {examples:?}"));
    };
    ensure!(
        example.body == "```sh\nmake test\n```\n",
        "body: {:?}",
        example.body
    );
    Ok(())
}

/// The published documents load, and each contributes at least one example.
#[test]
fn published_documents_load_with_examples_in_each() -> Result<()> {
    let examples = load_documented_examples()?;
    for document in documentation_examples::DOCUMENTS {
        ensure!(
            examples.iter().any(|example| example.source == *document),
            "{document} should hold at least one tested example"
        );
    }
    Ok(())
}

#[rstest]
#[case("    ")]
#[case("\t")]
fn indented_delimiter_is_body_text(#[case] indent: &str) -> Result<()> {
    let doc = format!("<!-- tested-example: body -->\n~~~sh\n{indent}~~~\n   ~~~\n");
    let examples = parse_document(fixture(&doc))?;
    let example = examples.first().ok_or_else(|| eyre!("missing example"))?;
    ensure!(
        example.body == format!("{indent}~~~\n"),
        "lost indentation: {:?}",
        example.body
    );
    Ok(())
}

proptest! {
    /// Only a long enough closing fence consumes the delimiter line.
    #[test]
    fn shorter_runs_survive_dedenting(
        delimiter in prop::sample::select(vec!["`", "~"]),
        (width, inner) in (3usize..=32).prop_flat_map(|n| (Just(n), 1..n)),
        indent in " {0,3}",
        body in "[a-zA-Z0-9 ._]{0,80}",
    ) {
        let fence = delimiter.repeat(width);
        let short = delimiter.repeat(inner);
        let doc = format!(
            "{indent}<!-- tested-example: nested -->\n{indent}{fence}rust\n{indent}{body}\n{indent}{short}\n{indent}{fence}\n"
        );
        let examples = parse_document(fixture(&doc)).expect("valid marked fence");
        prop_assert_eq!(examples.len(), 1);
        let example = examples.first().expect("one example");
        prop_assert_eq!(&example.body, &format!("{body}\n{short}\n"));
    }

    /// The parser must count every distinct marker and reject a repeated one.
    #[test]
    fn marker_ids_are_unique(
        (count, repeated) in (1usize..=32).prop_flat_map(|n| (Just(n), 0..n)),
    ) {
        let block = |id: usize| format!("<!-- tested-example: id-{id} -->\n~~~sh\ntrue\n~~~\n");
        let mut doc: String = (0..count).map(block).collect();
        let examples = parse_document(fixture(&doc)).expect("unique identifiers");
        prop_assert_eq!(examples.len(), count);
        doc.push_str(&block(repeated));
        let error = parse_document(fixture(&doc)).expect_err("duplicate marker");
        prop_assert!(error.to_string().contains("duplicate tested-example identifier"));
    }

    /// An unmarked example must never silently escape its contract.
    #[test]
    fn bare_fences_are_rejected(
        delimiter in prop::sample::select(vec!["`", "~"]),
        width in 3usize..=32,
        indent in " {0,3}",
    ) {
        let fence = delimiter.repeat(width);
        let doc = format!("{indent}{fence}sh\ntrue\n{indent}{fence}\n");
        let error = parse_document(fixture(&doc)).expect_err("unmarked fence");
        prop_assert!(error.to_string().contains("missing a tested-example marker"));
    }
}
