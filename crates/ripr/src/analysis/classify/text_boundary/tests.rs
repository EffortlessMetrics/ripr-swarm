#![cfg(not(ripr_lib_test_skip = "analysis::classify::text_boundary"))]
use super::origin::{Position, text_origin};
use super::{changed_characters, character, holding_text};
use crate::analysis::rust_index::summarize_file;
use std::path::PathBuf;

fn held(position: Position, boundaries: &[&str], argument: &str) -> Option<String> {
    let wanted = boundaries
        .iter()
        .map(|literal| Some((position, character(literal)?)))
        .collect::<Option<Vec<_>>>()?;
    holding_text(&wanted, argument)
}

#[test]
fn a_text_holds_a_boundary_only_where_the_comparison_reads() {
    use Position::{Any, Byte, Char, Last};
    for (position, boundaries, argument, expected) in [
        (Any, &["b'9'"][..], r#""192a""#, Some(r#""192a""#)),
        (Any, &["'9'"], r#"&"192a".to_string()"#, Some(r#""192a""#)),
        (Any, &["'9'"], r#"String::from("9")"#, Some(r#""9""#)),
        (Any, &["b'9'"], r#"b"9""#, Some(r#"b"9""#)),
        (Any, &["'9'"], r#"b"9""#, Some(r#"b"9""#)),
        (Any, &[r"b'\n'"], r#""a\nb""#, Some(r#""a\nb""#)),
        (Any, &["'é'"], r#""café""#, Some(r#""café""#)),
        (Any, &["b'0'", "b'9'"], r#""190""#, Some(r#""190""#)),
        (Byte(1), &["b'9'"], r#""192a""#, Some(r#""192a""#)),
        (Char(1), &["'9'"], r#""é9""#, Some(r#""é9""#)),
        (Last, &["'a'"], r#""192a""#, Some(r#""192a""#)),
        // The text holds the character at another place.
        (Byte(0), &["b'9'"], r#""192a""#, None),
        (Byte(1), &["'9'"], r#""é9""#, None),
        (Byte(9), &["b'9'"], r#""192a""#, None),
        (Last, &["'9'"], r#""192a""#, None),
        // The boundary is absent, or only its escape letter is there.
        (Any, &["b'9'"], r#""128a""#, None),
        (Any, &["b'0'", "b'9'"], r#""19""#, None),
        (Any, &["'n'"], r#""a\nb""#, None),
        // The call may change the text before the owner sees it.
        (Any, &["'9'"], r#""192".replace('9', "8")"#, None),
        (Any, &["'9'"], r#"load("192")"#, None),
        (Any, &["'9'"], r#"format!("192{x}")"#, None),
        (Any, &[], r#""192a""#, None),
    ] {
        assert_eq!(
            held(position, boundaries, argument).as_deref(),
            expected,
            "{position:?} {boundaries:?} in {argument}"
        );
    }
}

#[test]
fn only_the_changed_comparisons_name_a_character_boundary() {
    for (new, old, expected) in [
        (
            "digit < b'0' || digit >= b'9'",
            Some("digit < b'0' || digit > b'9'"),
            Some(vec![("digit", "b'9'")]),
        ),
        (
            "b[4] == b'-'",
            Some("b[4] != b'-'"),
            Some(vec![("b[4]", "b'-'")]),
        ),
        ("'0' <= c", Some("'0' < c"), Some(vec![("c", "'0'")])),
        (
            "*c >= '0' && *c <= '9'",
            None,
            Some(vec![("c", "'0'"), ("c", "'9'")]),
        ),
        // The changed condition compares with something else.
        ("i >= 2 && b == b'f'", Some("i > 2 && b == b'f'"), None),
        ("done && b == b'f'", Some("!open && b == b'f'"), None),
        ("i >= 2 && b == b'f'", None, None),
        ("c == separator", Some("c != separator"), None),
        ("c >= b'a' + offset", Some("c > b'a' + offset"), None),
        ("n > 9", Some("n >= 9"), None),
        ("name == \"9\"", Some("name != \"9\""), None),
    ] {
        let expected = expected.map(|found| {
            found
                .into_iter()
                .map(|(operand, literal)| (operand.to_string(), literal.to_string()))
                .collect::<Vec<_>>()
        });
        assert_eq!(changed_characters(new, old), expected, "{new}");
    }
}

fn origin(signature: &str, body: &str, operand: &str) -> Option<Position> {
    let source = format!("fn f({signature}) {{\n{body}\n}}\n");
    let owner = summarize_file(PathBuf::from("src/lib.rs"), source)
        .functions
        .into_iter()
        .find(|function| function.name == "f")?;
    text_origin(&owner, operand).map(|(parameter, position)| {
        assert_eq!(parameter, "s");
        position
    })
}

#[test]
fn a_compared_operand_is_traced_to_the_text_it_reads() {
    for (body, operand, expected) in [
        ("for c in s.chars() { hit(c); }", "c", Position::Any),
        (
            "for (i, c) in s.char_indices() { hit(i, c); }",
            "c",
            Position::Any,
        ),
        ("s.bytes().all(|c| c > b'9')", "c", Position::Any),
        ("s.trim_matches(|c: char| c == '.')", "c", Position::Any),
        (
            "let mut it = s.chars().peekable();\nwhile let Some(&c) = it.peek() { hit(c); }",
            "c",
            Position::Any,
        ),
        (
            "let mut it = s.chars();\nloop { match it.next() { Some('[') => { let c = it.next().unwrap(); hit(c) } _ => break } }",
            "c",
            Position::Any,
        ),
        (
            "let b = s.as_bytes();\nfor i in 0..b.len() { hit(b[i]); }",
            "b[i]",
            Position::Any,
        ),
        (
            "let mut i = 0;\nwhile let Some(c) = s.as_bytes().get(i).copied() { i += 1; }",
            "c",
            Position::Any,
        ),
        (
            "let mut rest = s.as_bytes();\nwhile let Some(c) = rest.first() { rest = &rest[1..]; }",
            "c",
            Position::Any,
        ),
        ("let b = s.as_bytes();", "b[4]", Position::Byte(4)),
        ("", "s.as_bytes()[0]", Position::Byte(0)),
        ("let c = s.chars().next().unwrap();", "c", Position::Char(0)),
        ("", "s.chars().nth(2).unwrap()", Position::Char(2)),
        (
            "",
            "unsafe { *s.as_bytes().get_unchecked(0) }",
            Position::Byte(0),
        ),
        ("", "s.bytes().last().unwrap()", Position::Last),
    ] {
        assert_eq!(
            origin("s: &str", body, operand),
            Some(expected),
            "{body} {operand}"
        );
    }
}

#[test]
fn an_operand_from_elsewhere_has_no_text_origin() {
    for (signature, body, operand) in [
        // Another parameter, whatever its type is called.
        ("s: &str, v: Byte", "", "v"),
        ("s: &str, v: (u8, u8)", "", "v.0"),
        (
            "s: &str, v: u32",
            "for d in v.to_string().chars() { hit(d); }",
            "d",
        ),
        // The caller picks the place.
        (
            "s: &str, i: usize",
            "loop { hit(s.as_bytes()[i]); }",
            "s.as_bytes()[i]",
        ),
        // A step that gives another value.
        ("s: &str", "let n = s.len() as u8;", "n"),
        ("s: &str", "let c = first_of(s);", "c"),
        ("s: &str", "s.chars().map(up).all(|c| c > '9')", "c"),
        ("s: &str", "let c = s.as_bytes()[0] + 1;", "c"),
        // One of its bindings comes from elsewhere.
        (
            "s: &str",
            "for c in s.chars() { hit(c); }\nfor c in OTHER.chars() { hit(c); }",
            "c",
        ),
        ("s: &str", "let mut c = s.as_bytes()[0];\nc = b'x';", "c"),
        ("s: &str", "let mut c = s.as_bytes()[0];\nc += 1;", "c"),
        // An iterator that moved an unknown distance, with no loop.
        (
            "s: &str",
            "let mut it = s.chars();\nit.next();\nlet c = it.next().unwrap();",
            "c",
        ),
        ("s: &str", "", "self.sep"),
        ("s: Wrapper", "let c = s.as_bytes()[0];", "c"),
    ] {
        assert_eq!(origin(signature, body, operand), None, "{body} {operand}");
        // The owner itself was read: a plain element in it is traced.
        let read = format!("{body}\nlet plain = s.as_bytes()[0];");
        if signature.starts_with("s: &str") {
            assert_eq!(
                origin(signature, &read, "plain"),
                Some(Position::Byte(0)),
                "{body}"
            );
        }
    }
}
