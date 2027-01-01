#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::{
    assertion_compares_only_literals, assertion_oracle_text, equality_assertion_arguments,
};

#[test]
fn literal_only_assertions_are_recognized_and_reads_are_not() {
    for text in [
        "assert!(true);",
        "assert!(false);",
        "std::assert!(true);",
        "debug_assert!(!false, \"never {}\", value);",
        "assert_eq!(1, 1);",
        "assert_eq!(2 + 2, 4u32);",
        "assert_ne!(0x1F, 1.5e3);",
        "assert_eq!(\"a\", \"a\");",
        "assert_eq!('x', 'x');",
        "assert!(1 < 2 /* owner(5) */);",
    ] {
        assert!(assertion_compares_only_literals(text), "{text}");
    }
    for text in [
        "assert!(r == 5);",
        "assert!(f(5) > 0);",
        "assert_eq!(f(5), 7);",
        "assert_eq!(LIMIT, 3);",
        "assert!(matches!(1, 1));",
        "assert!(cfg!(test));",
        "assert_eq!(b\"a\", b\"a\");",
        "assert_eq!(1.max(2), 2);",
        "assert_matches!(1, 1);",
        "check!(true);",
        "assert!();",
        "let _ = f(5);",
    ] {
        assert!(!assertion_compares_only_literals(text), "{text}");
    }
}

#[test]
fn wrapped_assert_eq_oracle_text_retains_multiline_owner_call() {
    let text = "assert_eq!(\n            decode_to_slice(b\"6\", &mut output_3),\n            Err(FromHexError::OddLength)\n        );";
    let oracle = assertion_oracle_text(text);
    assert!(
        oracle
            .as_ref()
            .is_some_and(|oracle| oracle.contains("decode_to_slice")),
        "oracle must retain the owner call across wrapped lines: {oracle:?}"
    );
}

#[test]
fn oracle_operands_exclude_all_diagnostic_arguments() {
    for text in [
        r#"assert_eq!(rdr.len(), 10, "read error");"#,
        r##"assert_eq!(rdr.len(), 10, r#"read "error", ) ] }"#, read_error);"##,
        r#"assert_eq!(rdr.len(), 10, "read \"error\", )", read_error);"#,
        r#"assert_eq![rdr.len(), 10, "{}", read_error];"#,
        r#"assert_eq!{rdr.len(), 10, "{}", read_error};"#,
        r#"assert_eq!(rdr.len(), 10, "assert!(Err(ReadError::Closed))");"#,
    ] {
        assert_eq!(
            assertion_oracle_text(text).as_deref(),
            Some("assert_eq!(rdr.len()\n, 10\n)"),
            "{text}"
        );
    }
    assert_eq!(
        assertion_oracle_text("assert_eq!(read::<A, B>(rdr).unwrap_err(), Other, error)")
            .as_deref(),
        Some("assert_eq!(read::<A, B>(rdr).unwrap_err()\n, Other\n)")
    );
    assert_eq!(
        assertion_oracle_text("assert!(a < b, error)").as_deref(),
        Some("assert!(a < b\n)")
    );
    assert_eq!(
        assertion_oracle_text(
            r#"assert!(matches!(result, Err(ReadError::Closed)), "{}", diagnostic);"#
        )
        .as_deref(),
        Some("assert!(matches!(result, Err(ReadError::Closed))\n)")
    );
}

#[test]
fn a_comment_after_a_literal_keeps_the_less_than_comparison() {
    for first in [
        r#""a" /* note */ < "z""#,
        "'a' // note\n < 'z'",
        r#"/* "note" */ <Pair<A, B> as Trait>::call()"#,
        "check::<A, B>()",
    ] {
        let text = format!("assert_eq!({first}, true)");
        assert_eq!(
            equality_assertion_arguments(&text),
            Some(vec![first.to_string(), "true".to_string()]),
            "{text}"
        );
    }
}

#[test]
fn argument_boundaries_ignore_literal_and_comment_syntax() {
    let text =
        r##"assert_eq!(r#"one "quoted", ) two"#, "three, four", /* ), Err(_) */ "message");"##;
    assert_eq!(
        equality_assertion_arguments(text),
        Some(vec![
            r##"r#"one "quoted", ) two"#"##.to_string(),
            r#""three, four""#.to_string(),
            r#"/* ), Err(_) */ "message""#.to_string()
        ])
    );
    assert_eq!(assertion_oracle_text(r#"helper("assert_eq!(a, b)")"#), None);
    assert_eq!(
        assertion_oracle_text("my_assert_eq!(rdr, read_error)"),
        None
    );
    assert_eq!(
        assertion_oracle_text("/* assert_eq!(a, b) */ assert!(ready, error)"),
        Some("assert!(ready\n)".to_string())
    );
}
