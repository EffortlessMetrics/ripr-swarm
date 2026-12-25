#![cfg(not(ripr_lib_test_skip = "analysis::classify::text"))]
use super::*;

#[test]
fn delimited_contents_at_handles_nested_calls_and_strings() {
    let text = r#"score(Ok("a)b"), other(1, 2))"#;

    let contents = delimited_contents_at(text, "score".len());

    assert_eq!(contents.as_deref(), Some(r#"Ok("a)b"), other(1, 2)"#));
}

#[test]
fn delimited_contents_at_returns_none_for_non_delimiter_or_unclosed_text() {
    assert_eq!(delimited_contents_at("score(value)", 0), None);
    assert_eq!(delimited_contents_at("score(value", "score".len()), None);
}

#[test]
fn delimited_contents_at_reads_char_literals_as_one_unit_and_leaves_lifetimes() {
    for (text, expected) in [
        (r#"check(')', "a")"#, r#"')', "a""#),
        (r#"check(b'(', "a")"#, r#"b'(', "a""#),
        (r#"check('"', '\'', ')')"#, r#"'"', '\'', ')'"#),
        // Two lifetimes: pairing their apostrophes would swallow a paren.
        (
            "check(wrap(Held::<'a>), Held::<'a>(y))",
            "wrap(Held::<'a>), Held::<'a>(y)",
        ),
    ] {
        let contents = delimited_contents_at(text, "check".len());

        assert_eq!(contents.as_deref(), Some(expected), "{text}");
    }
}
