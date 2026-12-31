//! #17872: which asserted operands are rebuilt as a function of the owner's
//! value, and what the rebuilt function folds to.

use super::super::{Value, fold_function_value};
use super::*;

const OWNER: &str = "pub fn size(n: i32) -> i32 {\n    if n > 100 { 2 } else { 1 }\n}\n";

fn folded(operand: &str, owner_value: i128) -> Option<Value> {
    let (_, function) = transformed_owner_call(operand, "size", OWNER)?;
    fold_function_value(&function, &[owner_value])
}

#[test]
fn the_call_arguments_and_the_surrounding_operand_are_read() -> Result<(), String> {
    let (arguments, function) = transformed_owner_call("size(100).max(5)", "size", OWNER)
        .ok_or("a method on the call is read")?;
    assert_eq!(arguments, ["100"]);
    assert_eq!(
        function,
        "fn ripr_asserted_operand(ripr_owner_call_value: i32) -> i32 { ripr_owner_call_value.max(5) }"
    );
    let (arguments, _) = transformed_owner_call("2 * size(7, (1 + 2)) - 1", "size", OWNER)
        .ok_or("arithmetic around the call is read")?;
    assert_eq!(arguments, ["7", "(1 + 2)"]);
    Ok(())
}

#[test]
fn a_collapsing_operand_folds_both_owner_values_to_one() {
    for operand in [
        "size(100).max(5)",
        "size(100).min(1)",
        "size(100).clamp(5, 9)",
        "size(100) * 0",
        "size(100) / 10",
        "size(100).pow(0)",
        "size(100).is_positive()",
        "size(100).is_negative()",
    ] {
        let (baseline, changed) = (folded(operand, 1), folded(operand, 2));
        assert!(baseline.is_some(), "{operand} folds");
        assert_eq!(baseline, changed, "{operand}");
    }
}

#[test]
fn an_operand_that_keeps_the_difference_folds_to_two_values() {
    for operand in [
        "size(100).max(1)",
        "size(100).min(5)",
        "size(100) * 3",
        "size(100) + 1",
        "10 - size(100)",
    ] {
        let (baseline, changed) = (folded(operand, 1), folded(operand, 2));
        assert!(baseline.is_some() && changed.is_some(), "{operand} folds");
        assert_ne!(baseline, changed, "{operand}");
    }
    assert_eq!(
        folded("size(100).is_positive()", 0),
        Some(Value::Bool(false))
    );
    assert_eq!(
        folded("size(100).is_negative()", -3),
        Some(Value::Bool(true))
    );
}

#[test]
fn a_compound_sign_test_folds_to_two_booleans() {
    // #18183: `(size(100) - 2)` is -1 at the old value and 0 at the new one.
    assert_eq!(
        folded("(size(100) - 2).is_negative()", 1),
        Some(Value::Bool(true))
    );
    assert_eq!(
        folded("(size(100) - 2).is_negative()", 2),
        Some(Value::Bool(false))
    );
    assert_eq!(
        folded("(size(100) - 1).is_positive()", 1),
        Some(Value::Bool(false))
    );
    assert_eq!(
        folded("(size(100) - 1).is_positive()", 2),
        Some(Value::Bool(true))
    );
}

#[test]
fn shapes_the_fold_cannot_tie_to_the_owner_are_refused() {
    for operand in [
        // The bare call is the existing reading's.
        "size(100)",
        " size(100) ",
        // A receiver or a path names something else.
        "other.size(100).max(5)",
        "m::size(100) + 1",
        // Two owner calls are two inputs.
        "size(100).max(size(3))",
        "size(100) + size(1)",
        // No call of the owner.
        "resize(100).max(5)",
        "size.max(5)",
        // The generated name is already taken.
        "size(100) + ripr_owner_call_value",
        // Unbalanced.
        "size(100",
    ] {
        assert!(
            transformed_owner_call(operand, "size", OWNER).is_none(),
            "{operand}"
        );
    }
    // The owner must declare a primitive integer return.
    for owner in [
        "pub fn size(n: i32) -> &'static str { \"a\" }",
        "pub fn size(n: i32) -> Option<i32> { Some(n) }",
        "pub fn size(n: i32) { }",
        "pub fn size(n: i32) -> Wide { n }",
    ] {
        assert!(
            transformed_owner_call("size(100).max(5)", "size", owner).is_none(),
            "{owner}"
        );
    }
}

#[test]
fn an_operand_reading_a_test_local_does_not_fold() {
    // `limit` is the test's own binding: the fold has no value for it.
    assert_eq!(folded("size(100).max(limit)", 1), None);
    assert_eq!(folded("size(100).count_ones()", 1), None);
    assert_eq!(folded("size(100).to_string().len()", 1), None);
}
