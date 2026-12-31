#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::swapped_operator_operands;

#[test]
fn only_an_operator_neutral_at_zero_names_its_operand() {
    let names = |before: &str, after: &str| -> Vec<String> {
        swapped_operator_operands(before, after)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    assert_eq!(names("idx * 64 + low", "idx / 64 + low"), ["idx"]);
    assert_eq!(names("Some(max - idx)", "Some(max + idx)"), ["idx"]);
    assert_eq!(names("one << idx", "one >> idx"), ["one", "idx"]);
    // An operand that a zero factor makes zero.
    assert_eq!(names("max - idx * 64", "max + idx * 64"), ["idx"]);
    assert_eq!(
        names("max - (idx as u64 * w)", "max + (idx as u64 * w)"),
        ["idx", "w"]
    );
    assert_eq!(names("max - idx / 64", "max + idx / 64"), ["idx"]);
    for (before, after) in [
        ("max - (idx + 1)", "max + (idx + 1)"),
        // Not neutral at zero.
        ("idx * 64", "idx + 64"),
        ("a & b", "a | b"),
        // The operand that would have to be zero is a literal or a call.
        ("idx + 1", "idx - 1"),
        ("low() * idx", "low() / idx"),
        // More than the operator changed.
        ("idx * 64", "idx / 32"),
        // Two operators changed.
        ("a + b * c", "a - b / c"),
    ] {
        assert!(names(before, after).is_empty(), "{before} to {after}");
    }
}
