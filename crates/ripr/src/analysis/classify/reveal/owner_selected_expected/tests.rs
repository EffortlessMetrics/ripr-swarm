#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
//! #17876: the two expected-operand shapes that may hold the owner's value.

use super::*;

fn test_fn(body: &str) -> String {
    format!(
        "#[rstest]\n#[case(100, 1)]\nfn sizes(#[case] n: i32, #[case] want: i32) {{\n{body}\n}}\n"
    )
}

#[test]
fn a_branch_that_yields_the_owner_call_selects_its_value() {
    for value in [
        "if want == 0 { want } else { size(n) }",
        "match flag { true => size(n), false => 1 }",
        "if c { crate::size(n) } else { 7 }",
    ] {
        assert!(
            selects_owner_value_on_a_branch(value, "size", true),
            "{value}"
        );
    }
    for value in [
        // No branch: the parent module compares the surrounding terms.
        "size(n) * 2",
        "size(n)",
        // A branch that never calls the owner.
        "if want == 0 { want } else { 1 }",
        // The keyword and the call only inside a string or a comment.
        "\"if size(n)\"",
        "1 // if size(n)",
        // Another function whose name contains the owner's.
        "if c { resize(n) } else { 1 }",
        // `if` as part of a longer word.
        "size(n) + diff",
    ] {
        assert!(
            !selects_owner_value_on_a_branch(value, "size", true),
            "{value}"
        );
    }
}

#[test]
fn a_binding_of_the_name_from_an_owner_call_is_found() {
    for body in [
        "    let want = size(n);\n    assert_eq!(size(n), want);",
        "    let want = if want == 0 { want } else { size(n) };\n    assert_eq!(size(n), want);",
        "    let (want, _other) = (size(n), 1);\n    assert_eq!(size(n), want);",
        "    let mut want = want;\n    want = size(n);\n    assert_eq!(size(n), want);",
        "    let mut want = want;\n    want += size(n);\n    assert_eq!(size(n), want);",
        "    if let Some(want) = Some(size(n)) {\n        assert_eq!(size(n), want);\n    }",
        "    for want in [size(n)] {\n        assert_eq!(size(n), want);\n    }",
        "    match size(n) {\n        want => assert_eq!(size(n), want),\n    }",
        "    let Some(want) = Some(size(n)) else { return };\n    assert_eq!(size(n), want);",
    ] {
        assert!(
            unread_name_bound_from_owner(&test_fn(body), "want", "size", true),
            "{body}"
        );
    }
}

#[test]
fn a_name_no_binding_takes_from_the_owner_keeps_its_reading() {
    for body in [
        // The parameter alone.
        "    assert_eq!(size(n), want);",
        // Rebound, but not from the owner.
        "    let want = want + 0;\n    assert_eq!(size(n), want);",
        // Another name is bound from the owner.
        "    let got = size(n);\n    assert_eq!(got, want);",
        // The owner call sits in the loop body, not in what the pattern reads.
        "    for want in [1, 2] {\n        let _ = size(n);\n        assert_eq!(size(n), want);\n    }",
        // The owner call is in the arm body, not the scrutinee.
        "    match 1 {\n        want => assert_eq!(size(n), want),\n    }",
        // A closure parameter of the same name is not a binding of the test's.
        "    let f = |want: i32| want + size(n);\n    let _ = f;\n    assert_eq!(size(n), want);",
        // Only a string names the owner.
        "    let want = \"size(n)\".len() as i32;\n    assert_eq!(size(n), want);",
    ] {
        assert!(
            !unread_name_bound_from_owner(&test_fn(body), "want", "size", true),
            "{body}"
        );
    }
}

#[test]
fn only_a_plain_identifier_is_looked_up() {
    let body = test_fn("    let want = size(n);\n    assert_eq!(size(n), want);");
    for expected in ["want + 1", "want.abs()", "1", "", "size"] {
        assert!(
            !unread_name_bound_from_owner(&body, expected, "size", true),
            "{expected:?}"
        );
    }
    // A body that does not parse answers nothing.
    assert!(!unread_name_bound_from_owner(
        "fn sizes( { let want = size(n);",
        "want",
        "size",
        true
    ));
}
