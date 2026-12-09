#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::owner_pin"))]
use super::*;

#[test]
fn a_whole_body_closure_is_a_returned_closure_tail() {
    let tail = returned_closure_tail_of(
        "pub fn make_adder(n: i32) -> impl Fn(i32) -> i32 {\n    move |x| n + x\n}\n",
    );
    assert_eq!(tail.as_ref().map(|tail| tail.arity), Some(1));
    assert_eq!(tail.as_ref().map(|tail| tail.tail_line_offset), Some(1));
    assert_eq!(
        tail.as_ref().map(|tail| tail.tail_is("move |x|   n + x")),
        Some(true)
    );
    assert_eq!(
        tail.as_ref().map(|tail| tail.tail_is("move |x| n - x")),
        Some(false)
    );
}

#[test]
fn a_branch_a_statement_or_a_nested_closure_is_not_admitted() {
    for body in [
        "pub fn f(n: i32) -> impl Fn(i32) -> i32 {\n    move |x| if x > n { x } else { n }\n}\n",
        "pub fn f(n: i32) -> impl Fn(i32) -> i32 {\n    let m = n;\n    move |x| m + x\n}\n",
        "pub fn f(n: i32) -> impl Fn(i32) -> i32 {\n    move |x| (|y| y + x)(n)\n}\n",
        "pub fn f(n: i32) -> impl Fn(i32) -> i32 {\n    move |x| x + helper(n)\n}\n",
        "pub fn f(n: i32) -> impl Fn(i32) -> i32 {\n    move |x| x.checked_add(n).unwrap_or(0)\n}\n",
    ] {
        assert!(returned_closure_tail_of(body).is_none(), "{body}");
    }
}

#[test]
fn an_applied_pin_strips_to_the_owner_call() {
    assert_eq!(strip_applied("make_adder(2)(3)", 1), Some("make_adder(2)"));
    assert_eq!(strip_applied("make_adder(2)(3)", 2), None);
    assert_eq!(strip_applied("make_adder(2)", 1), None);
}

#[test]
fn only_distinct_nonzero_numeric_literals_pin_the_closure() {
    for operand in [
        "make_adder(2)(3)",
        "make_adder(-2)(3)",
        "make_adder(2_i32)(3)",
        "make_adder(02)(3)",
        "make_adder(2.0)(3)",
    ] {
        assert!(
            applied_inputs_are_distinct_literals(operand, 1),
            "{operand}"
        );
    }
    for operand in [
        "make_adder(0)(3)",
        "make_adder(2)(0)",
        "make_adder(2)(2)",
        // Equal values behind different spellings are the coincident
        // pair `2 + 2 == 2 * 2` the distinctness rule refuses.
        "make_adder(2)(02)",
        "make_adder(1.0)(1)",
        "make_adder(2.50)(2.5)",
        "make_adder(_2)(3)",
        "make_adder(__5)(3)",
        "make_adder(n)(3)",
        "make_adder(2)(x)",
        "make_adder(2)(f(3))",
        "make_adder(2)",
    ] {
        assert!(
            !applied_inputs_are_distinct_literals(operand, 1),
            "{operand}"
        );
    }
}
