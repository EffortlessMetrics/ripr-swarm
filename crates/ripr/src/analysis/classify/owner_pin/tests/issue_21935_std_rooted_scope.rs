#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]

//! #21935: a later `std::assert_eq!` must not refuse an earlier assertion.

use super::*;

#[test]
fn a_later_std_assert_eq_does_not_refuse_an_earlier_assert_eq() {
    let body = "use demo::weight;\n\n#[test]\nfn weighs() {\n    assert_eq!(weight(4), 12);\n    std::assert_eq!(1, 1);\n}\n";
    assert_eq!(weight_refusal_nth(body, &[], None, 0), None);
}
