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

#[test]
fn delimited_contents_at_reads_raw_strings_as_one_unit() {
    for text in [
        // The POSIX shell quote idiom: its inner quotes pair with nothing.
        r##"check(r#"'"'"'"#, 1)"##,
        r##"check(shell_quote("it's"), r#"'it'"'"'s'"#)"##,
        r###"check(br##"a"#)"##, b'"')"###,
        r##"check(cr#"")("#)"##,
        r#"check(r"a\", ")")"#,
    ] {
        let contents = delimited_contents_at(text, "check".len());
        let expected = text
            .strip_prefix("check(")
            .and_then(|rest| rest.strip_suffix(')'));

        assert_eq!(contents.as_deref(), expected, "{text}");
    }
    // An identifier ending in `r` opens no raw string, and an unclosed raw
    // string stays unclosed.
    assert_eq!(delimited_contents_at(r#"check(r"a)"#, "check".len()), None);
}
