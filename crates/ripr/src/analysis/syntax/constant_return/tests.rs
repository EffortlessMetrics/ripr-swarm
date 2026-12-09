#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::returns_only_a_literal;

#[test]
fn a_literal_tail_after_a_discarded_call_is_constant() {
    assert!(returns_only_a_literal(
        "fn check(x: u32) -> u32 {\n    let _ = weight(x);\n    12\n}\n"
    ));
    assert!(returns_only_a_literal("fn c() -> i32 { -(3) }\n"));
}

#[test]
fn anything_that_may_carry_the_owner_value_is_not_constant() {
    for source in [
        "fn c(x: u32) -> u32 { weight(x) }\n",
        "fn c(x: u32) -> u32 { let r = weight(x); r }\n",
        "fn c(x: u32) -> u32 { if x > 1 { return weight(x); } 12 }\n",
        "fn c(x: u32) -> Option<u32> { let _ = weight(x)?; Some(1) }\n",
        "fn c(x: u32) -> u32 { note!(); 12 }\n",
        "fn c(x: u32) -> u32 { let f = || weight(x); f(); 12 }\n",
        "fn c(x: u32) -> u32 { weight(x); }\n",
        "fn c(x: u32) -> u32 { 12 + weight(x) }\n",
        "not a function {",
    ] {
        assert!(!returns_only_a_literal(source), "{source}");
    }
}
