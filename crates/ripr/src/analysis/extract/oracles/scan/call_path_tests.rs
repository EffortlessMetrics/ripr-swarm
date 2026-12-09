#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::is_call_path;

#[test]
fn raw_identifier_prefix_must_name_a_segment() {
    for callee in [
        "r#check",
        "svc.r#match",
        "Api::<A, B>::check",
        "check::<u8>",
        "parse::<Vec<&'static str>>",
    ] {
        assert!(is_call_path(callee), "{callee}");
    }
    for callee in [
        "r#",
        "r#123",
        "#check",
        "r#.check",
        "br#check",
        "a < check",
        "a..check",
        "x::<A> < y, check",
        "f::<A>> check",
    ] {
        assert!(!is_call_path(callee), "{callee}");
    }
}

#[test]
fn grouping_is_read_through_eight_deep_and_refused_past_it() {
    let grouped = |depth: usize| {
        format!(
            "{}check(300){}.unwrap_err()",
            "(".repeat(depth),
            ")".repeat(depth)
        )
    };
    assert!(super::receiver_keeps_call_error(&grouped(8)));
    assert!(!super::receiver_keeps_call_error(&grouped(9)));
}

#[test]
fn a_stray_brace_in_the_receiver_refuses_the_uncompared_unwrap_err() {
    // The shared walker counts braces (#7860), so a `}` the line cannot
    // pair, as on a line inside a multi-line string, refuses the read
    // instead of crediting a weak oracle.
    assert_eq!(
        super::uncompared_unwrap_err("let _ = f(a }).unwrap_err();", ""),
        None
    );
    assert_eq!(
        super::uncompared_unwrap_err("let _ = f(a).unwrap_err();", ""),
        Some("f(a).unwrap_err()".to_string())
    );
}
