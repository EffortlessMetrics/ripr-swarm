#![cfg(not(ripr_lib_test_skip = "analysis::classify::panic_text_change"))]
use super::*;

fn text(value: &str) -> Option<String> {
    Some(value.to_string())
}

#[test]
fn only_a_changed_expect_text_is_a_panic_text_change() {
    for (old, new, pairs) in [
        (
            r#"v.pop().expect("a")"#,
            r#"v.pop().expect("b")"#,
            Some(vec![(text("a"), text("b"))]),
        ),
        (
            r#"v.pop().unwrap()"#,
            r#"v.pop().expect("b")"#,
            Some(vec![(None, text("b"))]),
        ),
        (
            r#"v.pop().expect_err("a");"#,
            r#"v.pop().unwrap_err();"#,
            Some(vec![(text("a"), None)]),
        ),
        // Spacing, a comment and a trailing comma are not code.
        (
            r#"  x.expect("a") + 1"#,
            r#"x.expect( "b", ) + 1 // why"#,
            Some(vec![(text("a"), text("b"))]),
        ),
        // Only the call that differs is reported.
        (
            r#"a.expect("a") + b.expect("c")"#,
            r#"a.expect("a") + b.expect("d")"#,
            Some(vec![(text("c"), text("d"))]),
        ),
        // The value changes as well.
        (r#"v.pop().expect("a")"#, r#"v.first().expect("b")"#, None),
        (
            r#"v.pop().expect("a") + 1"#,
            r#"v.pop().expect("b") + 2"#,
            None,
        ),
        (r#"v.unwrap()"#, r#"v.unwrap_err()"#, None),
        // Another literal is a value.
        (
            r#"v.find("a").expect("x")"#,
            r#"v.find("b").expect("x")"#,
            None,
        ),
        (r#"v.unwrap_or("a")"#, r#"v.unwrap_or("b")"#, None),
        (r#"v.expect(a("x"))"#, r#"v.expect(a("y"))"#, None),
        // A literal that does not end on its line is not read.
        (r#"v.expect("a"), "open"#, r#"v.expect("b"), "other"#, None),
        // Nothing changes.
        (r#"v.expect("a")"#, r#"v.expect("a")"#, None),
    ] {
        assert_eq!(changed_texts(old, new), pairs, "{old} -> {new}");
    }
}

#[test]
fn a_literal_reads_the_text_only_when_it_tells_old_from_new() {
    for (literal, old, new, separates) in [
        (
            "empty vector",
            text("no value left"),
            text("empty vector"),
            true,
        ),
        ("vector", text("no value left"), text("empty vector"), true),
        (
            "empty vector: ParseError",
            text("no value left"),
            text("empty vector"),
            true,
        ),
        ("called `Option::unwrap()`", None, text("empty"), true),
        // In both texts, or in neither.
        ("vector", text("bad vector"), text("empty vector"), false),
        ("other", text("no value left"), text("empty vector"), false),
    ] {
        assert_eq!(
            literal_separates(literal, &old, &new),
            separates,
            "{literal}: {old:?} -> {new:?}"
        );
    }
}

#[test]
fn a_line_inside_a_string_literal_is_not_code() {
    let source = "fn f() -> &'static str {\n    \"\n    v.expect(a)\n\"\n}\n";
    for (line, inside) in [(1, false), (2, false), (3, true), (4, true), (5, false)] {
        assert_eq!(line_starts_inside_a_token(source, line), inside, "{line}");
    }
}
