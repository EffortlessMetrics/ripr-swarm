#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_value"))]
//! #23190: `bool` parameters as conditions, and guard `Err(..)` payloads that
//! are owned text.
use super::{ClosedChange, ClosedOwner};

const DISCOUNT: &str = "pub fn discount(total: i64, member: bool) -> Result<i64, String> {\n    if total < 0 {\n        return Err(\"negative\".to_string());\n    }\n    if member && total > 100 {\n        return Ok(total - total / 5);\n    }\n    Ok(total)\n}\n";
const BEFORE: &str = "        return Ok(total - total / 10);";

fn pins(calls: &[(&str, &str, bool)]) {
    let change = ClosedChange::read(DISCOUNT, "discount", 5, BEFORE);
    assert!(change.is_some(), "premise: both versions read");
    if let Some(change) = change {
        for (call, expected, credited) in calls {
            assert_eq!(
                change.pin_discriminates("discount", call, expected),
                *credited,
                "{call} == {expected}"
            );
        }
    }
}

#[test]
fn a_pin_of_the_guarded_branch_is_credited() {
    pins(&[
        ("discount(200, true)", "Ok(180)", true),
        ("discount(200, true)", "Ok(160)", true),
    ]);
}

#[test]
fn a_pin_that_cannot_tell_the_versions_apart_is_not() {
    pins(&[
        // The other value of the flag takes the tail on both versions.
        ("discount(200, false)", "Ok(200)", false),
        // At or under the limit both versions return the total.
        ("discount(100, true)", "Ok(100)", false),
        // An earlier exit answers.
        ("discount(-1, true)", "Err(\"negative\".to_string())", false),
        // A value neither version returns.
        ("discount(200, true)", "Ok(150)", false),
        ("discount(200, flag)", "Ok(180)", false),
    ]);
}

#[test]
fn a_negated_flag_and_both_values_of_it_are_read() {
    let source = "fn f(n: u32, off: bool) -> u32 {\n    if !off || n > 9 {\n        return n + 2;\n    }\n    n\n}\n";
    let change = ClosedChange::read(source, "f", 2, "        return n + 1;");
    assert!(change.is_some_and(|change| {
        change.pin_discriminates("f", "f(3, false)", "4")
            && !change.pin_discriminates("f", "f(3, true)", "3")
            && change.pin_discriminates("f", "f(10, true)", "11")
            && change.versions_differ_somewhere()
    }));
}

#[test]
fn a_change_under_only_one_value_of_the_flag_differs_somewhere() {
    for (guard, name) in [("on", "true"), ("!on", "false")] {
        let source = format!(
            "fn f(on: bool, n: u32) -> u32 {{\n    if {guard} {{\n        return n + 2;\n    }}\n    n\n}}\n"
        );
        let change = ClosedChange::read(&source, "f", 2, "        return n + 1;");
        assert!(
            change.is_some_and(|change| change.versions_differ_somewhere()),
            "{name}"
        );
    }
}

#[test]
fn a_flag_is_a_condition_and_never_an_operand() {
    for source in [
        "fn f(n: u32, on: bool) -> u32 {\n    if on == true {\n        return 1;\n    }\n    n\n}\n",
        "fn f(n: u32, on: bool) -> u32 {\n    if n > on {\n        return 1;\n    }\n    n\n}\n",
        "fn f(n: u32, on: bool) -> bool {\n    if n > 1 {\n        return on;\n    }\n    on\n}\n",
        "fn f(n: u32, on: bool) -> u32 {\n    if n {\n        return 1;\n    }\n    n\n}\n",
        "fn f(n: u32, on: bool) -> u32 {\n    if !n {\n        return 1;\n    }\n    n\n}\n",
        // No integer parameter declares the range.
        "fn f(on: bool) -> u32 {\n    if on {\n        return 1;\n    }\n    2\n}\n",
    ] {
        assert!(ClosedOwner::read_ints(source, "f").is_none(), "{source}");
    }
}

#[test]
fn versions_that_disagree_on_the_flag_are_not_one_reading() {
    let new = "fn f(n: i32, on: bool) -> i32 {\n    if on {\n        return 2;\n    }\n    n\n}\n";
    let old =
        "fn f(n: i32, on: i32) -> i32 {\n    if on > 0 {\n        return 1;\n    }\n    n\n}\n";
    assert!(ClosedOwner::read(new, "f").is_some() && ClosedOwner::read(old, "f").is_some());
    assert!(ClosedChange::read_versions(new, old, "f").is_none());
    assert!(ClosedChange::from_owner_versions(old, new, "f").is_none());
}

#[test]
fn an_owned_text_error_is_read_and_a_call_is_not() {
    let owner = |payload: &str| {
        format!(
            "fn f(n: i64) -> Result<i64, String> {{\n    if n < 0 {{\n        return Err({payload});\n    }}\n    Ok(n)\n}}\n"
        )
    };
    for payload in [
        "\"no\".to_string()",
        "\"no\".to_owned()",
        "\"no\".into()",
        "String::from(\"no\")",
        "String::new()",
    ] {
        let read = ClosedOwner::read_ints(&owner(payload), "f");
        assert!(
            read.is_some_and(|owner| owner.provably_differs("f", "f(-1)", "Ok(1)")),
            "{payload}"
        );
    }
    for payload in [
        "describe(n)",
        "format!(\"no {n}\")",
        "unreachable!()",
        "\"no\".repeat(n as usize)",
        "\"no\".to_string() + &tail(n)",
        "n.to_string()",
    ] {
        assert!(
            ClosedOwner::read_ints(&owner(payload), "f").is_none(),
            "{payload}"
        );
    }
}
