use super::super::probe_shape::classify_probe_shape;
use super::{leading_logical_operator, trailing_logical_operator};
use crate::domain::ProbeFamily;

#[test]
fn trailing_and_leading_logical_operators_are_read_but_assignments_are_not() {
    assert_eq!(
        trailing_logical_operator("        typeof value !== 'object' ||"),
        Some("||")
    );
    assert_eq!(trailing_logical_operator("a &&  "), Some("&&"));
    assert_eq!(trailing_logical_operator("x ??"), Some("??"));
    assert_eq!(trailing_logical_operator("x ||= y"), None);
    assert_eq!(trailing_logical_operator("Array.isArray(value)"), None);
    assert_eq!(
        leading_logical_operator("  || Array.isArray(value)"),
        Some("||")
    );
    assert_eq!(leading_logical_operator("&&= flag"), None);
    assert_eq!(leading_logical_operator("tracker.record(event)"), None);
}

#[test]
fn an_operator_led_line_is_a_condition_operand_not_a_side_effect() {
    // #18982: without a semicolon a lone call line reads as a statement, but
    // a leading logical operator makes it a condition operand.
    assert_eq!(
        classify_probe_shape("        || Array.isArray(value)").0,
        ProbeFamily::Predicate
    );
    assert_eq!(
        classify_probe_shape("  && check(x)").0,
        ProbeFamily::Predicate
    );
    assert_eq!(
        classify_probe_shape("  ?? fallback(x)").0,
        ProbeFamily::Predicate
    );
    // The statement form keeps its side-effect reading.
    assert_eq!(
        classify_probe_shape("        Array.isArray(value)").0,
        ProbeFamily::SideEffect
    );
    assert_eq!(
        classify_probe_shape("  tracker.record(event);").0,
        ProbeFamily::SideEffect
    );
}
