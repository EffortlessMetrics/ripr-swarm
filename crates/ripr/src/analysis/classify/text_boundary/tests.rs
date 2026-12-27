#![cfg(not(ripr_lib_test_skip = "analysis::classify::text_boundary"))]
use super::checked::checked_arguments;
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
    use Position::{Any, Byte, Char, From, Last};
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
        (From(1), &["'9'"], r#""192a""#, Some(r#""192a""#)),
        (From(1), &["b'9'"], r#""192a""#, Some(r#""192a""#)),
        // The text holds the character at another place.
        (From(2), &["b'9'"], r#""192a""#, None),
        (From(2), &["'9'"], r#""192a""#, None),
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
        ("!(d > b'9')", Some("d > b'9'"), Some(vec![("d", "b'9'")])),
        ("!done && d > b'9'", Some("done && d > b'9'"), None),
        // A removed condition has no comparison left to read.
        ("d <= b'9'", Some("d >= b'0' && d <= b'9'"), None),
        (
            "d >= b'0' && d <= b'9'",
            Some("d <= b'9'"),
            Some(vec![("d", "b'0'")]),
        ),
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

/// Reads the operand where `f` compares it with `b'9'`. A row places the
/// comparison with `?`, or it stands after `body`.
fn origin(signature: &str, body: &str, operand: &str) -> Option<Position> {
    let compared = format!("if {operand} > b'9' {{ hit(); }}");
    let body = if body.contains('?') {
        body.replacen('?', &compared, 1)
    } else {
        format!("{body}\n{compared}")
    };
    let source = format!("fn f({signature}) {{\n{body}\n}}\n");
    let owner = summarize_file(PathBuf::from("src/lib.rs"), source)
        .functions
        .into_iter()
        .find(|function| function.name == "f")?;
    text_origin(&owner, operand, "b'9'").map(|(parameter, position)| {
        assert_eq!(parameter, "s");
        position
    })
}

#[test]
fn a_compared_operand_is_traced_to_the_text_it_reads() {
    use Position::{Any, Byte, Char, From, Last};
    for (body, operand, expected) in [
        ("for c in s.chars() { ? }", "c", Any),
        ("for (i, c) in s.char_indices() { ? }", "c", Any),
        ("s.bytes().all(|c| { ? true });", "c", Any),
        ("s.trim_matches(|c: char| { ? true });", "c", Any),
        (
            "let mut it = s.chars().peekable();\nwhile let Some(&c) = it.peek() { ? it.next(); }",
            "c",
            Any,
        ),
        (
            "let mut it = s.chars();\nloop { match it.next() { Some('[') => { let c = it.next().unwrap(); ? } _ => break } }",
            "c",
            Any,
        ),
        (
            "let b = s.as_bytes();\nfor i in 0..b.len() { ? }",
            "b[i]",
            Any,
        ),
        (
            "let b = s.as_bytes();\nfor i in 2..b.len() { ? }",
            "b[i]",
            From(2),
        ),
        (
            "let b = s.as_bytes();\nlet mut i = 3;\nwhile i < b.len() { ? i += 1; }",
            "b[i]",
            From(3),
        ),
        ("for c in s.as_bytes()[..].iter() { ? }", "c", Any),
        (
            "let mut i = 0;\nwhile let Some(c) = s.as_bytes().get(i).copied() { ? i += 1; }",
            "c",
            Any,
        ),
        (
            "let mut rest = s.as_bytes();\nwhile let Some(c) = rest.first() { ? rest = &rest[1..]; }",
            "*c",
            Any,
        ),
        ("let b = s.as_bytes();", "b[4]", Byte(4)),
        ("", "s.as_bytes()[0]", Byte(0)),
        ("let c = s.chars().next().unwrap();", "c", Char(0)),
        ("", "s.chars().nth(2).unwrap()", Char(2)),
        ("", "unsafe { *s.as_bytes().get_unchecked(0) }", Byte(0)),
        ("", "s.bytes().last().unwrap()", Last),
        // Another binding of the name elsewhere is another value.
        (
            "let c = s.chars().next().unwrap(); ? s.chars().all(|c| c.is_ascii());",
            "c",
            Char(0),
        ),
        (
            "let c = s.as_bytes()[0]; ? { let c = s.as_bytes()[1]; }",
            "c",
            Byte(0),
        ),
        // Reading a `mut` buffer leaves it as it was.
        (
            "let mut b = s.as_bytes().to_vec(); b.len();",
            "b[1]",
            Byte(1),
        ),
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
            "for d in v.to_string().bytes() { ? }",
            "d",
        ),
        ("s: Wrapper", "let c = s.as_bytes()[0];", "c"),
        ("s: &mut [u8]", "", "s[0]"),
        ("s: &str", "", "self.sep"),
        // The caller, a constant or the length picks the place.
        ("s: &str, i: usize", "loop { ? }", "s.as_bytes()[i]"),
        (
            "s: &str, k: usize",
            "let i = k; loop { ? }",
            "s.as_bytes()[i]",
        ),
        (
            "s: &str",
            "const AT: usize = 0; loop { ? }",
            "s.as_bytes()[AT]",
        ),
        (
            "s: &str",
            "let i = s.len() - 1; loop { ? }",
            "s.as_bytes()[i]",
        ),
        // A loop that does not move the iterator.
        (
            "s: &str",
            "for _ in 0..2 { n(); } let c = s.bytes().skip(1).next().unwrap();",
            "c",
        ),
        (
            "s: &str",
            "loop { let c = s.trim().bytes().next().unwrap(); ? }",
            "c",
        ),
        // A step that gives another value.
        ("s: &str", "let n = s.len() as u8;", "n"),
        ("s: &str", "let c = first_of(s);", "c"),
        ("s: &str", "s.bytes().map(up).all(|c| { ? true });", "c"),
        ("s: &str", "let c = s.as_bytes()[0] + 1;", "c"),
        // The value changes on the way.
        ("s: &str", "let mut c = s.as_bytes()[0]; c = b'x';", "c"),
        ("s: &str", "let mut c = s.as_bytes()[0]; c += 1;", "c"),
        (
            "s: &str",
            "let mut c = s.as_bytes()[0]; *(&mut c) = 1;",
            "c",
        ),
        ("s: &[u8]", "let mut b = s.to_vec(); b.reverse();", "b[0]"),
        ("s: &[u8]", "let mut b = s.to_vec(); b[..].fill(1);", "b[0]"),
        ("s: &[u8]", "let mut b = s.to_vec(); b[0] = 1;", "b[0]"),
        (
            "s: &[u8]",
            "let mut b = s.to_vec(); for x in b.iter_mut() { *x = 0; }",
            "b[0]",
        ),
        (
            "s: &[u8], t: &[u8]",
            "let mut a = s; let mut b = t; (a, b) = (b, a);",
            "a[0]",
        ),
        ("s: &[u8]", "let mut b = s.to_vec(); set!(b);", "b[0]"),
        (
            "s: &[u8]",
            "let mut b = s.to_vec(); macro_rules! set { () => { b = Vec::new() } } set!();",
            "b[0]",
        ),
        // The same comparison reads two different places.
        (
            "s: &str",
            "{ let c = s.as_bytes()[0]; ? } let c = s.as_bytes()[1]; if c > b'9' { hit(); }",
            "c",
        ),
        ("s: &str", "for c in s.bytes().skip(1) { ? }", "c"),
        // A slice or an index range that may leave the character out.
        ("s: &str", "for c in s[2..].bytes() { ? }", "c"),
        (
            "s: &str",
            "let mut t = s; if t.len() > 1 { t = &t[1..t.len() - 1]; } for c in t.bytes() { ? }",
            "c",
        ),
        (
            "s: &str",
            "let mut t = s; if t.len() > 1 { t = &t[1..]; } for c in t.bytes() { ? }",
            "c",
        ),
        (
            "s: &str",
            "let mut t = s; loop { t = &t[..n]; for c in t.bytes() { ? } }",
            "c",
        ),
        ("s: &str", "for c in s[..1].bytes() { ? }", "c"),
        (
            "s: &str",
            "let rest = &s[1..]; for c in rest.bytes() { ? }",
            "c",
        ),
        ("s: &str", "for c in s.get(1..).unwrap().bytes() { ? }", "c"),
        ("s: &[u8]", "for i in 0..2 { ? }", "s[i]"),
        ("s: &[u8]", "for i in [1] { ? }", "s[i]"),
        ("s: &[u8]", "let mut k = 0; loop { k = 1; ? }", "s[k]"),
        (
            "s: &[u8]",
            "let mut b = s.to_vec(); { let ref mut r = b; r.reverse(); }",
            "b[0]",
        ),
        (
            "s: &[u8]",
            "let mut b = s.to_vec(); b.is_cleared();",
            "b[0]",
        ),
        (
            "s: &[u8]",
            "let mut b = s.to_vec(); assert!(b.pop().is_some());",
            "b[0]",
        ),
        // An iterator that moved an unknown distance, with no loop.
        (
            "s: &str",
            "let mut it = s.bytes(); it.next(); let c = it.next().unwrap();",
            "c",
        ),
    ] {
        assert_eq!(origin(signature, body, operand), None, "{body} {operand}");
    }
}

/// Each name is bound from the one before it three times, so the paths
/// multiply. The walk stops instead.
#[test]
fn a_walk_over_many_rebindings_ends() {
    let mut body = String::from("let mut v0 = s.as_bytes();\n");
    for level in 1..40 {
        body += &format!("let mut v{level} = v{0};\n", level - 1);
        for _ in 0..3 {
            body += &format!("v{level} = v{0};\n", level - 1);
        }
    }
    assert_eq!(origin("s: &str", &body, "v39[0]"), None);
    assert_eq!(
        origin("s: &str", "let v = s.as_bytes();", "v[0]"),
        Some(Position::Byte(0))
    );
}

/// What the checked calls of `owner` in `test` pass to its parameter `s`.
fn checked(owner: &str, test: &str) -> Option<Vec<String>> {
    let source = format!("{owner}\n#[test]\n{test}\n");
    let file = summarize_file(PathBuf::from("src/lib.rs"), source);
    let owner = file
        .functions
        .iter()
        .find(|function| function.name == "f")?;
    checked_arguments(file.tests.first()?, owner, "s")
}

#[test]
fn only_a_checked_call_gives_its_text() {
    let free = "fn f(s: &str) -> usize { s.len() }";
    let labelled = "fn f(s: &str, label: &str) -> usize { s.len() }";
    let method = "impl P { fn f(&self, s: &str) -> usize { s.len() } }";
    for (owner, body, expected) in [
        (free, r#"assert_eq!(f("9"), 1);"#, &[r#""9""#][..]),
        (free, r#"assert_eq!(1, f("9",), "why {}", 2);"#, &[r#""9""#]),
        (free, r#"let n = f("9"); assert_eq!(n, 1);"#, &[r#""9""#]),
        (free, r#"assert!(matches!(f("9"), 1));"#, &[r#""9""#]),
        (labelled, r#"assert_eq!(f("9", "a"), 1);"#, &[r#""9""#]),
        (method, r#"assert_eq!(P.f("9"), 1);"#, &[r#""9""#]),
        // Nothing checks the call.
        (free, r#"f("9"); assert_eq!(1 + 1, 2);"#, &[]),
        (free, r#"let n = f("9"); assert_eq!(1 + 1, 2);"#, &[]),
        (free, r#"assert_eq!(1 + 1, 2, "{}", f("9"));"#, &[]),
        (free, r#"assert_eq!(1, show!(f("9")));"#, &[]),
        // The assertion does not see the result.
        (free, r#"assert_eq!((f("9"), 1).1, 1);"#, &[]),
        (free, r#"assert_eq!([f("9"), 1][1], 1);"#, &[]),
        (free, r#"assert_eq!(second(f("9"), 1), 1);"#, &[]),
        (free, r#"assert_eq!({ f("9"); 1 }, 1);"#, &[]),
        (free, r#"let n = (f("9"), 1).1; assert_eq!(n, 1);"#, &[]),
        (free, r#"let n = { f("9"); 1 }; assert_eq!(n, 1);"#, &[]),
        (free, r#"let n = show!(f("9")); assert_eq!(n, 1);"#, &[]),
        (free, r#"let n = f("9"); assert_eq!((n, 1).1, 1);"#, &[]),
        (free, r#"assert_eq!((f("9"), 1), (1, 1));"#, &[r#""9""#]),
        (free, r#"assert_eq!(Some(f("9")), Some(1));"#, &[r#""9""#]),
        (
            free,
            r#"let n = Some(f("9")).unwrap(); assert_eq!(n, 1);"#,
            &[r#""9""#],
        ),
        // One of two calls with the same text is unchecked.
        (method, r#"let _ = P.f("9"); assert_eq!(Q.f("9"), 1);"#, &[]),
        (free, r#"f("9"); assert_eq!(f("9"), 1);"#, &[]),
        (
            free,
            "assert_eq!(f(\"9\"), 1);\nassert_eq!(f(\"9\"), 1);",
            &[r#""9""#, r#""9""#],
        ),
        // The assertion reads another value of that name.
        (free, r#"let n = f("9"); assert_eq!(r.n, 1);"#, &[]),
        (free, r#"let n = f("9"); assert_eq!(R { n: 1 }, r);"#, &[]),
        (free, r#"let n = f("9"); let n = 1; assert_eq!(n, 1);"#, &[]),
        (free, r#"let mut n = f("9"); n = 1; assert_eq!(n, 1);"#, &[]),
        // Another function of that name.
        (free, r#"assert_eq!(p.f("9"), 1);"#, &[]),
        (method, r#"assert_eq!(f("9"), 1);"#, &[]),
        (labelled, r#"assert_eq!(f("9"), 1);"#, &[]),
        (free, r#"assert_eq!(f("9", "a"), 1);"#, &[]),
    ] {
        let test = format!("fn t() {{ {body} }}");
        let expected = expected.iter().map(|text| (*text).to_string()).collect();
        assert_eq!(checked(owner, &test), Some(expected), "{body}");
    }
    let skipped = "#[ignore]\nfn t() { assert_eq!(f(\"9\"), 1); }";
    assert_eq!(checked(free, skipped), None);
}
