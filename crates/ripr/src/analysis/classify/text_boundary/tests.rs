use super::{boundary_characters, changed_characters, text_holding_every};

fn held(boundaries: &[&str], input: &str) -> Option<String> {
    let boundaries = boundaries
        .iter()
        .map(|literal| (*literal).to_string())
        .collect::<Vec<_>>();
    text_holding_every(&boundary_characters(&boundaries)?, &[input])
}

#[test]
fn a_text_holds_a_boundary_only_when_it_holds_every_changed_one() {
    for (boundaries, input, expected) in [
        (&["b'9'"][..], r#""192a""#, Some(r#""192a""#)),
        (&["'9'"], r#"&"192a".to_string()"#, Some(r#""192a""#)),
        (&["'9'"], r#"String::from("9")"#, Some(r#""9""#)),
        (&["b'9'"], r#"b"9""#, Some(r#"b"9""#)),
        (&["'9'"], r#"b"9""#, Some(r#"b"9""#)),
        (&[r"b'\n'"], r#""a\nb""#, Some(r#""a\nb""#)),
        (&["'é'"], r#""café""#, Some(r#""café""#)),
        (&["b'0'", "b'9'"], r#""190""#, Some(r#""190""#)),
        // The boundary is absent, or only its escape letter is there.
        (&["b'9'"], r#""128a""#, None),
        (&["b'0'", "b'9'"], r#""19""#, None),
        (&["'n'"], r#""a\nb""#, None),
        // The call may change the text before the owner sees it.
        (&["'9'"], r#""192".replace('9', "8")"#, None),
        (&["'9'"], r#""192".trim_start_matches('1')"#, None),
        (&["'9'"], r#"load("192")"#, None),
        (&["'9'"], r#"format!("192{x}")"#, None),
        (&[], r#""192a""#, None),
    ] {
        assert_eq!(
            held(boundaries, input).as_deref(),
            expected,
            "{boundaries:?} in {input}"
        );
    }
}

#[test]
fn only_the_changed_comparisons_name_a_character_boundary() {
    for (new, old, expected) in [
        (
            "digit < b'0' || digit >= b'9'",
            Some("digit < b'0' || digit > b'9'"),
            Some(vec!["b'9'"]),
        ),
        ("b[4] == b'-'", Some("b[4] != b'-'"), Some(vec!["b'-'"])),
        ("'0' <= c", Some("'0' < c"), Some(vec!["'0'"])),
        ("*c >= '0' && *c <= '9'", None, Some(vec!["'0'", "'9'"])),
        // The changed condition compares with something else.
        ("i >= 2 && b == b'f'", Some("i > 2 && b == b'f'"), None),
        ("done && b == b'f'", Some("!open && b == b'f'"), None),
        ("i >= 2 && b == b'f'", None, None),
        ("c == separator", Some("c != separator"), None),
        ("c >= b'a' + offset", Some("c > b'a' + offset"), None),
        ("n > 9", Some("n >= 9"), None),
        ("name == \"9\"", Some("name != \"9\""), None),
    ] {
        assert_eq!(
            changed_characters(new, old),
            expected.map(|found| found.into_iter().map(str::to_string).collect::<Vec<_>>()),
            "{new}"
        );
    }
}
