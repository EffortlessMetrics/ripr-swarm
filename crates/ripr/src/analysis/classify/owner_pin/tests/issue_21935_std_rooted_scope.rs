#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]

//! #21935: a later `std::assert_eq!` must not refuse an earlier assertion.

use super::*;

#[test]
fn a_later_std_assert_eq_does_not_refuse_an_earlier_assert_eq() {
    let body = "use demo::weight;\n\n#[test]\nfn weighs() {\n    assert_eq!(weight(4), 12);\n    std::assert_eq!(1, 1);\n}\n";
    assert_eq!(weight_refusal_nth(body, &[], None, 0), None);
}

#[test]
fn an_earlier_std_assert_eq_on_the_same_line_refuses_a_later_assert_eq() {
    let body = "use demo::weight;\n\n#[test]\nfn weighs() {\n    std::assert_eq!(1, 1); assert_eq!(weight(4), 12);\n}\n";
    assert!(
        weight_refusal_nth(body, &[], None, 0).is_some(),
        "a later assert_eq on the same line must still require rooted resolution"
    );
}
