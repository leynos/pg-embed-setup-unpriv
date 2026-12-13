//! Property coverage for the tested-example fence and marker parser.
//!
//! The generators round-trip supported fences, reject bad closing runs, and
//! tie the marker-identifier judgement to the characters an identifier may
//! contain. The sibling `root_playbook` module keeps the loader itself within
//! the line budget.

use proptest::prelude::*;

use super::playbook::parse_examples;

proptest! {
    /// Any supported fence pair preserves its generated body.
    #[test]
    fn fence_bodies_round_trip(
        character in prop::sample::select(vec!['`', '~']),
        length in 3usize..=6,
        body in "[a-z0-9 ,.!?\\-]{0,80}",
    ) {
        let opener = character.to_string().repeat(length);
        let closer = character.to_string().repeat(length + 1);
        let doc = format!(
            "<!-- tested-example: generated -->\n{opener}bash\n{body}\n{closer}\n"
        );
        let examples = parse_examples(&doc);
        prop_assert_eq!(examples.len(), 1);
        let example = examples.first().expect("one parsed example");
        prop_assert_eq!(example.id(), "generated");
        prop_assert_eq!(example.language(), "bash");
        let expected = format!("{body}\n");
        prop_assert_eq!(example.script().text(), expected.as_str());
    }

    /// A closing run shorter than the opening run leaves the fence
    /// unterminated. Each bad closer is tested on its own, so a regression in
    /// one case cannot be hidden by the other case's panic.
    #[test]
    fn short_closer_is_rejected(
        character in prop::sample::select(vec!['`', '~']),
        length in 3usize..=6,
        short_by in 1usize..=3,
    ) {
        let opener = character.to_string().repeat(length);
        let shorter = character.to_string().repeat(length - short_by);
        let doc = format!(
            "<!-- tested-example: generated -->\n{opener}bash\nbody\n{shorter}\n"
        );
        let rejected = std::panic::catch_unwind(|| parse_examples(&doc));
        prop_assert!(rejected.is_err(), "a short closing run must not parse: {doc:?}");
    }

    /// A closing run of the other fence character leaves the fence
    /// unterminated, tested independently of the short-closer case.
    #[test]
    fn mismatched_closer_is_rejected(
        character in prop::sample::select(vec!['`', '~']),
        length in 3usize..=6,
    ) {
        let opener = character.to_string().repeat(length);
        let other = if character == '`' { '~' } else { '`' };
        let mismatched = other.to_string().repeat(length);
        let doc = format!(
            "<!-- tested-example: generated -->\n{opener}bash\nbody\n{mismatched}\n"
        );
        let rejected = std::panic::catch_unwind(|| parse_examples(&doc));
        prop_assert!(
            rejected.is_err(),
            "a mismatched closing run must not parse: {doc:?}"
        );
    }

    /// Only lowercase ASCII letters, digits, and hyphens name an example.
    #[test]
    fn invalid_marker_identifiers_are_rejected(
        id in "[A-Za-z0-9_ .:/-]{1,20}",
    ) {
        let is_valid = !id.is_empty()
            && id
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-');
        let doc = format!("<!-- tested-example: {id} -->\n```bash\ntrue\n```\n");
        let parsed = std::panic::catch_unwind(|| parse_examples(&doc));
        prop_assert_eq!(
            parsed.is_ok(),
            is_valid,
            "identifier {:?} judgement must match its characters",
            id,
        );
    }
}
