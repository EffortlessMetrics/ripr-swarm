#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::super::{ReturnPathGate, return_path_gate_from};
use super::FallbackValue;

fn body(after: &str) -> String {
    format!("fn increment(current: usize) -> usize {{\n    {after}\n}}")
}

fn gate(after: &str, before: &str) -> Option<ReturnPathGate> {
    return_path_gate_from(&body(after), after, Some(before), 1)
}

fn fallback(after: &str, before: &str) -> Option<FallbackValue> {
    match gate(after, before) {
        Some(ReturnPathGate::FallbackReceiver(fallback)) => Some(fallback),
        _ => None,
    }
}

#[test]
fn a_changed_receiver_of_an_unwrap_or_tail_reads_its_fallback() {
    assert_eq!(
        fallback(
            "from_usize(current + 2).unwrap_or(current)",
            "from_usize(current + 1).unwrap_or(current)",
        ),
        Some(FallbackValue::Parameter(0))
    );
    assert_eq!(
        fallback(
            "from_usize(current + 2).unwrap_or(7)",
            "from_usize(current + 1).unwrap_or(7)",
        ),
        Some(FallbackValue::Literal("7".to_string()))
    );
    assert_eq!(
        fallback(
            "from_usize(current + 2).unwrap_or_default()",
            "from_usize(current + 1).unwrap_or_default()",
        ),
        Some(FallbackValue::Literal("0".to_string()))
    );
    // The plain `.unwrap()` twin keeps its unconditional reading.
    assert!(matches!(
        gate(
            "from_usize(current + 2).unwrap()",
            "from_usize(current + 1).unwrap()"
        ),
        Some(ReturnPathGate::Any)
    ));
}

#[test]
fn a_pin_credits_only_a_literal_that_is_not_the_fallback() {
    let parameter = FallbackValue::Parameter(0);
    // `from_usize(4)` is `Some(4)`: the pin `4` is not the fallback `3`.
    assert!(parameter.pin_avoids_fallback("increment", "increment(3)", "4"));
    assert!(parameter.pin_avoids_fallback("increment", "pkg::increment(3)", "4"));
    // #17345 review: `increment(10) == 10` holds on the fallback path of
    // both versions, so it shows nothing about the changed receiver.
    assert!(!parameter.pin_avoids_fallback("increment", "increment(10)", "10"));
    assert!(!parameter.pin_avoids_fallback("increment", "increment(10)", "10usize"));
    // A computed argument or pin, or another kind, withholds the credit.
    assert!(!parameter.pin_avoids_fallback("increment", "increment(n)", "4"));
    assert!(!parameter.pin_avoids_fallback("increment", "increment(3)", "four()"));
    assert!(!parameter.pin_avoids_fallback("increment", "increment(3)", "true"));
    assert!(!parameter.pin_avoids_fallback("other", "increment(3)", "4"));
    let literal = FallbackValue::Literal("0".to_string());
    assert!(literal.pin_avoids_fallback("increment", "increment(3)", "4"));
    assert!(!literal.pin_avoids_fallback("increment", "increment(9)", "0"));
}

#[test]
fn a_changed_fallback_closure_or_unread_fallback_is_not_admitted() {
    for (after, before) in [
        // The fallback is returned only when the receiver is `None`.
        (
            "from_usize(current + 1).unwrap_or(current + 1)",
            "from_usize(current + 1).unwrap_or(current)",
        ),
        // A closure beside the change may skip or transform it.
        (
            "from_usize(current + 2).unwrap_or_else(|| current)",
            "from_usize(current + 1).unwrap_or_else(|| current)",
        ),
        (
            "from_usize(current + 2).map_or(current, |v| v)",
            "from_usize(current + 1).map_or(current, |v| v)",
        ),
        // `and` discards its receiver's payload.
        (
            "from_usize(current + 2).and(Some(1)).unwrap_or(0)",
            "from_usize(current + 1).and(Some(1)).unwrap_or(0)",
        ),
        // The fallback tail is not the whole returned value.
        (
            "from_usize(current + 2).unwrap_or(current) + 1",
            "from_usize(current + 1).unwrap_or(current) + 1",
        ),
        // A computed fallback has no value a call's arguments fix.
        (
            "from_usize(current + 2).unwrap_or(current * 2)",
            "from_usize(current + 1).unwrap_or(current * 2)",
        ),
    ] {
        assert!(
            !matches!(
                gate(after, before),
                Some(ReturnPathGate::Any | ReturnPathGate::FallbackReceiver(_))
            ),
            "{after}"
        );
    }
}
